//! [`Link`] and [`Dialer`] over the ABL runtime.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use oxabl_schema_api::{
    Access, Connection, DatabaseFacts, PageDirection, RowPage, RowQuery, ScriptRun, SearchQuery,
    SearchResult, Telemetry,
};

use crate::command::{self, Launch};
use crate::frame;
use crate::reply;
use crate::session::{self, Reply, Session};
use crate::{Cancel, Dialer, Link, LinkError};

/// The most rows of one page.
pub const ROWS_MAX: u32 = 500;
/// The most hits of one search.
pub const HITS_MAX: u32 = 1_000;
/// The most records that a search reads in tables with no word index.
pub const SEARCH_RECORDS_MAX: u32 = 100_000;
/// How long a search reads before it stops with a part of the hits.
pub const SEARCH_TIME: Duration = Duration::from_secs(10);

const SHORT: Duration = Duration::from_secs(60);
const LONG: Duration = Duration::from_secs(1_800);
const REPLY_BYTES_MAX: usize = 64 * 1024 * 1024;
const DUMP_BYTES_MAX: usize = 256 * 1024 * 1024;

type Variables = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Starts the ABL runtime of a [`Connection`].
#[derive(Clone)]
pub struct AblDialer {
    variables: Variables,
}

impl Default for AblDialer {
    fn default() -> Self {
        AblDialer::new()
    }
}

impl AblDialer {
    /// A dialer that reads `{env:NAME}` from the environment of the app.
    #[must_use]
    pub fn new() -> AblDialer {
        AblDialer::with_variables(|name| std::env::var(name).ok())
    }

    #[must_use]
    pub fn with_variables(
        variables: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> AblDialer {
        AblDialer {
            variables: Arc::new(variables),
        }
    }

    fn open(
        &self,
        connection: &Connection,
        scratch: bool,
        cancel: &Cancel,
    ) -> Result<AblLink, LinkError> {
        let mut link = AblLink {
            connection: connection.clone(),
            variables: Arc::clone(&self.variables),
            scratch,
            session: None,
            scratch_name: None,
            restartable: true,
            facts: DatabaseFacts::default(),
        };
        link.start(cancel)?;
        Ok(link)
    }
}

impl Dialer for AblDialer {
    fn dial(&self, connection: &Connection, cancel: &Cancel) -> Result<Box<dyn Link>, LinkError> {
        Ok(Box::new(self.open(connection, false, cancel)?))
    }

