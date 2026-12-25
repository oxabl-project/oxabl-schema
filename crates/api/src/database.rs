use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    #[default]
    ReadOnly,
    /// The app may load a migration and run scripts.
    Develop,
}

/// How to start the ABL runtime with the database connected.
///
/// The words of `command` may hold `{program}`, `{directory}`,
/// `{env:NAME}`, which is the value of the variable `NAME` of the app, and
/// `{program_bytes}`: then the app writes that many bytes of the program on
/// standard input first, for a command that saves them to `{program}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    pub name: String,
    pub command: Vec<String>,
    /// The directory that the app and the runtime both see.
    pub directory: Option<String>,
    /// The same directory as the runtime names it.
    pub runtime_directory: Option<String>,
    #[serde(default)]
    pub access: Access,
    /// How to start the runtime with no database, for a scratch database.
    /// Empty: `command` without its database options.
    #[serde(default)]
    pub scratch_command: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConnectionState {
    #[default]
    Disconnected,
    Connecting {
        name: String,
    },
    Connected {
        name: String,
        access: Access,
        facts: DatabaseFacts,
    },
    Failed {
        name: String,
        message: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseFacts {
    pub logical_name: String,
    pub openedge_version: String,
    pub block_bytes: Option<u32>,
    pub codepage: Option<String>,
    pub collation: Option<String>,
    /// Tables that the server measures. `None` when it does not say.
    pub table_range: Option<u32>,
    pub index_range: Option<u32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageDirection {
    #[default]
    Next,
    Previous,
}

/// How a filter compares a field with its value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    #[default]
    Equals,
    Begins,
    /// Holds the words of the value; a word index answers it when there is one.
    Contains,
    Greater,
    Less,
    /// Holds the unknown value. The filter has no value.
    Unknown,
}

/// One condition on the rows. A field of an array names its element: `Score[2]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowFilter {
    pub field: String,
    pub op: FilterOp,
    /// The value as the grid shows it: `2024-03-01`, `1.50`, `yes`.
    #[serde(default)]
    pub value: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowQuery {
    pub table: String,
    /// Empty for every field.
    #[serde(default)]
    pub fields: Vec<String>,
    /// The index that orders the rows. `None` for the primary index.
    #[serde(default)]
    pub index: Option<String>,
    /// The cursor of the page before.
    #[serde(default)]
    pub cursor: Option<String>,
    #[serde(default)]
    pub direction: PageDirection,
    pub limit: u32,
    /// Every filter holds for each row.
    #[serde(default)]
    pub filters: Vec<RowFilter>,
    /// The row that the page starts at, when there is no cursor.
    #[serde(default)]
    pub start: Option<String>,
}

/// `None` is the unknown value.
pub type ColumnValue = Option<String>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub rowid: String,
    pub values: Vec<ColumnValue>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowPage {
    pub fields: Vec<String>,
    pub rows: Vec<Row>,
    pub next: Option<String>,
    pub previous: Option<String>,
    pub elapsed_ms: u64,
    /// Whether no index answered the filters, so the rows were read one by one.
    #[serde(default)]
    pub scan: bool,
    /// Whether a limit of a scan ended the page before it was full; `next` goes on.
    #[serde(default)]
    pub partial: bool,
    /// The index that the database read the page by, when it says.
    #[serde(default)]
    pub index: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    pub text: String,
    /// Empty for every table.
    #[serde(default)]
    pub tables: Vec<String>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub table: String,
    pub field: String,
    pub rowid: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    pub hits: Vec<SearchHit>,
    /// Tables that a word index answered.
    pub indexed: Vec<String>,
    /// Tables that were scanned up to the record limit.
    pub scanned: Vec<String>,
    /// Whether a limit ended the search.
    pub partial: bool,
    pub elapsed_ms: u64,
}

/// `None` in a count means that the server does not measure it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableActivity {
    pub table: String,
    pub reads: Option<u64>,
    pub creates: Option<u64>,
    pub updates: Option<u64>,
    pub deletes: Option<u64>,
    pub disk_reads: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexActivity {
    pub table: String,
    pub index: String,
    pub reads: Option<u64>,
    pub creates: Option<u64>,
    pub deletes: Option<u64>,
    pub splits: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaSize {
    pub name: String,
    pub number: u32,
    pub total_blocks: u64,
    pub used_blocks: u64,
    pub block_bytes: u32,
    pub records_per_block: u32,
    /// 1 for a Type I area.
    pub cluster_blocks: u32,
    /// Whether the last extent is variable, so the area grows while the disk
    /// has room. `None` when the server does not say.
    #[serde(default)]
    pub grows: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSize {
    pub table: String,
    pub area: Option<String>,
    pub records: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub commits: u64,
    pub undos: u64,
    pub record_reads: u64,
    pub record_locks: u64,
    pub record_waits: u64,
    pub logical_reads: u64,
    pub disk_reads: u64,
    pub disk_writes: u64,
    pub checkpoints: u64,
    pub buffers_flushed: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub number: u32,
    pub user: String,
    pub kind: String,
    pub waits_for: Option<String>,
    pub transaction_s: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockWait {
    pub table: String,
    pub user: String,
    pub flags: String,
}

/// One measurement of the database. Counters grow from the server start.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Telemetry {
    pub taken_ms: i64,
    pub uptime_s: u64,
    pub activity: Activity,
    pub tables: Vec<TableActivity>,
    pub indexes: Vec<IndexActivity>,
    pub areas: Vec<AreaSize>,
    pub sizes: Vec<TableSize>,
    pub sessions: Vec<Session>,
    pub lock_waits: Vec<LockWait>,
    /// The current value of each sequence.
    pub sequences: Vec<(String, i64)>,
}

impl Telemetry {
    /// Whether the server started again after `earlier`, so that the counters
    /// of the two do not belong together.
    #[must_use]
    pub fn restarted_since(&self, earlier: &Telemetry) -> bool {
        if self.uptime_s < earlier.uptime_s {
            return true;
        }
        // The uptime counts whole seconds. Zero is also a server that gives none.
        let up_s = i64::try_from(self.uptime_s).unwrap_or(i64::MAX);
        let up_ms = up_s.saturating_add(1).saturating_mul(1_000);
        self.uptime_s > 0 && self.taken_ms.saturating_sub(up_ms) > earlier.taken_ms
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptRun {
    pub passed: bool,
    pub output: String,
    pub elapsed_ms: u64,
}
