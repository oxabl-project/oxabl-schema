use std::sync::Arc;
use std::time::Instant;

use oxabl_schema_api::{
    Access, Command, Connection, ConnectionState, Event, Failure, FailureKind, Reply, ScriptPhase,
    Simulation, SimulationStep,
};
use oxabl_schema_image::Image;
use oxabl_schema_link::{Cancel, Dialer, Link, LinkError};

use crate::{Connected, DatabaseJob, Run, SchemaJob, Shared, Step};

/// The most saved connections.
pub const CONNECTIONS_MAX: usize = 256;

/// The most rows of one page or hits of one search.
pub const ROWS_MAX: u32 = 10_000;

/// Whether the database thread runs the command from its start.
pub fn owns(command: &Command) -> bool {
    matches!(
        command,
        Command::Connections
            | Command::SaveConnection { .. }
            | Command::RemoveConnection { .. }
            | Command::Connect { .. }
            | Command::Disconnect
            | Command::ConnectionState
            | Command::Rows { .. }
            | Command::SearchRows { .. }
            | Command::Measure
            | Command::RunScript { .. }
    )
}

fn failure(kind: FailureKind, message: impl Into<String>) -> Failure {
    Failure::new(kind, message)
}

fn not_connected() -> Failure {
    failure(FailureKind::NotConnected, "Connect to a database first.")
}

fn world_failure(message: String) -> Failure {
    failure(FailureKind::Storage, message)
}

pub struct DatabaseSide {
    shared: Arc<Shared>,
    dialer: Box<dyn Dialer>,
    link: Option<Box<dyn Link>>,
    state: ConnectionState,
}

impl DatabaseSide {
    pub fn new(shared: Arc<Shared>, dialer: Box<dyn Dialer>) -> DatabaseSide {
        DatabaseSide {
            shared,
            dialer,
            link: None,
            state: ConnectionState::Disconnected,
        }
    }

    pub fn run(&mut self, job: DatabaseJob, cancel: &Cancel, events: &mut Vec<Event>) -> Step {
        if cancel.is_cancelled() {
            return Step::Done(Err(failure(FailureKind::Cancelled, "Cancelled.")));
        }
        match job {
            DatabaseJob::Command(Command::Measure) => match self.measure(cancel, events) {
                Ok(telemetry) => Step::Schema(SchemaJob::Measured(Box::new(telemetry))),
                Err(failure) => Step::Done(Err(failure)),
            },
            DatabaseJob::Command(command) => Step::Done(self.command(command, cancel, events)),
            DatabaseJob::Dump(command) => match self.dump(cancel, events) {
                Ok(image) => Step::Schema(SchemaJob::WithDatabase(command, Box::new(image))),
                Err(failure) => Step::Done(Err(failure)),
            },
            DatabaseJob::Simulate(run) => Step::Done(self.simulate(&run, cancel)),
            DatabaseJob::Apply(run) => Step::Done(self.apply(&run, cancel, events)),
        }
    }

