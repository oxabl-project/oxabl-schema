use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use oxabl_schema_api::{AppliedMigration, StoreStats, Telemetry, VersionId, VersionInfo};
use oxabl_schema_image::Image;
use oxabl_schema_store::{NewVersion, Shelf, Store, StoreError, StoredMigration};

/// The most versions of one project in memory.
pub const MEMORY_VERSIONS_MAX: usize = 10_000;

/// The most measurements that one project in memory keeps.
pub const MEMORY_HISTORY_MAX: usize = 10_000;

/// The most connections with a record of an applied migration.
pub const MEMORY_APPLIED_MAX: usize = 1_024;

const TAG_BYTES_MAX: usize = 256;

/// Project files that live in memory, for tests and simulations.
#[derive(Clone, Default)]
pub struct MemoryShelf {
    files: Arc<Mutex<HashMap<PathBuf, Arc<Mutex<File>>>>>,
}

#[derive(Default)]
struct File {
    open: bool,
    versions: Vec<(VersionInfo, Image)>,
    draft: Option<Image>,
    migrations: BTreeMap<VersionId, StoredMigration>,
    history: VecDeque<Telemetry>,
    applied: BTreeMap<String, AppliedMigration>,
}

struct MemoryStore {
    file: Arc<Mutex<File>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MemoryShelf {
    #[must_use]
    pub fn new() -> MemoryShelf {
        MemoryShelf::default()
    }

    fn take(file: &Arc<Mutex<File>>) -> Result<Box<dyn Store>, StoreError> {
        let mut guard = lock(file);
        if guard.open {
            return Err(StoreError::Locked);
        }
        guard.open = true;
        Ok(Box::new(MemoryStore {
            file: Arc::clone(file),
        }))
    }
}

impl Shelf for MemoryShelf {
    fn create(&self, path: &Path) -> Result<Box<dyn Store>, StoreError> {
        let mut files = lock(&self.files);
        if files.contains_key(path) {
            return Err(StoreError::Io(format!(
                "{} is already there.",
                path.display()
            )));
        }
        let file = Arc::new(Mutex::new(File::default()));
        files.insert(path.to_path_buf(), Arc::clone(&file));
        MemoryShelf::take(&file)
    }

    fn open(&self, path: &Path) -> Result<Box<dyn Store>, StoreError> {
        let file = lock(&self.files).get(path).cloned();
        match file {
            Some(file) => MemoryShelf::take(&file),
            None => Err(StoreError::Io(format!("{} is not there.", path.display()))),
        }
    }

    fn discard(&self, path: &Path, store: Box<dyn Store>) -> Result<(), StoreError> {
        drop(store);
        lock(&self.files).remove(path);
        Ok(())
    }
}

impl Drop for MemoryStore {
    fn drop(&mut self) {
        lock(&self.file).open = false;
    }
}

impl File {
    fn find(&self, version: VersionId) -> Result<&(VersionInfo, Image), StoreError> {
        self.versions
            .iter()
            .find(|(info, _)| info.id == version)
            .ok_or(StoreError::NoVersion(version))
    }
}

impl Store for MemoryStore {
    fn versions(&self) -> Vec<VersionInfo> {
        let file = lock(&self.file);
        file.versions.iter().map(|(info, _)| info.clone()).collect()
    }

    fn head(&self) -> Option<VersionId> {
        lock(&self.file).versions.last().map(|(info, _)| info.id)
    }

    fn image(&mut self, version: VersionId) -> Result<Image, StoreError> {
        lock(&self.file)
            .find(version)
            .map(|(_, image)| image.clone())
    }

    fn commit(&mut self, image: &Image, version: &NewVersion) -> Result<VersionId, StoreError> {
        let mut file = lock(&self.file);
        if file.versions.len() == MEMORY_VERSIONS_MAX {
            return Err(StoreError::Limit("versions"));
        }
        if let Some(tag) = &version.tag {
            check_tag(tag)?;
        }
        let parent = file.versions.last();
        let empty = Image::default();
        let before = parent.map_or(&empty, |(_, image)| image);
        let (added, changed, removed, layer_bytes) = count_changes(before, image);
        let id = VersionId(parent.map_or(1, |(info, _)| info.id.0 + 1));
        let info = VersionInfo {
            id,
            parent: parent.map(|(info, _)| info.id),
            created_ms: version.created_ms,
            author: version.author.clone(),
            message: version.message.clone(),
            tags: version.tag.iter().cloned().collect(),
            origin: version.origin.clone(),
            added,
            changed,
            removed,
            layer_bytes,
            has_migration: false,
        };
        if let Some(tag) = &version.tag {
            for (old, _) in &mut file.versions {
                old.tags.retain(|old| old != tag);
            }
        }
        file.versions.push((info, image.clone()));
        file.draft = None;
        Ok(id)
    }