    fn dial_scratch(
        &self,
        connection: &Connection,
        cancel: &Cancel,
    ) -> Result<Box<dyn Link>, LinkError> {
        Ok(Box::new(self.open(connection, true, cancel)?))
    }
}

pub struct AblLink {
    connection: Connection,
    variables: Variables,
    scratch: bool,
    session: Option<Session>,
    /// The scratch database, which outlives a restart of the runtime.
    scratch_name: Option<String>,
    /// A cancel ends the runtime; the next request starts a new one.
    restartable: bool,
    facts: DatabaseFacts,
}

fn elapsed_ms(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl AblLink {
    fn start(&mut self, cancel: &Cancel) -> Result<(), LinkError> {
        let token = session::token();
        let variables = Arc::clone(&self.variables);
        let launch: Launch =
            command::launch(&self.connection, self.scratch, &token, &move |name| {
                variables(name)
            })?;
        let access = if self.scratch {
            Access::Develop
        } else {
            self.connection.access
        };
        let mut session = Session::start(&launch, &token, access, cancel)?;
        if self.scratch {
            let name = self
                .scratch_name
                .get_or_insert_with(|| format!("oxs-scratch-{token}"))
                .clone();
            let line = frame::line("SCRATCH", &[&launch.scratch_root, &name]);
            session
                .request(&[line], session::START_TIMEOUT, REPLY_BYTES_MAX, cancel)
                .map_err(started)?;
        }
        let facts = session
            .request(&[frame::line("FACTS", &[])], SHORT, REPLY_BYTES_MAX, cancel)
            .map_err(started)?;
        self.facts = reply::facts(&facts);
        self.session = Some(session);
        Ok(())
    }

    fn ask(
        &mut self,
        lines: &[Vec<u8>],
        timeout: Duration,
        bytes_max: usize,
        cancel: &Cancel,
    ) -> Result<Reply, LinkError> {
        if cancel.is_cancelled() {
            return Err(LinkError::Cancelled);
        }
        if self.session.is_none() {
            if !self.restartable {
                return Err(LinkError::Lost("The connection has ended.".into()));
            }
            self.start(cancel)?;
        }
        let Some(session) = self.session.as_mut() else {
            return Err(LinkError::Lost("The connection has ended.".into()));
        };
        let result = session.request(lines, timeout, bytes_max, cancel);
        match &result {
            Err(LinkError::Cancelled) => {
                self.session = None;
                self.restartable = !self.scratch;
            }
            Err(LinkError::Lost(_) | LinkError::Start(_)) => {
                self.session = None;
                self.restartable = false;
            }
            _ => {}
        }
        result
    }

    /// A runtime restarts after a load changes a table that it read, and
    /// loses what it connected itself. So the link starts a new one.
    fn restart(&mut self, cancel: &Cancel) -> Result<(), LinkError> {
        if let Some(mut session) = self.session.take() {
            session.quit_keeping();
        }
        let started = self.start(cancel);
        if started.is_err() {
            self.restartable = false;
        }
        started
    }

    fn may_change(&self) -> Result<(), LinkError> {
        if !self.scratch && self.connection.access == Access::ReadOnly {
            return Err(LinkError::ReadOnly);
        }
        Ok(())
    }
}

fn started(error: LinkError) -> LinkError {
    match error {
        LinkError::Lost(text) | LinkError::Refused(text) => LinkError::Start(text),
        other => other,
    }
}

impl Link for AblLink {
    fn facts(&self) -> &DatabaseFacts {
        &self.facts
    }

    fn dump(&mut self, cancel: &Cancel) -> Result<String, LinkError> {
        let reply = self.ask(&[frame::line("DUMP", &[])], LONG, DUMP_BYTES_MAX, cancel)?;
        Ok(reply::text(&reply))
    }

    fn rows(&mut self, query: &RowQuery, cancel: &Cancel) -> Result<RowPage, LinkError> {
        let start = Instant::now();
        let direction = match query.direction {
            PageDirection::Next => "next",
            PageDirection::Previous => "previous",
        };
        let limit = query.limit.clamp(1, ROWS_MAX).to_string();
        let line = frame::line(
            "ROWS",
            &[
                &query.table,
                query.index.as_deref().unwrap_or(""),
                &query.fields.join(","),
                query.cursor.as_deref().unwrap_or(""),
                direction,
                &limit,
            ],
        );
        let reply = self.ask(&[line], SHORT, REPLY_BYTES_MAX, cancel)?;
        let mut page = reply::rows(&reply);
        page.elapsed_ms = elapsed_ms(start);
        Ok(page)
    }

    fn search(&mut self, query: &SearchQuery, cancel: &Cancel) -> Result<SearchResult, LinkError> {
        let start = Instant::now();
        let limit = query.limit.clamp(1, HITS_MAX).to_string();
        let time_ms = SEARCH_TIME.as_millis().to_string();
        let line = frame::line(
            "SEARCH",
            &[
                &query.text,
                &query.tables.join(","),
                &limit,
                &SEARCH_RECORDS_MAX.to_string(),
                &time_ms,
            ],
        );
        let reply = self.ask(&[line], SHORT + SEARCH_TIME, REPLY_BYTES_MAX, cancel)?;
        let mut result = reply::search(&reply);
        result.elapsed_ms = elapsed_ms(start);
        Ok(result)
    }

    fn measure(&mut self, cancel: &Cancel) -> Result<Telemetry, LinkError> {
        let reply = self.ask(
            &[frame::line("MEASURE", &[])],
            SHORT,
            REPLY_BYTES_MAX,
            cancel,
        )?;
        let taken_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
            });
        Ok(reply::measure(&reply, taken_ms))
    }

    fn load(&mut self, df: &str, cancel: &Cancel) -> Result<(), LinkError> {
        self.may_change()?;
        if df.trim().is_empty() {
            return Ok(());
        }
        self.ask(
            &session::text_request("LOAD", df),
            LONG,
            REPLY_BYTES_MAX,
            cancel,
        )?;
        self.restart(cancel)
    }

    fn run(&mut self, abl: &str, cancel: &Cancel) -> Result<ScriptRun, LinkError> {
        self.may_change()?;
        let start = Instant::now();
        let reply = self.ask(
            &session::text_request("RUN", abl),
            LONG,
            REPLY_BYTES_MAX,
            cancel,
        )?;
        Ok(ScriptRun {
            passed: reply.end.field(0) == "yes",
            output: reply::text(&reply),
            elapsed_ms: elapsed_ms(start),
        })
    }
}
