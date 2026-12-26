//! [`Link`] and [`Dialer`] over the ABL runtime.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use oxabl_schema_api::{
    Access, Connection, DatabaseFacts, FilterOp, PageDirection, RowFilter, RowPage, RowQuery,
    ScriptRun, SearchQuery, SearchResult, Telemetry,
};

use crate::command::{self, Launch};
use crate::frame;
use crate::reply;
use crate::session::{self, Reply, Session};
use crate::{Cancel, Dialer, Link, LinkError, Storage};

/// The most rows of one page.
pub const ROWS_MAX: u32 = 500;
/// The most hits of one search.
pub const HITS_MAX: u32 = 1_000;
/// The most records that a search reads in tables with no word index.
pub const SEARCH_RECORDS_MAX: u32 = 100_000;
/// How long a search reads before it stops with a part of the hits.
pub const SEARCH_TIME: Duration = Duration::from_secs(10);
/// The most filters of one page of rows.
pub const FILTERS_MAX: usize = 8;
/// The most characters of the value of a filter.
pub const FILTER_CHARS_MAX: usize = 200;

/// Three words for each filter: the field, the operator, and `?` or `=` with the value.
fn filter_words(filters: &[RowFilter]) -> Vec<String> {
    let mut words = Vec::with_capacity(filters.len().min(FILTERS_MAX) * 3);
    for filter in filters.iter().take(FILTERS_MAX) {
        let op = match filter.op {
            FilterOp::Equals => "eq",
            FilterOp::Begins => "begins",
            FilterOp::Contains => "contains",
            FilterOp::Greater => "gt",
            FilterOp::Less => "lt",
            FilterOp::Unknown => "unknown",
        };
        let value = match (&filter.value, filter.op) {
            (_, FilterOp::Unknown) | (None, _) => "?".to_string(),
            (Some(text), _) => format!(
                "={}",
                text.chars().take(FILTER_CHARS_MAX).collect::<String>()
            ),
        };
        words.extend([filter.field.clone(), op.to_string(), value]);
    }
    words
}

const SHORT: Duration = Duration::from_secs(60);
/// How long a cancelled page has to finish before the runtime is ended.
const PAGE_GRACE: Duration = Duration::from_secs(2);
const LONG: Duration = Duration::from_secs(1_800);
/// The wait of a step that changes the database, such as an index build:
/// it goes on as long as the runtime lives. A person stops it.
const UNTIL_DONE: Duration = Duration::from_secs(366 * 24 * 3_600);
const REPLY_BYTES_MAX: usize = 64 * 1024 * 1024;
const DUMP_BYTES_MAX: usize = 256 * 1024 * 1024;

