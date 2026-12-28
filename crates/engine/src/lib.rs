//! Runs every command of the app.
//!
//! [`Engine`] is one thread's state with its outside world behind traits.
//! [`Client`] sends commands to an engine that runs on its own thread.

mod advice;
mod apply;
mod bundle_files;
mod catalog;
mod client;
pub mod codepage;
mod connections;
mod database;
mod differ;
mod discard;
mod edits;
mod exports;
mod find;
mod history;
mod legs;
mod memory;
mod migration;
mod project;
mod reads;
mod real;
mod report;
mod rows;
mod schema;
#[cfg(feature = "test-support")]
pub mod synthetic;
mod triggers;
mod views;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use oxabl_schema_api::{
    Access, AppliedMigration, Command, Connection, ConnectionState, DatabaseFacts, Event, Failure,
    FailureKind, Migration, Reply, Telemetry, VersionId,
};
use oxabl_schema_image::Image;
use oxabl_schema_link::{Cancel, Dialer};
use oxabl_schema_store::{Shelf, Store};

pub use client::{Client, Pending, SAVE_DELAY};

/// `Ok` when the schema of a database has no change from `wanted` but the
/// attributes that a database sets itself; else the names that differ.
///
/// # Errors
///
/// The names of the tables and sequences that differ.
pub fn database_matches(found: &Image, wanted: &Image) -> Result<(), String> {
    differ::differ(found, wanted)
}
pub use find::{FIND_LIMIT_MAX, FIND_TEXT_MAX};
pub use memory::MemoryShelf;
pub use real::RealWorld;

/// The most events that wait for one listener. A full listener is dropped.
pub const EVENTS_MAX: usize = 256;

/// The most undo steps of the working copy.
pub const UNDO_MAX: usize = 1_000;

/// The most hops of one command between the engine and the database thread.
const STEPS_MAX: usize = 4;

/// Reads the time and small files. A simulation gives its own.
pub trait World: Send {
    fn now_ms(&self) -> i64;
    fn author(&self) -> String;
    fn read(&self, path: &std::path::Path) -> Result<Vec<u8>, String>;
    /// Replaces the file as a whole.
    fn write(&self, path: &std::path::Path, bytes: &[u8]) -> Result<(), String>;
    /// What is at the path itself: a link is not followed.
    fn kind(&self, path: &std::path::Path) -> Result<PathKind, String>;
    fn remove(&self, path: &std::path::Path) -> Result<(), String>;
    /// The connections that the person saved.
    fn connections(&self) -> Result<Vec<Connection>, String>;
    fn save_connections(&self, connections: &[Connection]) -> Result<(), String>;
    /// The connections with the names that they had before. A world that does
    /// not keep earlier names gives none.
    fn saved(&self) -> Result<Vec<Saved>, String> {
        Ok(self
            .connections()?
            .into_iter()
            .map(|connection| Saved {
                connection,
                earlier_names: Vec::new(),
            })
            .collect())
    }
    /// Saves the connections with their earlier names, all or nothing.
    fn keep_saved(&self, saved: &[Saved]) -> Result<(), String> {
        let list: Vec<Connection> = saved.iter().map(|s| s.connection.clone()).collect();
        self.save_connections(&list)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathKind {
    Missing,
    File,
    Link,
    Other,
}

/// A saved connection and the names that it had before. A project that
/// recorded an apply under an earlier name finds the record by it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saved {
    pub connection: Connection,
    pub earlier_names: Vec<String>,
}

pub struct Parts {
    pub world: Box<dyn World>,
    pub shelf: Box<dyn Shelf>,
    pub dialer: Box<dyn Dialer>,
}

impl Parts {
    /// The file system, project files on it and the ABL runtime.
    #[must_use]
    pub fn real() -> Parts {
        Parts {
            world: Box::new(RealWorld::new()),
            shelf: Box::new(oxabl_schema_store::FileShelf::default()),
            dialer: Box::new(oxabl_schema_link::AblDialer::new()),
        }
    }
}

/// Hears an event while a request still runs.
pub(crate) type Notify = Arc<dyn Fn(Event) + Send + Sync>;

/// A project file that both threads write.
pub(crate) type StoreHandle = Arc<Mutex<Box<dyn Store>>>;

/// What both threads of an engine read.
pub(crate) struct Shared {
    world: Mutex<Box<dyn World>>,
    connected: Mutex<Option<Connected>>,
    state: Mutex<ConnectionState>,
    notify: Mutex<Option<Notify>>,
}

#[derive(Clone)]
pub(crate) struct Connected {
    pub connection: Connection,
    pub access: Access,
    pub facts: DatabaseFacts,
}

pub(crate) fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub fn world(&self) -> MutexGuard<'_, Box<dyn World>> {
        lock(&self.world)
    }

    pub fn connected(&self) -> Option<Connected> {
        lock(&self.connected).clone()
    }

    pub fn set_connected(&self, connected: Option<Connected>) {
        *lock(&self.connected) = connected;
    }

    pub fn state(&self) -> ConnectionState {
        lock(&self.state).clone()
    }

    pub fn set_state(&self, state: ConnectionState) {
        *lock(&self.state) = state;
    }

    pub fn set_notify(&self, notify: Notify) {
        *lock(&self.notify) = Some(notify);
    }

    /// Tells the clients now when they listen, or at the end of the request.
    pub fn announce(&self, event: Event, events: &mut Vec<Event>) {
        let notify = lock(&self.notify).clone();
        match notify {
            Some(notify) => notify(event),
            None => events.push(event),
        }
    }
}

