use serde::{Deserialize, Serialize};

use crate::{
    AppliedMigration, Connection, ConnectionState, Edit, Finding, Forecast, Migration,
    MigrationScript, Project, Relation, RenameHint, RowPage, RowQuery, SchemaChanges,
    SchemaSummary, ScriptRun, SearchMatch, SearchQuery, SearchResult, Simulation, StoreStats,
    TableView, Telemetry, VersionId, VersionInfo, VersionRef,
};

/// One operation of the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    /// Makes a project file. `df` is a file to import as the first version.
    CreateProject {
        path: String,
        df: Option<String>,
    },
    OpenProject {
        path: String,
    },
    CloseProject,
    /// The person agrees to lose the working copy that cannot be saved: the
    /// next close or open of this project goes on without saving it, until the
    /// working copy changes. No other command gives that consent.
    GiveUpChanges,
    Project,
    Summary {
        version: VersionRef,
    },
    Table {
        version: VersionRef,
        name: String,
    },
    Find {
        text: String,
        limit: u32,
    },
    Relations {
        table: Option<String>,
    },
    /// Applies every edit or none, as one step of undo.
    Edit {
        edits: Vec<Edit>,
    },
    Undo,
    Redo,
    Discard,
    /// Gives one object of the working copy back its state in the newest
    /// version, and keeps every other change. A field or an index changes
    /// alone; a table or a sequence goes back whole. `object` is the name in
    /// the working copy, or the old name of a removed object. One undo step.
    DiscardChange {
        object: crate::ObjectName,
        renames: Vec<RenameHint>,
    },
    /// Replaces the working copy by a `.df` file, or applies a delta file. A file that would
    /// remove objects of the working copy fails with [`FailureKind::Removes`] unless `mode`
    /// says what to do.
    ImportDf {
        path: String,
        #[serde(default)]
        mode: ImportMode,
    },
    /// Replaces the working copy by the schema of the database.
    ImportDatabase,
    ExportDf {
        version: VersionRef,
        path: String,
    },
    /// Writes a schema as one HTML page that needs no other file and no
    /// network. It holds the tables with their fields, indexes and joins, and
    /// the findings when `findings` is set. Replaces the file, never a project.
    ExportReport {
        version: VersionRef,
        path: String,
        #[serde(default)]
        findings: bool,
    },
    Commit {
        message: String,
        tag: Option<String>,
    },
    Versions,
    /// The versions where one table, sequence, field or index changed,
    /// newest first, following the renames that saved migrations record.
    /// `object` is named as in `before`, or the newest version. A page ends at
    /// `limit` entries; ask again with `before` set to the page's `next`.
    ObjectHistory {
        object: crate::ObjectName,
        before: Option<VersionId>,
        limit: u32,
    },
    Tag {
        version: VersionId,
        tag: String,
    },
    /// Makes the working copy equal to an earlier version.
    Restore {
        version: VersionId,
    },
    Compare {
        from: VersionRef,
        to: VersionRef,
        renames: Vec<RenameHint>,
    },
    PlanMigration {
        from: VersionRef,
        to: VersionRef,
        renames: Vec<RenameHint>,
    },
    /// Keeps a migration in the version that it leads to. Scripts or renames that are `None` stay
    /// as the version holds them.
    SaveMigration {
        version: VersionId,
        scripts: Option<Vec<MigrationScript>>,
        renames: Option<Vec<RenameHint>>,
    },
    Migration {
        version: VersionId,
    },
    /// Writes the files of a planned migration to a directory.
    ExportPlan {
        from: VersionRef,
        to: VersionRef,
        renames: Vec<RenameHint>,
        directory: String,
    },
    ExportMigration {
        version: VersionId,
        directory: String,
    },
    /// Runs a migration in a database that the app makes and removes.
    /// Scripts are programs that run on this computer: unless
    /// `run_scripts` is set, a migration with scripts that the app did not
    /// write is refused, and the refusal names them. Only a person sets it,
    /// with `scripts` set to the [`Failure::consent`] of that refusal: the
    /// scripts run only while they are the ones that it named.
    SimulateMigration {
        version: VersionId,
        #[serde(default)]
        run_scripts: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scripts: Option<String>,
        /// The [`crate::Migration::digest`] that the person saw: another plan is refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plan: Option<String>,
    },
    /// Loads a migration into the connected database. `confirm` is its name.
    /// When a script started and the app stopped before it ended, the apply
    /// is refused until `script_ran` says whether it ran: `true` goes on
    /// after it, `false` runs it again. `plan` is the
    /// [`crate::Migration::digest`] that the person saw: another plan is
    /// refused, and so is a plan that loses data when there is none.
    ApplyMigration {
        version: VersionId,
        confirm: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        script_ran: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plan: Option<String>,
    },
    /// As `ApplyMigration`, but refused before anything runs when a
    /// migration on the way has a script that the app did not write.
    ApplyGeneratedMigration {
        version: VersionId,
        confirm: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        script_ran: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plan: Option<String>,
    },
    /// Ends a migration that stopped in the connected database, and records
    /// the database at `version` as it is now. Refused, with what differs
    /// from `version`, until `confirm` is the name of the connection.
    EndApply {
        version: VersionId,
        confirm: String,
    },
    /// What migrations did to the databases of the saved connections.
    Applied,
    Findings,
    Fix {
        code: String,
        object: crate::ObjectName,
    },
    Forecasts,
    Connections,
    /// Saves a connection, in place of the one of that name.
    SaveConnection {
        connection: Connection,
    },
    /// Saves a new connection. Refused when a connection has the name already.
    AddConnection {
        connection: Connection,
    },
    /// Changes the saved connection `name` into `connection`. A new name keeps
    /// the records of applied migrations in every project, and is refused when
    /// another connection has it or had it, or when the database is connected.
    ReplaceConnection {
        name: String,
        connection: Connection,
    },
    RemoveConnection {
        name: String,
    },
    Connect {
        name: String,
    },
    /// Dials a connection to check it, without saving it and without changing the
    /// connection state. The reply is `ConnectionState(Connected { .. })`.
    TestConnection {
        connection: Connection,
    },
    Disconnect,
    ConnectionState,
    Rows {
        query: RowQuery,
    },
    SearchRows {
        query: SearchQuery,
    },
    Measure,
    /// The stored measurements, oldest first.
    History {
        limit: u32,
    },
    /// Runs an ABL program in the connected database. `confirm` is its name.
    RunScript {
        abl: String,
        confirm: String,
    },
    StoreStats,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reply", content = "data", rename_all = "snake_case")]
