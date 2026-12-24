//! The connection to an OpenEdge database through the ABL runtime.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use oxabl_schema_api::{
    Connection, DatabaseFacts, RowPage, RowQuery, ScriptRun, SearchQuery, SearchResult, Telemetry,
};

/// Stops a request from another thread.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// The runtime did not start or did not answer.
    Start(String),
    /// The runtime ended or broke the protocol. The link is of no more use.
    Lost(String),
    /// The database refused the request. The link still works.
    Refused(String),
    ReadOnly,
    Cancelled,
}

/// One connected database.
pub trait Link: Send {
    fn facts(&self) -> &DatabaseFacts;
    /// The whole schema as `.df` text.
    fn dump(&mut self, cancel: &Cancel) -> Result<String, LinkError>;
    fn rows(&mut self, query: &RowQuery, cancel: &Cancel) -> Result<RowPage, LinkError>;
    fn search(&mut self, query: &SearchQuery, cancel: &Cancel) -> Result<SearchResult, LinkError>;
    fn measure(&mut self, cancel: &Cancel) -> Result<Telemetry, LinkError>;
    /// Loads a delta. Refused on a read-only connection.
    fn load(&mut self, df: &str, cancel: &Cancel) -> Result<(), LinkError>;
    /// Runs an ABL program. Refused on a read-only connection.
    fn run(&mut self, abl: &str, cancel: &Cancel) -> Result<ScriptRun, LinkError>;
}

/// Makes links.
pub trait Dialer: Send {
    fn dial(&self, connection: &Connection, cancel: &Cancel) -> Result<Box<dyn Link>, LinkError>;
    /// Makes an empty database beside `connection` and connects to it. The
    /// database is removed when the link is dropped.
    fn dial_scratch(
        &self,
        connection: &Connection,
        cancel: &Cancel,
    ) -> Result<Box<dyn Link>, LinkError>;
}