/// The migration of one version, from the version before it.
pub(crate) struct Leg {
    pub version: VersionId,
    pub from_version: Option<VersionId>,
    pub migration: Migration,
    pub from: Image,
    pub to: Image,
}

/// Migrations that run in a database, one version after the other.
pub(crate) struct Run {
    pub version: VersionId,
    /// Never empty.
    pub legs: Vec<Leg>,
    /// Why the migrations must not run, for a simulation to report.
    pub problem: Option<String>,
    pub rows: String,
    pub confirm: String,
    /// Where a migration that runs in the connected database is recorded.
    pub record: Option<Record>,
}

impl Run {
    pub fn from(&self) -> &Image {
        &self.legs[0].from
    }

    pub fn to(&self) -> &Image {
        &self.legs[self.legs.len() - 1].to
    }
}

/// What an apply records, and what it continues.
pub(crate) struct Record {
    pub store: StoreHandle,
    pub connection: String,
    /// The record of the connection before this apply.
    pub previous: Option<AppliedMigration>,
    /// What a person says of a script that started before the app stopped:
    /// whether it ran.
    pub script_ran: Option<bool>,
}

pub(crate) enum DatabaseJob {
    Command(Command),
    /// Dumps the schema of the database, then runs the command with it.
    Dump(Command),
    Simulate(Box<Run>),
    Apply(Box<Run>),
}

pub(crate) enum SchemaJob {
    Command(Command),
    /// The schema of the database, and what the image does not keep of its dump.
    WithDatabase(Command, Box<(Image, Option<String>)>),
    Measured(Box<Telemetry>),
}

pub(crate) enum Step {
    Done(Result<Reply, Failure>),
    Schema(SchemaJob),
    Database(DatabaseJob),
}

impl Step {
    pub fn first(command: Command) -> Step {
        if database::owns(&command) {
            Step::Database(DatabaseJob::Command(command))
        } else {
            Step::Schema(SchemaJob::Command(command))
        }
    }
}

/// Counts of work that grow with the size of what changed, not with the time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkDone {
    /// Tables and sequences read from their text.
    pub objects_parsed: u64,
    /// Readings of a whole image for findings and relations.
    pub readings: u64,
}

pub struct Engine {
    schema: schema::SchemaSide,
    database: database::DatabaseSide,
}

impl Engine {
    #[must_use]
    pub fn new(parts: Parts) -> Engine {
        let shared = Arc::new(Shared {
            world: Mutex::new(parts.world),
            connected: Mutex::new(None),
            state: Mutex::new(ConnectionState::Disconnected),
            notify: Mutex::new(None),
        });
        Engine {
            schema: schema::SchemaSide::new(Arc::clone(&shared), parts.shelf),
            database: database::DatabaseSide::new(shared, parts.dialer),
        }
    }

    /// Runs one command. Adds what changed to `events`.
    pub fn run(
        &mut self,
        command: Command,
        cancel: &Cancel,
        events: &mut Vec<Event>,
    ) -> Result<Reply, Failure> {
        let mut step = Step::first(command);
        for _ in 0..STEPS_MAX {
            step = match step {
                Step::Done(reply) => return reply,
                Step::Schema(job) => self.schema.run(job, cancel, events),
                Step::Database(job) => self.database.run(job, cancel, events),
            };
        }
        match step {
            Step::Done(reply) => reply,
            _ => Err(Failure::new(
                FailureKind::Invalid,
                "The command did not end.",
            )),
        }
    }

    /// Saves the working copy now, when it changed since it was saved.
    ///
    /// # Errors
    ///
    /// A [`Failure`] when the project file refuses it.
    pub fn save_draft(&mut self) -> Result<(), Failure> {
        self.schema.save_draft()
    }

    /// The work that the engine has done so far, for budgets of work in tests.
    #[must_use]
    pub fn work_done(&self) -> WorkDone {
        WorkDone {
            objects_parsed: self.schema.caches.catalog.count,
            readings: self
                .schema
                .caches
                .readings_made
                .load(std::sync::atomic::Ordering::Relaxed),
        }
    }

    /// Whether the working copy has changes that are not saved.
    #[must_use]
    pub fn draft_unsaved(&self) -> bool {
        self.schema.draft_unsaved()
    }

    fn split(self) -> (schema::SchemaSide, database::DatabaseSide) {
        (self.schema, self.database)
    }
}
