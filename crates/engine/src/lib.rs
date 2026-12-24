//! Runs every command of the app.
//!
//! [`Engine`] is one thread's state with its outside world behind traits.
//! [`Client`] sends commands to an engine that runs on its own thread.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use oxabl_schema_api::{Command, Connection, Event, Failure, FailureKind, Reply};
use oxabl_schema_link::{Cancel, Dialer};
use oxabl_schema_store::Shelf;

/// The most events that wait for one listener. A full listener is dropped.
pub const EVENTS_MAX: usize = 256;

/// Reads the time and small files. A simulation gives its own.
pub trait World: Send {
    fn now_ms(&self) -> i64;
    fn author(&self) -> String;
    fn read(&self, path: &std::path::Path) -> Result<Vec<u8>, String>;
    /// Replaces the file as a whole.
    fn write(&self, path: &std::path::Path, bytes: &[u8]) -> Result<(), String>;
    /// The connections that the person saved.
    fn connections(&self) -> Result<Vec<Connection>, String>;
    fn save_connections(&self, connections: &[Connection]) -> Result<(), String>;
}

pub struct Parts {
    pub world: Box<dyn World>,
    pub shelf: Box<dyn Shelf>,
    pub dialer: Box<dyn Dialer>,
}

pub struct Engine {
    _parts: Parts,
}

impl Engine {
    #[must_use]
    pub fn new(parts: Parts) -> Engine {
        Engine { _parts: parts }
    }

    /// Runs one command. Adds what changed to `events`.
    pub fn run(
        &mut self,
        _command: Command,
        _cancel: &Cancel,
        _events: &mut Vec<Event>,
    ) -> Result<Reply, Failure> {
        Err(Failure::new(
            FailureKind::Invalid,
            "This command is not ready.",
        ))
    }
}

/// An answer that arrives later.
pub struct Pending {
    receiver: Receiver<Result<Reply, Failure>>,
    cancel: Cancel,
}

impl Pending {
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn wait(self) -> Result<Reply, Failure> {
        self.receiver
            .recv()
            .unwrap_or_else(|_| Err(Failure::new(FailureKind::Cancelled, "The app is closing.")))
    }
}

/// Sends commands to one engine. Clones share the engine.
#[derive(Clone)]
pub struct Client {
    _inner: Arc<PathBuf>,
}

impl Client {
    #[must_use]
    pub fn start(_parts: Parts) -> Client {
        Client {
            _inner: Arc::new(PathBuf::new()),
        }
    }

    #[must_use]
    pub fn send(&self, _command: Command) -> Pending {
        let (sender, receiver): (SyncSender<Result<Reply, Failure>>, _) = sync_channel(1);
        drop(sender);
        Pending {
            receiver,
            cancel: Cancel::default(),
        }
    }

    pub fn call(&self, command: Command) -> Result<Reply, Failure> {
        self.send(command).wait()
    }

    #[must_use]
    pub fn events(&self) -> Receiver<Event> {
        sync_channel(EVENTS_MAX).1
    }
}