    fn tag(&mut self, version: VersionId, tag: &str) -> Result<(), StoreError> {
        check_tag(tag)?;
        let mut file = lock(&self.file);
        for (info, _) in &mut file.versions {
            info.tags.retain(|old| old != tag);
        }
        let entry = file
            .versions
            .iter_mut()
            .find(|(info, _)| info.id == version)
            .ok_or(StoreError::NoVersion(version))?;
        entry.0.tags.push(tag.to_string());
        Ok(())
    }

    fn draft(&mut self) -> Result<Option<Image>, StoreError> {
        Ok(lock(&self.file).draft.clone())
    }

    fn save_draft(&mut self, draft: Option<&Image>) -> Result<(), StoreError> {
        lock(&self.file).draft = draft.cloned();
        Ok(())
    }

    fn migration(&mut self, version: VersionId) -> Result<Option<StoredMigration>, StoreError> {
        let file = lock(&self.file);
        file.find(version)?;
        Ok(file.migrations.get(&version).cloned())
    }

    fn save_migration(
        &mut self,
        version: VersionId,
        migration: &StoredMigration,
    ) -> Result<(), StoreError> {
        let mut file = lock(&self.file);
        let entry = file
            .versions
            .iter_mut()
            .find(|(info, _)| info.id == version)
            .ok_or(StoreError::NoVersion(version))?;
        entry.0.has_migration = true;
        file.migrations.insert(version, migration.clone());
        Ok(())
    }

    fn record(&mut self, telemetry: &Telemetry) -> Result<(), StoreError> {
        let mut file = lock(&self.file);
        if file.history.len() == MEMORY_HISTORY_MAX {
            file.history.pop_front();
        }
        file.history.push_back(telemetry.clone());
        Ok(())
    }

    fn history(&mut self, limit: u32) -> Result<Vec<Telemetry>, StoreError> {
        let file = lock(&self.file);
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        let skip = file.history.len().saturating_sub(limit);
        Ok(file.history.iter().skip(skip).cloned().collect())
    }

    fn record_applied(&mut self, applied: &AppliedMigration) -> Result<(), StoreError> {
        let mut file = lock(&self.file);
        let known = file.applied.contains_key(&applied.connection);
        if applied.connection.is_empty() {
            return Err(StoreError::Limit("connection name"));
        }
        if !known && file.applied.len() >= MEMORY_APPLIED_MAX {
            return Err(StoreError::Limit("connections"));
        }
        file.applied
            .insert(applied.connection.clone(), applied.clone());
        Ok(())
    }

    fn applied(&mut self) -> Result<Vec<AppliedMigration>, StoreError> {
        Ok(lock(&self.file).applied.values().cloned().collect())
    }

    fn stats(&self) -> StoreStats {
        let file = lock(&self.file);
        let full_bytes = file
            .versions
            .iter()
            .map(|(_, image)| image.objects().map(|o| o.text().len() as u64).sum::<u64>())
            .sum();
        let file_bytes = file.versions.iter().map(|(info, _)| info.layer_bytes).sum();
        let objects = file.versions.last().map_or(0, |(_, image)| image.len());
        StoreStats {
            file_bytes,
            full_bytes,
            versions: u32::try_from(file.versions.len()).unwrap_or(u32::MAX),
            objects: u32::try_from(objects).unwrap_or(u32::MAX),
        }
    }
}

fn check_tag(tag: &str) -> Result<(), StoreError> {
    if tag.is_empty() || tag.len() > TAG_BYTES_MAX {
        return Err(StoreError::Limit("tag"));
    }
    Ok(())
}

fn count_changes(before: &Image, after: &Image) -> (u32, u32, u32, u64) {
    let (mut added, mut changed, mut removed, mut bytes) = (0_u32, 0_u32, 0_u32, 0_u64);
    for key in before.changed_keys(after) {
        match (before.object(&key), after.object(&key)) {
            (None, Some(object)) => {
                added += 1;
                bytes += object.text().len() as u64;
            }
            (Some(_), Some(object)) => {
                changed += 1;
                bytes += object.text().len() as u64;
            }
            _ => removed += 1,
        }
    }
    (added, changed, removed, bytes)
}
