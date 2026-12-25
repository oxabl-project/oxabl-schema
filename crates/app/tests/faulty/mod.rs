//! A shelf whose projects cannot save their working copy while a switch is on.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use oxabl_schema_api::{AppliedMigration, StoreStats, Telemetry, VersionId, VersionInfo};
use oxabl_schema_image::Image;
use oxabl_schema_store::{NewVersion, Shelf, Store, StoreError, StoredMigration};

/// The switch: `true` makes every save of a working copy fail.
pub type Full = Arc<AtomicBool>;

pub struct FullShelf {
    pub inner: Box<dyn Shelf>,
    pub full: Full,
}

struct FullStore {
    inner: Box<dyn Store>,
    full: Full,
}

impl Shelf for FullShelf {
    fn create(&self, path: &Path) -> Result<Box<dyn Store>, StoreError> {
        let inner = self.inner.create(path)?;
        Ok(Box::new(FullStore {
            inner,
            full: Arc::clone(&self.full),
        }))
    }

    fn open(&self, path: &Path) -> Result<Box<dyn Store>, StoreError> {
        let inner = self.inner.open(path)?;
        Ok(Box::new(FullStore {
            inner,
            full: Arc::clone(&self.full),
        }))
    }

    fn discard(&self, path: &Path, store: Box<dyn Store>) -> Result<(), StoreError> {
        self.inner.discard(path, store)
    }
}

impl Store for FullStore {
    fn versions(&self) -> Vec<VersionInfo> {
        self.inner.versions()
    }
    fn head(&self) -> Option<VersionId> {
        self.inner.head()
    }
    fn image(&mut self, version: VersionId) -> Result<Image, StoreError> {
        self.inner.image(version)
    }
    fn commit(&mut self, image: &Image, version: &NewVersion) -> Result<VersionId, StoreError> {
        self.inner.commit(image, version)
    }
    fn tag(&mut self, version: VersionId, tag: &str) -> Result<(), StoreError> {
        self.inner.tag(version, tag)
    }
    fn draft(&mut self) -> Result<Option<Image>, StoreError> {
        self.inner.draft()
    }
    fn save_draft(&mut self, draft: Option<&Image>) -> Result<(), StoreError> {
        if self.full.load(Ordering::SeqCst) {
            return Err(StoreError::Io("The disk is full.".into()));
        }
        self.inner.save_draft(draft)
    }
    fn migration(&mut self, version: VersionId) -> Result<Option<StoredMigration>, StoreError> {
        self.inner.migration(version)
    }
    fn save_migration(
        &mut self,
        version: VersionId,
        migration: &StoredMigration,
    ) -> Result<(), StoreError> {
        self.inner.save_migration(version, migration)
    }
    fn record(&mut self, telemetry: &Telemetry) -> Result<(), StoreError> {
        self.inner.record(telemetry)
    }
    fn history(&mut self, limit: u32) -> Result<Vec<Telemetry>, StoreError> {
        self.inner.history(limit)
    }
    fn stats(&self) -> StoreStats {
        self.inner.stats()
    }
    fn record_applied(&mut self, applied: &AppliedMigration) -> Result<(), StoreError> {
        self.inner.record_applied(applied)
    }
    fn applied(&mut self) -> Result<Vec<AppliedMigration>, StoreError> {
        self.inner.applied()
    }
    fn repaired(&self) -> Option<String> {
        self.inner.repaired()
    }
}