    fn command(
        &mut self,
        command: Command,
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> Result<Reply, Failure> {
        match command {
            Command::Connections => Ok(Reply::Connections(self.connections()?)),
            Command::SaveConnection { connection } => self.save_connection(connection),
            Command::RemoveConnection { name } => self.remove_connection(&name),
            Command::Connect { name } => self.connect(&name, cancel, events),
            Command::Disconnect => {
                self.disconnect(events);
                Ok(Reply::Done)
            }
            Command::ConnectionState => Ok(Reply::ConnectionState(self.state.clone())),
            Command::Rows { query } => {
                check_limit(query.limit)?;
                let page = self.with_link(events, |link| link.rows(&query, cancel))?;
                Ok(Reply::Rows(page))
            }
            Command::SearchRows { query } => {
                check_limit(query.limit)?;
                let found = self.with_link(events, |link| link.search(&query, cancel))?;
                Ok(Reply::SearchRows(found))
            }
            Command::RunScript { abl, confirm } => {
                self.develop(&confirm)?;
                let run = self.with_link(events, |link| link.run(&abl, cancel))?;
                Ok(Reply::ScriptRun(run))
            }
            _ => Err(failure(FailureKind::Invalid, "This command is not ready.")),
        }
    }

    fn connections(&self) -> Result<Vec<Connection>, Failure> {
        self.shared.world().connections().map_err(world_failure)
    }

    fn save_connection(&mut self, connection: Connection) -> Result<Reply, Failure> {
        let name = connection.name.trim();
        if name.is_empty() || connection.command.is_empty() {
            return Err(failure(
                FailureKind::Invalid,
                "A connection needs a name and a command.",
            ));
        }
        let mut list = self.connections()?;
        let full = list.len() >= CONNECTIONS_MAX;
        match list.iter_mut().find(|old| old.name == connection.name) {
            Some(old) => *old = connection,
            None if full => {
                return Err(failure(
                    FailureKind::Invalid,
                    "There are too many connections.",
                ));
            }
            None => list.push(connection),
        }
        self.shared
            .world()
            .save_connections(&list)
            .map_err(world_failure)?;
        Ok(Reply::Done)
    }

    fn remove_connection(&mut self, name: &str) -> Result<Reply, Failure> {
        let mut list = self.connections()?;
        let before = list.len();
        list.retain(|old| old.name != name);
        if list.len() == before {
            return Err(failure(
                FailureKind::NotFound,
                format!("There is no connection {name}."),
            ));
        }
        self.shared
            .world()
            .save_connections(&list)
            .map_err(world_failure)?;
        Ok(Reply::Done)
    }

    fn connect(
        &mut self,
        name: &str,
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> Result<Reply, Failure> {
        let connection = self
            .connections()?
            .into_iter()
            .find(|connection| connection.name == name)
            .ok_or_else(|| {
                failure(
                    FailureKind::NotFound,
                    format!("There is no connection {name}."),
                )
            })?;
        self.disconnect(events);
        match self.dialer.dial(&connection, cancel) {
            Ok(link) => {
                let facts = link.facts().clone();
                self.state = ConnectionState::Connected {
                    name: connection.name.clone(),
                    access: connection.access,
                    facts: facts.clone(),
                };
                self.shared.set_connected(Some(Connected {
                    access: connection.access,
                    connection,
                    facts,
                }));
                self.link = Some(link);
                events.push(Event::ConnectionChanged);
                Ok(Reply::ConnectionState(self.state.clone()))
            }
            Err(error) => {
                let failure = link_failure(&error);
                if error != LinkError::Cancelled {
                    self.state = ConnectionState::Failed {
                        name: name.to_string(),
                        message: failure.message.clone(),
                    };
                    events.push(Event::ConnectionChanged);
                }
                Err(failure)
            }
        }
    }

    fn disconnect(&mut self, events: &mut Vec<Event>) {
        if self.state == ConnectionState::Disconnected {
            return;
        }
        self.link = None;
        self.shared.set_connected(None);
        self.state = ConnectionState::Disconnected;
        events.push(Event::ConnectionChanged);
    }

    /// Runs `request` on the link. A lost link is closed.
    fn with_link<T>(
        &mut self,
        events: &mut Vec<Event>,
        request: impl FnOnce(&mut dyn Link) -> Result<T, LinkError>,
    ) -> Result<T, Failure> {
        let link = self.link.as_deref_mut().ok_or_else(not_connected)?;
        request(link).map_err(|error| {
            if let LinkError::Lost(message) = &error {
                let name = self.shared.connected().map(|c| c.connection.name);
                self.link = None;
                self.shared.set_connected(None);
                self.state = ConnectionState::Failed {
                    name: name.unwrap_or_default(),
                    message: message.clone(),
                };
                events.push(Event::ConnectionChanged);
            }
            link_failure(&error)
        })
    }

    fn develop(&self, confirm: &str) -> Result<Connected, Failure> {
        let connected = self.shared.connected().ok_or_else(not_connected)?;
        if connected.access != Access::Develop {
            return Err(failure(
                FailureKind::Refused,
                "This connection is read-only.",
            ));
        }
        if confirm != connected.connection.name {
            return Err(failure(
                FailureKind::Refused,
                format!("Type {} to confirm.", connected.connection.name),
            ));
        }
        Ok(connected)
    }

    fn measure(
        &mut self,
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> Result<oxabl_schema_api::Telemetry, Failure> {
        self.with_link(events, |link| link.measure(cancel))
    }

    fn dump(&mut self, cancel: &Cancel, events: &mut Vec<Event>) -> Result<Image, Failure> {
        let text = self.with_link(events, |link| link.dump(cancel))?;
        load(&text)
    }

    fn simulate(&mut self, run: &Run, cancel: &Cancel) -> Result<Reply, Failure> {
        let connected = self.shared.connected().ok_or_else(not_connected)?;
        let mut steps = Steps::default();
        let scratch = steps.step("Make a test database", || {
            self.dialer
                .dial_scratch(&connected.connection, cancel)
                .map_err(|error| link_failure(&error).message)
        });
        let Some(mut link) = scratch else {
            return Ok(steps.reply());
        };
        let link = link.as_mut();
        let from = run.from.to_df();
        let loaded = steps.step("Load the old schema", || load_df(link, &from, cancel));
        let filled = loaded.is_some()
            && steps
                .step("Make test rows", || run_abl(link, &run.rows, cancel))
                .is_some();
        if filled && run_migration(&mut steps, link, run, cancel) {
            let dumped = steps.step("Read the new schema", || {
                link.dump(cancel)
                    .map_err(|error| link_failure(&error).message)
                    .and_then(|text| load(&text).map_err(|f| f.message))
            });
            if let Some(image) = dumped {
                steps.step("Compare with the new version", || same(&image, &run.to));
            }
        }
        Ok(steps.reply())
    }

    fn apply(
        &mut self,
        run: &Run,
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> Result<Reply, Failure> {
        self.develop(&run.confirm)?;
        let current = self.dump(cancel, events)?;
        if let Err(message) = same(&current, &run.from) {
            return Err(failure(
                FailureKind::Refused,
                format!(
                    "The database is not at the version before {}. {message}",
                    run.version.0
                ),
            ));
        }
        let link = self.link.as_deref_mut().ok_or_else(not_connected)?;
        let mut steps = Steps::default();
        run_migration(&mut steps, link, run, cancel);
        events.push(Event::ConnectionChanged);
        Ok(steps.reply())
    }
}

/// Runs the scripts and sections of a migration. `false` when a step failed.
fn run_migration(steps: &mut Steps, link: &mut dyn Link, run: &Run, cancel: &Cancel) -> bool {
    let migration = &run.migration;
    let scripts = |phase: ScriptPhase| migration.scripts.iter().filter(move |s| s.phase == phase);
    for script in scripts(ScriptPhase::Before) {
        let name = format!("Run {}", script.name);
        if steps
            .step(&name, || run_abl(link, &script.abl, cancel))
            .is_none()
        {
            return false;
        }
    }
    let mut sections: Vec<&str> = migration.sections.iter().map(|s| s.df.as_str()).collect();
    if sections.is_empty() && !migration.up.is_empty() {
        sections.push(&migration.up);
    }
    for (at, df) in sections.into_iter().enumerate() {
        let name = format!("Load part {}", at + 1);
        if steps.step(&name, || load_df(link, df, cancel)).is_none() {
            return false;
        }
    }
    for script in scripts(ScriptPhase::After) {
        let name = format!("Run {}", script.name);
        if steps
            .step(&name, || run_abl(link, &script.abl, cancel))
            .is_none()
        {
            return false;
        }
    }
    true
}

#[derive(Default)]
struct Steps {
    list: Vec<SimulationStep>,
}

impl Steps {
    fn step<T>(&mut self, name: &str, work: impl FnOnce() -> Result<T, String>) -> Option<T> {
        let started = Instant::now();
        let result = work();
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let (passed, message, value) = match result {
            Ok(value) => (true, None, Some(value)),
            Err(message) => (false, Some(message), None),
        };
        self.list.push(SimulationStep {
            name: name.to_string(),
            passed,
            elapsed_ms,
            message,
        });
        value
    }

    fn reply(self) -> Reply {
        let passed = !self.list.is_empty() && self.list.iter().all(|step| step.passed);
        Reply::Simulation(Simulation {
            passed,
            steps: self.list,
        })
    }
}

fn load_df(link: &mut dyn Link, df: &str, cancel: &Cancel) -> Result<(), String> {
    link.load(df, cancel)
        .map_err(|error| link_failure(&error).message)
}

fn run_abl(link: &mut dyn Link, abl: &str, cancel: &Cancel) -> Result<(), String> {
    match link.run(abl, cancel) {
        Ok(run) if run.passed => Ok(()),
        Ok(run) => Err(run.output),
        Err(error) => Err(link_failure(&error).message),
    }
}

fn load(text: &str) -> Result<Image, Failure> {
    Image::from_df(text)
        .map(|loaded| loaded.image)
        .map_err(|error| failure(FailureKind::Database, error.to_string()))
}

/// `Ok` when the two images hold the same objects.
fn same(found: &Image, wanted: &Image) -> Result<(), String> {
    const NAMES_MAX: usize = 5;
    let keys = found.changed_keys(wanted);
    if keys.is_empty() {
        return Ok(());
    }
    let names: Vec<&str> = keys.iter().take(NAMES_MAX).map(|key| key.name()).collect();
    let more = keys.len().saturating_sub(NAMES_MAX);
    let tail = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    Err(format!("These differ: {}{tail}.", names.join(", ")))
}

fn check_limit(limit: u32) -> Result<(), Failure> {
    if limit == 0 || limit > ROWS_MAX {
        return Err(failure(
            FailureKind::Invalid,
            format!("Ask for 1 to {ROWS_MAX} rows."),
        ));
    }
    Ok(())
}

pub fn link_failure(error: &LinkError) -> Failure {
    match error {
        LinkError::Start(message) => failure(
            FailureKind::Database,
            format!("The database did not start: {message}"),
        ),
        LinkError::Lost(message) => failure(
            FailureKind::Database,
            format!("The connection was lost: {message}"),
        ),
        LinkError::Refused(message) => failure(FailureKind::Database, message.clone()),
        LinkError::ReadOnly => failure(FailureKind::Refused, "This connection is read-only."),
        LinkError::Cancelled => failure(FailureKind::Cancelled, "Cancelled."),
    }
}

impl DatabaseSide {
    /// Forgets the link after a panic left it in a state that is not known.
    pub fn reset(&mut self, events: &mut Vec<Event>) {
        self.state = ConnectionState::Disconnected;
        self.link = None;
        self.shared.set_connected(None);
        events.push(Event::ConnectionChanged);
    }
}
