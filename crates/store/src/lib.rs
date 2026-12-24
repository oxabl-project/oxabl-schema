//! The project file: versions of a schema as layers.

use std::path::Path;

use oxabl_schema_api::{
    MigrationScript, Origin, RenameHint, StoreStats, Telemetry, VersionId, VersionInfo,
};
use oxabl_schema_image::Image;

/// What a new version records besides its schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewVersion {
    pub created_ms: i64,
    pub author: String,
    pub message: String,
    pub origin: Origin,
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
    NotAProject,
    /// A newer app wrote the file.
    TooNew,
    Damaged(String),
    NoVersion(VersionId),
    /// Another process has the project open.
    Locked,
    Limit(&'static str),
}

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
}

/// Where project files are.
pub trait Shelf: Send {
    fn create(&self, path: &Path) -> Result<Box<dyn Store>, StoreError>;
    fn open(&self, path: &Path) -> Result<Box<dyn Store>, StoreError>;
}
