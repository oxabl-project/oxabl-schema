//! The commands, replies and data that every client of the engine uses.
//!
//! The window, the MCP server and the command line send a [`Command`] and get
//! a [`Reply`]. No client has an operation that the others lack.

mod command;
mod database;
mod review;
mod schema;
mod version;

pub use command::{Command, Event, Failure, FailureKind, ImportMode, Reply};
pub use database::{
    Access, Activity, AreaSize, ColumnValue, Connection, ConnectionState, DatabaseFacts, FilterOp,
    IndexActivity, LockWait, PageDirection, Row, RowFilter, RowPage, RowQuery, ScriptRun,
    SearchHit, SearchQuery, SearchResult, Session, TableActivity, TableSize, Telemetry,
};
pub use review::{
    ASK_RUN_SCRIPTS, ASK_SCRIPT_RAN, AppliedMigration, Finding, FindingLevel, Forecast,
    ForecastPoint, Migration, MigrationScript, MigrationSection, MigrationStep, Risk, RiskLevel,
    ScriptPhase, SectionKind, Simulation, SimulationStep, StepAction,
};
pub use schema::{
    AttributeChange, AttributeEdit, ChangeKind, Edit, FieldView, IndexFieldView, IndexView,
    ObjectChange, ObjectKind, ObjectName, Relation, RenameHint, SchemaChanges, SchemaSummary,
    SearchMatch, SequenceView, TableSummary, TableView, TriggerView,
};
pub use version::{
    ObjectHistory, ObjectVersion, Origin, Project, StoreStats, VersionId, VersionInfo, VersionRef,
};