pub enum Reply {
    Done,
    Project(Option<Project>),
    Summary(SchemaSummary),
    Table(Box<TableView>),
    Matches(Vec<SearchMatch>),
    Relations(Vec<Relation>),
    Committed(VersionId),
    Versions(Vec<VersionInfo>),
    ObjectHistory(crate::ObjectHistory),
    Changes(SchemaChanges),
    Migration(Box<Migration>),
    Files(Vec<String>),
    Simulation(Simulation),
    Applied(Vec<AppliedMigration>),
    Findings(Vec<Finding>),
    Forecasts(Vec<Forecast>),
    Connections(Vec<Connection>),
    ConnectionState(ConnectionState),
    Rows(RowPage),
    SearchRows(SearchResult),
    Telemetry(Box<Telemetry>),
    History(Vec<Telemetry>),
    ScriptRun(ScriptRun),
    StoreStats(StoreStats),
}

/// What an import does with the objects that the working copy has and the file has not.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    /// Replaces the working copy, and fails when that would remove an object.
    #[default]
    Ask,
    /// Replaces the working copy by the file.
    Replace,
    /// Adds the objects of the file to the working copy and removes nothing: a table that both
    /// have keeps the fields, indexes and triggers that the file does not name.
    Add,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    /// The request is not valid as it is.
    Invalid,
    NotFound,
    NoProject,
    NotConnected,
    /// The connection is read-only, or `confirm` is not the name.
    Refused,
    /// A file is where a new project would go.
    Exists,
    /// An import would remove objects of the working copy. The message names them.
    Removes,
    Storage,
    Database,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub kind: FailureKind,
    pub message: String,
    /// What a client sends back when a person agrees to what the refusal
    /// asks, such as the digest of the scripts that it named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent: Option<String>,
}

/// What every client hears when something changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    ProjectChanged {
        revision: u64,
    },
    ConnectionChanged,
    Measured,
    /// A step of a simulation or of an apply starts.
    StepStarted {
        name: String,
        version: Option<crate::VersionId>,
    },
    /// A step of a simulation or of an apply ends. The reply holds every step too.
    StepEnded {
        step: crate::SimulationStep,
    },
}

impl Failure {
    #[must_use]
    pub fn new(kind: FailureKind, message: impl Into<String>) -> Self {
        Failure {
            kind,
            message: message.into(),
            consent: None,
        }
    }

    #[must_use]
    pub fn with_consent(mut self, consent: impl Into<String>) -> Self {
        self.consent = Some(consent.into());
        self
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for Failure {}
