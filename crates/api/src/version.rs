use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VersionId(pub u32);

/// What a comparison or an export reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionRef {
    /// The working copy.
    Draft,
    /// The newest version.
    Head,
    /// A database with no objects.
    Empty,
    Version(VersionId),
    Tag(String),
    /// The schema of the connected database.
    Database,
    /// A `.df` file.
    File(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    File(String),
    Database(String),
    Edit,
    Restore(VersionId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionInfo {
    pub id: VersionId,
    pub parent: Option<VersionId>,
    /// Milliseconds since 1970 in UTC.
    pub created_ms: i64,
    pub author: String,
    pub message: String,
    pub tags: Vec<String>,
    pub origin: Origin,
    pub added: u32,
    pub changed: u32,
    pub removed: u32,
    /// The bytes that this version takes in the project file.
    pub layer_bytes: u64,
    pub has_migration: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreStats {
    pub file_bytes: u64,
    /// The bytes of every version written as a whole `.df` file.
    pub full_bytes: u64,
    pub versions: u32,
    pub objects: u32,
}

/// The open project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub path: String,
    pub name: String,
    pub head: Option<VersionId>,
    pub changed_objects: u32,
    pub can_undo: bool,
    pub can_redo: bool,
    pub table_count: u32,
    pub finding_count: u32,
    /// Grows with every change of the project.
    pub revision: u64,
    /// Why the working copy could not be saved, until a save works. The app
    /// keeps trying.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_failed: Option<String>,
    /// What the app repaired in the project file when it opened it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repaired: Option<String>,
    /// What the last load into the working copy, of a file, a delta or the
    /// database, did not keep, as one sentence. An export leaves it out. It
    /// stays until the project closes or the next load that keeps all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_kept: Option<String>,
}

/// One version where an object changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectVersion {
    pub version: VersionId,
    /// Milliseconds since 1970 in UTC.
    pub created_ms: i64,
    pub author: String,
    pub message: String,
    /// The change of the object from the version before, with the attributes
    /// that changed. For a table, `members` holds its fields and indexes.
    pub change: crate::ObjectChange,
}

/// A page of the history of one object, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectHistory {
    pub entries: Vec<ObjectVersion>,
    /// Where the next page starts, when there is one.
    pub next: Option<VersionId>,
    /// The object as it is named before `next`, after a rename.
    pub next_object: Option<crate::ObjectName>,
}
