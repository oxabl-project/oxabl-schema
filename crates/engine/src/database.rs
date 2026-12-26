use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use oxabl_schema_api::{
    Access, AttributeChange, ChangeKind, Command, Connection, ConnectionState, Event, Failure,
    FailureKind, Migration, ObjectChange, Reply, Simulation, SimulationStep, StepAction, VersionId,
};
use oxabl_schema_image::{Image, not_kept_sentence};
use oxabl_schema_link::{Cancel, Dialer, Link, LinkError, Storage};

use crate::connections;
use crate::exports::Exports;
use crate::{Connected, DatabaseJob, Run, Saved, SchemaJob, Shared, Step};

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
            | Command::AddConnection { .. }
            | Command::RemoveConnection { .. }
            | Command::Connect { .. }
            | Command::TestConnection { .. }
            | Command::Disconnect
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
    pub(crate) shared: Arc<Shared>,
    dialer: Box<dyn Dialer>,
    pub(crate) link: Option<Box<dyn Link>>,
    pub(crate) last_exports: Option<Exports>,
}

impl DatabaseSide {
    pub fn new(shared: Arc<Shared>, dialer: Box<dyn Dialer>) -> DatabaseSide {
        DatabaseSide {
            shared,
            dialer,
            link: None,
            last_exports: None,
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
            DatabaseJob::Dump(command) => match self.dump_noted(cancel, events) {
                Ok(dumped) => Step::Schema(SchemaJob::WithDatabase(command, Box::new(dumped))),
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
            Command::AddConnection { connection } => connections::add(&self.shared, connection),
            Command::RemoveConnection { name } => self.remove_connection(&name),
            Command::Connect { name } => self.connect(&name, cancel, events),
            Command::TestConnection { connection } => self.test_connection(&connection, cancel),
            Command::Disconnect => {
                self.disconnect(events);
                Ok(Reply::Done)
            }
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

    fn saved(&self) -> Result<Vec<Saved>, Failure> {
        self.shared.world().saved().map_err(world_failure)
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
        let mut list = self.saved()?;
        let full = list.len() >= CONNECTIONS_MAX;
        match list
            .iter_mut()
            .find(|old| old.connection.name == connection.name)
        {
            Some(old) => old.connection = connection,
            None if full => {
                return Err(failure(
                    FailureKind::Invalid,
                    "There are too many connections.",
                ));
            }
            None => {
                connections::not_earlier(&list, &connection.name, None)?;
                list.push(Saved {
                    connection,
                    earlier_names: Vec::new(),
                });
            }
        }
        self.shared
            .world()
            .keep_saved(&list)
            .map_err(world_failure)?;
        Ok(Reply::Done)
    }

    fn remove_connection(&mut self, name: &str) -> Result<Reply, Failure> {
        let mut list = self.saved()?;
        let before = list.len();
        list.retain(|old| old.connection.name != name);
        if list.len() == before {
            return Err(failure(
                FailureKind::NotFound,
                format!("There is no connection {name}."),
            ));
        }
        self.shared
            .world()
            .keep_saved(&list)
            .map_err(world_failure)?;
        Ok(Reply::Done)
    }

    fn test_connection(&self, connection: &Connection, cancel: &Cancel) -> Result<Reply, Failure> {
        if connection.name.trim().is_empty() || connection.command.is_empty() {
            return Err(failure(
                FailureKind::Invalid,
                "A connection needs a name and a command.",
            ));
        }
        let link = self
            .dialer
            .dial(connection, cancel)
            .map_err(|error| link_failure(&error))?;
        Ok(Reply::ConnectionState(ConnectionState::Connected {
            name: connection.name.clone(),
            access: connection.access,
            facts: link.facts().clone(),
        }))
    }

    /// Dials `name`. The connection before it stays until the new one works,
    /// unless it is the same, whose database may let only one session in.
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
        let before = self.shared.state();
        let again = matches!(&before, ConnectionState::Connected { name: old, .. } if *old == connection.name);
        if again || self.link.is_none() {
            self.disconnect(events);
        }
        self.shared.set_state(ConnectionState::Connecting {
            name: connection.name.clone(),
        });
        self.shared.announce(Event::ConnectionChanged, events);
        let dialed = self.dialer.dial(&connection, cancel);
        events.push(Event::ConnectionChanged);
        let error = match dialed {
            Ok(link) => return Ok(self.connected(connection, link)),
            Err(error) => error,
        };
        let failure = link_failure(&error);
        let state = if self.link.is_some() {
            before
        } else if error == LinkError::Cancelled {
            ConnectionState::Disconnected
        } else {
            ConnectionState::Failed {
                name: name.to_string(),
                message: failure.message.clone(),
            }
        };
        self.shared.set_state(state);
        Err(failure)
    }

    fn connected(&mut self, connection: Connection, link: Box<dyn Link>) -> Reply {
        let facts = link.facts().clone();
        let state = ConnectionState::Connected {
            name: connection.name.clone(),
            access: connection.access,
            facts: facts.clone(),
        };
        self.shared.set_state(state.clone());
        self.shared.set_connected(Some(Connected {
            access: connection.access,
            connection,
            facts,
        }));
        self.link = Some(link);
        Reply::ConnectionState(state)
    }

    fn disconnect(&mut self, events: &mut Vec<Event>) {
        if self.shared.state() == ConnectionState::Disconnected {
            return;
        }
        self.link = None;
        self.shared.set_connected(None);
        self.shared.set_state(ConnectionState::Disconnected);
        events.push(Event::ConnectionChanged);
    }

    /// Runs `request` on the link. A lost link is closed.
    pub(crate) fn with_link<T>(
        &mut self,
        events: &mut Vec<Event>,
        request: impl FnOnce(&mut dyn Link) -> Result<T, LinkError>,
    ) -> Result<T, Failure> {
        let link = self.link.as_deref_mut().ok_or_else(not_connected)?;
        request(link).map_err(|error| {
            if let LinkError::Lost(message) | LinkError::Start(message) = &error {
                let name = self.shared.connected().map(|c| c.connection.name);
                self.link = None;
                self.shared.set_connected(None);
                self.shared.set_state(ConnectionState::Failed {
                    name: name.unwrap_or_default(),
                    message: lost(message),
                });
                events.push(Event::ConnectionChanged);
            }
            link_failure(&error)
        })
    }

    pub(crate) fn develop(&self, confirm: &str) -> Result<Connected, Failure> {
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

    pub(crate) fn dump(
        &mut self,
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> Result<Image, Failure> {
        let text = self.with_link(events, |link| link.dump(cancel))?;
        load(&text)
    }

    /// [`DatabaseSide::dump`], and what the image does not keep of the dump.
    fn dump_noted(
        &mut self,
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> Result<(Image, Option<String>), Failure> {
        let text = self.with_link(events, |link| link.dump(cancel))?;
        let image = load(&text)?;
        let note = not_kept_sentence(&image.not_kept(&text));
        Ok((image, note))
    }

    fn simulate(&mut self, run: &Run, cancel: &Cancel) -> Result<Reply, Failure> {
        let connected = self.shared.connected().ok_or_else(not_connected)?;
        let mut steps = Steps::new(self.shared.clone());
        let checked = steps.step("Check the migration", || match &run.problem {
            Some(problem) => Err(problem.clone()),
            None => Ok(()),
        });
        if checked.is_none() {
            return Ok(steps.reply());
        }
        let scratch = steps.step("Make a test database", || {
            self.dialer
                .dial_scratch(&connected.connection, cancel)
                .map_err(|error| link_failure(&error).message)
        });
        let Some(mut link) = scratch else {
            return Ok(steps.reply());
        };
        let link = link.as_mut();
        let from = run.from().to_df();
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
                steps.version = Some(run.version);
                steps.step("Compare with the new version", || differ(&image, run.to()));
            }
        }
        Ok(steps.reply())
    }
}

/// Runs the steps of each migration on a test database. `false` when a step failed.
fn run_migration(steps: &mut Steps, link: &mut dyn Link, run: &Run, cancel: &Cancel) -> bool {
    for leg in &run.legs {
        steps.version = Some(leg.version);
        for planned in planned(&leg.migration) {
            let done = steps.noted(&planned.name, || {
                match run_action(link, &planned, leg.version, cancel) {
                    Ok(Ended::Passed(note)) => Ok(((), note)),
                    Ok(Ended::Stopped(message)) | Err(message) => Err(message),
                }
            });
            if done.is_none() {
                return false;
            }
        }
    }
    true
}

/// How a step on a test database ended.
pub(crate) enum Ended {
    /// It passed, with what a script printed.
    Passed(Option<String>),
    /// It did not pass, such as a script that failed or a step for a person.
    Stopped(String),
}

/// Runs one step on a link.
pub(crate) fn run_action(
    link: &mut dyn Link,
    planned: &Planned<'_>,
    version: VersionId,
    cancel: &Cancel,
) -> Result<Ended, String> {
    let storage = |done: Result<Storage, LinkError>| match done {
        Ok(Storage::Done) => Ok(Ended::Passed(None)),
        Ok(Storage::ForPerson(line)) => Ok(Ended::Stopped(for_person(&line))),
        Err(error) => Err(link_failure(&error).message),
    };
    match planned.action {
        Action::Load(df) => load_df(link, df, cancel).map(|()| Ended::Passed(None)),
        Action::Script(abl) => match link.run(
            &Exports::Simulate.place(abl, version, planned.repeat),
            cancel,
        ) {
            Ok(run) if run.passed => {
                let output = run.output.trim();
                Ok(Ended::Passed(
                    (!output.is_empty()).then(|| output.to_string()),
                ))
            }
            Ok(run) => Ok(Ended::Stopped(run.output)),
            Err(error) => Err(link_failure(&error).message),
        },
        Action::Activate { table, index } => storage(link.activate_index(table, index, cancel)),
        Action::Move { table, index, area } => {
            storage(link.move_to_area(table, index, area, cancel))
        }
        Action::Person(text) => Ok(Ended::Stopped(for_person(text))),
    }
}

/// The message of a step that a person does before the next apply.
pub(crate) fn for_person(what: &str) -> String {
    let what = what.trim_end_matches('.');
    format!("For you to do: {what}. Then apply again, and the app checks it.")
}

/// What one step of a migration does.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Action<'m> {
    Script(&'m str),
    Load(&'m str),
    Activate {
        table: &'m str,
        index: &'m str,
    },
    Move {
        table: &'m str,
        index: Option<&'m str>,
        area: &'m str,
    },
    Person(&'m str),
}

impl Action<'_> {
    /// Whether the step changes the schema that a dump shows.
    pub fn changes_schema(self) -> bool {
        matches!(
            self,
            Action::Load(_) | Action::Activate { .. } | Action::Move { .. }
        )
    }
}

pub(crate) struct Planned<'m> {
    pub name: String,
    pub action: Action<'m>,
    /// A script that the app wrote to be safe to run again.
    pub again: bool,
    /// A script that an earlier step ran already.
    pub repeat: bool,
}

/// What the first line of a script that the app wrote says when it may run twice.
const SAFE_AGAIN: &str = "Safe to run again.";

/// The steps of a migration in the order of [`Migration::steps`].
pub(crate) fn planned(migration: &Migration) -> Vec<Planned<'_>> {
    let mut ran = BTreeSet::new();
    migration
        .steps
        .iter()
        .filter_map(|step| {
            let mut again = false;
            let mut repeat = false;
            let action = match &step.action {
                StepAction::Load { section } => {
                    let found = migration.sections.iter().find(|s| s.kind == *section)?;
                    Action::Load(&found.df)
                }
                StepAction::Script { name } => {
                    let found = migration.scripts.iter().find(|s| &s.name == name)?;
                    let head = found.abl.lines().next().unwrap_or_default();
                    again = found.generated && head.contains(SAFE_AGAIN);
                    repeat = !ran.insert(name.as_str());
                    Action::Script(&found.abl)
                }
                StepAction::ActivateIndex { table, index } => Action::Activate { table, index },
                StepAction::Move { table, index, area } => Action::Move {
                    table,
                    index: index.as_deref(),
                    area,
                },
                StepAction::ForPerson { text } => Action::Person(text),
            };
            Some(Planned {
                name: step.name.clone(),
                action,
                again,
                repeat,
            })
        })
        .collect()
}

struct Steps {
    list: Vec<SimulationStep>,
    /// The version of the steps from now on.
    version: Option<VersionId>,
    shared: Arc<Shared>,
}

impl Steps {
    fn new(shared: Arc<Shared>) -> Steps {
        Steps {
            list: Vec::new(),
            version: None,
            shared,
        }
    }

    fn step<T>(&mut self, name: &str, work: impl FnOnce() -> Result<T, String>) -> Option<T> {
        self.noted(name, || work().map(|value| (value, None)))
    }

    /// A step that can pass with a message, such as what a script printed.
    fn noted<T>(
        &mut self,
        name: &str,
        work: impl FnOnce() -> Result<(T, Option<String>), String>,
    ) -> Option<T> {
        announce_start(&self.shared, name, self.version, &mut Vec::new());
        let started = Instant::now();
        let result = work();
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let (passed, message, value) = match result {
            Ok((value, note)) => (true, note, Some(value)),
            Err(message) => (false, Some(message), None),
        };
        let step = SimulationStep {
            name: name.to_string(),
            passed,
            elapsed_ms,
            message,
            version: self.version,
            todo: None,
        };
        announce_end(&self.shared, &step, &mut Vec::new());
        self.list.push(step);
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

/// Tells the clients that a step starts. `events` gets it when no client listens.
pub(crate) fn announce_start(
    shared: &Shared,
    name: &str,
    version: Option<VersionId>,
    events: &mut Vec<Event>,
) {
    let event = Event::StepStarted {
        name: name.to_string(),
        version,
    };
    shared.announce(event, events);
}

/// Tells the clients that a step ended.
pub(crate) fn announce_end(shared: &Shared, step: &SimulationStep, events: &mut Vec<Event>) {
    let event = Event::StepEnded { step: step.clone() };
    shared.announce(event, events);
}

pub(crate) fn load_df(link: &mut dyn Link, df: &str, cancel: &Cancel) -> Result<(), String> {
    link.load(df, cancel)
        .map_err(|error| link_failure(&error).message)
}

pub(crate) fn run_abl(link: &mut dyn Link, abl: &str, cancel: &Cancel) -> Result<(), String> {
    match link.run(abl, cancel) {
        Ok(run) if run.passed => Ok(()),
        Ok(run) => Err(run.output),
        Err(error) => Err(link_failure(&error).message),
    }
}

/// The image of a dump. A dump that does not read whole is refused, so
/// that no object is left out without a word.
pub(crate) fn load(text: &str) -> Result<Image, Failure> {
    const SHOWN_MAX: usize = 3;
    let loaded =
        Image::from_df(text).map_err(|error| failure(FailureKind::Database, error.to_string()))?;
    if loaded.problems.is_empty() {
        return Ok(loaded.image);
    }
    let shown = loaded.problems[..loaded.problems.len().min(SHOWN_MAX)].join(" ");
    let more = loaded.problems.len().saturating_sub(SHOWN_MAX);
    let tail = if more > 0 {
        format!(" And {more} more.")
    } else {
        String::new()
    };
    Err(failure(
        FailureKind::Database,
        format!("The app cannot read all of the schema of the database. {shown}{tail}"),
    ))
}

/// Whether a database sets the attribute itself: the place of a field in a
/// record, and the SQL width or the storage that a `.df` file leaves out.
fn assigned(attribute: &AttributeChange) -> bool {
    match attribute.keyword.as_str() {
        "POSITION" => true,
        "MAX-WIDTH" => attribute.new.is_none(),
        _ => attribute.physical && attribute.new.is_none(),
    }
}

/// Whether a change is more than an attribute that the database sets.
fn matters(change: &ObjectChange) -> bool {
    let own = matches!(
        change.kind,
        Some(ChangeKind::Added | ChangeKind::Removed | ChangeKind::Renamed)
    );
    own || change.attributes.iter().any(|a| !assigned(a)) || change.members.iter().any(matters)
}

/// `Ok` when the schema of a database has no change from `wanted` other than
/// what the database fills in.
pub(crate) fn differ(found: &Image, wanted: &Image) -> Result<(), String> {
    const NAMES_MAX: usize = 5;
    let changes = oxabl_schema_migrate::changes(found, wanted, &[]);
    let names: Vec<&str> = changes
        .objects
        .iter()
        .filter(|change| matters(change))
        .map(|change| change.object.name.as_str())
        .collect();
    if names.is_empty() {
        return Ok(());
    }
    let more = names.len().saturating_sub(NAMES_MAX);
    let tail = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    let shown = names[..names.len().min(NAMES_MAX)].join(", ");
    Err(format!("These differ: {shown}{tail}."))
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

fn lost(message: &str) -> String {
    format!("The connection was lost. {message}")
}

/// The failure of a link error. Its message is a plain sentence, and after
/// a blank line what the runtime printed.
pub fn link_failure(error: &LinkError) -> Failure {
    match error {
        LinkError::Start(message) | LinkError::Refused(message) | LinkError::Slow(message) => {
            failure(FailureKind::Database, message.clone())
        }
        LinkError::Lost(message) => failure(FailureKind::Database, lost(message)),
        LinkError::ReadOnly => failure(FailureKind::Refused, "This connection is read-only."),
        LinkError::Cancelled => failure(FailureKind::Cancelled, "Cancelled."),
    }
}

impl DatabaseSide {
    /// Forgets the link after a panic left it in a state that is not known.
    pub fn reset(&mut self, events: &mut Vec<Event>) {
        self.shared.set_state(ConnectionState::Disconnected);
        self.link = None;
        self.shared.set_connected(None);
        events.push(Event::ConnectionChanged);
    }
}