type Variables = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Starts the ABL runtime of a [`Connection`].
#[derive(Clone)]
pub struct AblDialer {
    variables: Variables,
    wait: Duration,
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
            wait: Duration::MAX,
        }
    }

    /// Gives up on the database when no line comes for `wait`, also at the
    /// start, where the limit is shorter than the usual ones.
    #[must_use]
    pub fn waiting_at_most(mut self, wait: Duration) -> AblDialer {
        self.wait = wait;
        self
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
            wait: self.wait,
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
    /// The longest wait for a line.
    wait: Duration,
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
            command::launch(&self.connection, self.scratch, &move |name| variables(name))?;
        let access = if self.scratch {
            Access::Develop
        } else {
            self.connection.access
        };
        let start_wait = session::START_TIMEOUT.min(self.wait);
        let opened = Session::start(&launch, &token, access, start_wait, cancel);
        command::remove(launch.program_file.as_deref());
        let mut session = opened?;
        if self.scratch {
            let name = self
                .scratch_name
                .get_or_insert_with(|| format!("oxs-scratch-{token}"))
                .clone();
            let line = frame::line("SCRATCH", &[&launch.scratch_root, &name]);
            session
                .request(
                    &[line],
                    (start_wait, Duration::ZERO),
                    REPLY_BYTES_MAX,
                    cancel,
                )
                .map_err(started)?;
        }
        let facts_wait = SHORT.min(self.wait);
        let facts = session.request(
            &[frame::line("FACTS", &[])],
            (facts_wait, Duration::ZERO),
            REPLY_BYTES_MAX,
            cancel,
        );
        self.facts = match facts {
            Ok(facts) => reply::facts(&facts),
            Err(LinkError::Refused(_)) => DatabaseFacts::default(),
            Err(error) => return Err(started(error)),
        };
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
        self.ask_for(lines, (timeout, Duration::ZERO), bytes_max, cancel)
    }

    /// A request for a page, whose reply a cancel lets finish when that is
    /// quick, so that the runtime stays and logs out when the app does.
    fn ask_page(
        &mut self,
        lines: &[Vec<u8>],
        timeout: Duration,
        cancel: &Cancel,
    ) -> Result<Reply, LinkError> {
        self.ask_for(lines, (timeout, PAGE_GRACE), REPLY_BYTES_MAX, cancel)
    }

    fn ask_for(
        &mut self,
        lines: &[Vec<u8>],
        (timeout, grace): (Duration, Duration),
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
        let result = session.request(lines, (timeout.min(self.wait), grace), bytes_max, cancel);
        let ended = session.is_ended();
        match &result {
            Err(LinkError::Cancelled | LinkError::Slow(_)) if ended => {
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

    /// A step on the storage of the database. A new runtime starts after it,
    /// as after a load, so that it reads the changed schema.
    fn storage(&mut self, line: &[u8], cancel: &Cancel) -> Result<Storage, LinkError> {
        self.may_change()?;
        let reply = self.ask(&[line.to_vec()], UNTIL_DONE, REPLY_BYTES_MAX, cancel)?;
        if reply.end.field(0) == "person" {
            return Ok(Storage::ForPerson(reply.end.field(1).to_string()));
        }
        self.restart(cancel)?;
        Ok(Storage::Done)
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
        LinkError::Lost(text) | LinkError::Refused(text) | LinkError::Slow(text) => {
            LinkError::Start(text)
        }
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
        let fields = query.fields.join(",");
        let scan_ms = SEARCH_TIME.as_millis().to_string();
        let scan_records = SEARCH_RECORDS_MAX.to_string();
        let mut words: Vec<&str> = vec![
            &query.table,
            query.index.as_deref().unwrap_or(""),
            &fields,
            query.cursor.as_deref().unwrap_or(""),
            direction,
            &limit,
            query.start.as_deref().unwrap_or(""),
            &scan_records,
            &scan_ms,
        ];
        let filters = filter_words(&query.filters);
        words.extend(filters.iter().map(String::as_str));
        let line = frame::line("ROWS", &words);
        let reply = self.ask_page(&[line], SHORT, cancel)?;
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
        let reply = self.ask_page(&[line], SHORT + SEARCH_TIME, cancel)?;
        let mut result = reply::search(&reply);
        result.elapsed_ms = elapsed_ms(start);
        Ok(result)
    }

    fn measure(&mut self, cancel: &Cancel) -> Result<Telemetry, LinkError> {
        let reply = self.ask_page(&[frame::line("MEASURE", &[])], SHORT, cancel)?;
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
        let bytes = encoded(df)?;
        self.ask(
            &bytes_request("LOAD", &bytes),
            UNTIL_DONE,
            REPLY_BYTES_MAX,
            cancel,
        )?;
        self.restart(cancel)
    }

    fn activate_index(
        &mut self,
        table: &str,
        index: &str,
        cancel: &Cancel,
    ) -> Result<Storage, LinkError> {
        names(&[table, index])?;
        self.storage(&frame::line("ACTIVATE", &[table, index]), cancel)
    }

    fn move_to_area(
        &mut self,
        table: &str,
        index: Option<&str>,
        area: &str,
        cancel: &Cancel,
    ) -> Result<Storage, LinkError> {
        names(&[table])?;
        names(index.as_slice())?;
        let line = frame::line("MOVE", &[table, index.unwrap_or(""), area]);
        self.storage(&line, cancel)
    }

    fn run(&mut self, abl: &str, cancel: &Cancel) -> Result<ScriptRun, LinkError> {
        self.may_change()?;
        let start = Instant::now();
        let reply = self.ask(
            &session::text_request("RUN", abl),
            UNTIL_DONE,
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

/// Whether `name` is a name that OpenEdge gives a table, field or index: a
/// letter, then letters, digits and `# $ % & - _`, at most 32 characters.
#[must_use]
pub fn is_object_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    let first = bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic());
    first
        && name.len() <= 32
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b"#$%&-_".contains(&byte))
}

fn names(names: &[&str]) -> Result<(), LinkError> {
    match names.iter().find(|name| !is_object_name(name)) {
        Some(name) => Err(LinkError::Refused(format!(
            "{name} is not a name that OpenEdge allows."
        ))),
        None => Ok(()),
    }
}

/// The most bytes of one line of text that goes to the runtime; a longer
/// line goes in parts.
const PART_BYTES_MAX: usize = 8 * 1024;

/// The lines of a request whose text goes as bytes, which the runtime
/// writes unchanged.
fn bytes_request(kind: &str, bytes: &[u8]) -> Vec<Vec<u8>> {
    let field = |kind: &[u8], part: &[u8]| {
        let mut line = Vec::with_capacity(frame::PREFIX.len() + kind.len() + part.len() + 2);
        line.extend_from_slice(frame::PREFIX);
        line.extend_from_slice(kind);
        line.push(b'\t');
        frame::encode(&mut line, part);
        line.push(b'\n');
        line
    };
    let mut lines = vec![frame::line(kind, &[])];
    for line in bytes.split(|byte| *byte == b'\n') {
        let mut rest = line.strip_suffix(b"\r").unwrap_or(line);
        while rest.len() > PART_BYTES_MAX {
            let mut cut = PART_BYTES_MAX;
            while cut > 1 && rest[cut] & 0xC0 == 0x80 {
                cut -= 1;
            }
            lines.push(field(b"PART", &rest[..cut]));
            rest = &rest[cut..];
        }
        lines.push(field(b"TEXT", rest));
    }
    lines.push(frame::line("END", &[]));
    lines
}

/// The most bytes at the end of a `.df` text that hold its trailer.
const TRAILER_BYTES_MAX: usize = 1_024;

/// The text of a `.df` in the code page that its trailer names, with the
/// count of the trailer for those bytes.
fn encoded(df: &str) -> Result<Vec<u8>, LinkError> {
    let mut start = df.len().saturating_sub(TRAILER_BYTES_MAX);
    while !df.is_char_boundary(start) {
        start += 1;
    }
    let Some(at) = df[start..].rfind("\n.\nPSC\n").map(|at| start + at + 1) else {
        return Ok(df.as_bytes().to_vec());
    };
    let Some(name) = df[at..]
        .lines()
        .find_map(|line| line.strip_prefix("cpstream="))
        .map(str::trim)
    else {
        return Ok(df.as_bytes().to_vec());
    };
    let unwritable = || {
        LinkError::Refused(format!(
            "Some text of the schema cannot be written in the code page {name}."
        ))
    };
    let mut bytes = match codepage::encoding(name) {
        codepage::Target::Utf8 => return Ok(df.as_bytes().to_vec()),
        codepage::Target::Ibm850 => codepage::ibm850(&df[..at]).ok_or_else(unwritable)?,
        codepage::Target::Latin1 => codepage::latin1(&df[..at]).map_err(|c| {
            LinkError::Refused(format!(
                "The character {} cannot be written in the code page {name}.",
                codepage::describe(c)
            ))
        })?,
        codepage::Target::Other(encoding) => {
            let (bytes, _, had_errors) = encoding.encode(&df[..at]);
            if had_errors {
                return Err(unwritable());
            }
            bytes.into_owned()
        }
        codepage::Target::Unknown => {
            return Err(LinkError::Refused(format!(
                "The app cannot write the code page {name}."
            )));
        }
    };
    let count = bytes.len().saturating_add(2);
    bytes.extend_from_slice(format!(".\nPSC\ncpstream={name}\n.\n{count:010}\n").as_bytes());
    Ok(bytes)
}

/// The code pages of OpenEdge as encodings.
pub mod codepage {
    use encoding_rs::Encoding;

    pub enum Target {
        Utf8,
        Ibm850,
        Latin1,
        Other(&'static Encoding),
        Unknown,
    }

    #[rustfmt::skip]
    const IBM850_HIGH: [char; 128] = [
        'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å',
        'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', 'ø', '£', 'Ø', '×', 'ƒ',
        'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '®', '¬', '½', '¼', '¡', '«', '»',
        '░', '▒', '▓', '│', '┤', 'Á', 'Â', 'À', '©', '╣', '║', '╗', '╝', '¢', '¥', '┐',
        '└', '┴', '┬', '├', '─', '┼', 'ã', 'Ã', '╚', '╔', '╩', '╦', '╠', '═', '╬', '¤',
        'ð', 'Ð', 'Ê', 'Ë', 'È', 'ı', 'Í', 'Î', 'Ï', '┘', '┌', '█', '▄', '¦', 'Ì', '▀',
        'Ó', 'ß', 'Ô', 'Ò', 'õ', 'Õ', 'µ', 'þ', 'Þ', 'Ú', 'Û', 'Ù', 'ý', 'Ý', '¯', '´',
        '\u{ad}', '±', '‗', '¾', '¶', '§', '÷', '¸', '°', '¨', '·', '¹', '³', '²', '■', '\u{a0}',
    ];

    pub fn encoding(name: &str) -> Target {
        let lower = name.to_ascii_lowercase();
        let label = match lower.as_str() {
            "utf-8" | "utf8" => return Target::Utf8,
            "ibm850" | "850" => return Target::Ibm850,
            _ if is_latin1(name) => return Target::Latin1,
            "big-5" => "big5".to_string(),
            "1250" | "1251" | "1252" | "1253" | "1254" | "1255" | "1256" | "1257" | "1258" => {
                format!("windows-{lower}")
            }
            _ => lower.replace("iso8859", "iso-8859"),
        };
        match Encoding::for_label(label.as_bytes()) {
            Some(found) if found == encoding_rs::UTF_8 => Target::Utf8,
            Some(found) => Target::Other(found),
            None => Target::Unknown,
        }
    }

    /// Whether `name` is ISO 8859-1, where each of the first 256 characters
    /// is one byte of the same value. The web encoding of that name is
    /// windows-1252, which is not the same.
    #[must_use]
    pub fn is_latin1(name: &str) -> bool {
        ["iso8859-1", "iso-8859-1", "latin1"]
            .iter()
            .any(|label| name.eq_ignore_ascii_case(label))
    }

    /// The bytes of `text` in ISO 8859-1, or the first character that it
    /// cannot hold.
    ///
    /// # Errors
    ///
    /// The first character above U+00FF.
    pub fn latin1(text: &str) -> Result<Vec<u8>, char> {
        text.chars()
            .map(|c| u8::try_from(u32::from(c)).map_err(|_| c))
            .collect()
    }

    /// A character for a message: itself and its number.
    #[must_use]
    pub fn describe(c: char) -> String {
        if c.is_control() {
            format!("U+{:04X}", u32::from(c))
        } else {
            format!("{c} (U+{:04X})", u32::from(c))
        }
    }

    pub fn ibm850(text: &str) -> Option<Vec<u8>> {
        text.chars().map(ibm850_byte).collect()
    }

    /// The byte of a character in IBM850, when it has one.
    #[must_use]
    pub fn ibm850_byte(c: char) -> Option<u8> {
        if c.is_ascii() {
            return u8::try_from(u32::from(c)).ok();
        }
        let at = IBM850_HIGH.iter().position(|high| *high == c)?;
        u8::try_from(at + 0x80).ok()
    }

    /// The character of a byte in IBM850.
    #[must_use]
    pub fn ibm850_char(byte: u8) -> char {
        match byte.checked_sub(0x80) {
            Some(high) => IBM850_HIGH[usize::from(high)],
            None => char::from(byte),
        }
    }
}
