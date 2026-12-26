//! The project file: versions of a schema as layers.

mod codec;
mod disk;
mod file;
mod format;
mod frame;
mod history;
mod ops;
mod scan;
mod state;

use std::path::Path;
use std::sync::Arc;

use oxabl_schema_api::{
    AppliedMigration, MigrationScript, Origin, RenameHint, StoreStats, Telemetry, VersionId,
    VersionInfo,
};
use oxabl_schema_image::{Image, Object, ObjectKey};

pub use disk::{Disk, FileDisk, MemoryDisk};
pub use file::{FileShelf, FileStore, OnDamage, ReadShelf, read_bytes};
pub use scan::is_project;

/// How much a project file keeps of what grows without end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most measurements; the oldest go first.
    pub telemetry_samples: u32,
    /// The most bytes of measurements in the file.
    pub telemetry_bytes: u64,
    /// The file is compacted when it holds this much garbage, and more garbage than data.
    pub garbage_bytes: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            telemetry_samples: 20_000,
            telemetry_bytes: 64 * 1024 * 1024,
            garbage_bytes: 8 * 1024 * 1024,
        }
    }
}

/// Versions where an object changed, newest first, each with the object as
/// that version has it, or `None` where the version removes it.
pub type Touches = Vec<(VersionId, Option<Arc<Object>>)>;

/// What a new version records besides its schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewVersion {
    pub created_ms: i64,
    pub author: String,
    pub message: String,
    pub origin: Origin,
    /// A tag that the version gets in the same write, or no version is made.
    pub tag: Option<String>,
}

/// The parts of a migration that cannot be made again from the two schemas.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoredMigration {
    pub renames: Vec<RenameHint>,
    pub scripts: Vec<MigrationScript>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The file system refused; the text is for a person.
    Io(String),
    /// A new project would replace the file with this path.
    Exists(String),
    NotAProject,
    /// A newer app wrote the file.
    TooNew,
    Damaged(String),
    /// The file is damaged, and the open that refuses to repair it left it as it was; the text
    /// is for a person.
    Cut(String),
    NoVersion(VersionId),
    /// Another process has the project open.
    Locked,
    Limit(&'static str),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Io(message) | StoreError::Damaged(message) | StoreError::Cut(message) => {
                formatter.write_str(message)
            }
            StoreError::Exists(path) => write!(formatter, "{path} is already there."),
            StoreError::NotAProject => formatter.write_str("The file is not a schema project."),
            StoreError::TooNew => {
                formatter.write_str("A newer version of the app wrote the project. Update the app.")
            }
            StoreError::NoVersion(version) => {
                write!(formatter, "There is no version {}.", version.0)
            }
            StoreError::Locked => formatter.write_str("The project is open in another window."),
            StoreError::Limit(what) => write!(formatter, "The project passes a limit: {what}."),
        }
    }
}

impl std::error::Error for StoreError {}

/// One open project file.
pub trait Store: Send {
    fn versions(&self) -> Vec<VersionInfo>;
    fn head(&self) -> Option<VersionId>;
    fn image(&mut self, version: VersionId) -> Result<Image, StoreError>;
    fn commit(&mut self, image: &Image, version: &NewVersion) -> Result<VersionId, StoreError>;
    fn tag(&mut self, version: VersionId, tag: &str) -> Result<(), StoreError>;
    /// The working copy that was saved last, when it differs from the head.
    fn draft(&mut self) -> Result<Option<Image>, StoreError>;
    fn save_draft(&mut self, draft: Option<&Image>) -> Result<(), StoreError>;
    fn migration(&mut self, version: VersionId) -> Result<Option<StoredMigration>, StoreError>;
    fn save_migration(
        &mut self,
        version: VersionId,
        migration: &StoredMigration,
    ) -> Result<(), StoreError>;
    fn record(&mut self, telemetry: &Telemetry) -> Result<(), StoreError>;
    /// The newest `limit` measurements, oldest first.
    fn history(&mut self, limit: u32) -> Result<Vec<Telemetry>, StoreError>;
    fn stats(&self) -> StoreStats;
    /// Keeps what a migration did to the database of a connection, in place
    /// of the record of that connection before.
    fn record_applied(&mut self, applied: &AppliedMigration) -> Result<(), StoreError>;
    /// The newest record of each connection, in the order of names.
    fn applied(&mut self) -> Result<Vec<AppliedMigration>, StoreError>;
    /// What the open repaired in the file, for the person to read.
    fn repaired(&self) -> Option<String> {
        None
    }

    /// The versions from `at` down whose layer adds, changes or removes the
    /// object of `key`, newest first, at most `limit`, each with the object as
    /// that version has it (`None` when the version removes it).
    ///
    /// This default reads whole images; a store that keeps layers reads only
    /// the layers and the objects that it returns.
    fn object_history(
        &mut self,
        key: &ObjectKey,
        at: VersionId,
        limit: usize,
    ) -> Result<Touches, StoreError> {
        history::by_images(self, key, at, limit)
    }
}

/// Where project files are.
pub trait Shelf: Send {
    fn create(&self, path: &Path) -> Result<Box<dyn Store>, StoreError>;
    fn open(&self, path: &Path) -> Result<Box<dyn Store>, StoreError>;
    /// Removes the file of a store that [`Shelf::create`] made just now.
    fn discard(&self, path: &Path, store: Box<dyn Store>) -> Result<(), StoreError>;
}
