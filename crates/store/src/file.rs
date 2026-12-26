use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use oxabl_schema_api::{StoreStats, Telemetry, VersionId, VersionInfo};
use oxabl_schema_image::{
    DF_BYTES_MAX, Digest, Image, NAME_BYTES_MAX, OBJECTS_MAX, Object, ObjectKey,
};

use crate::disk::{Disk, FileDisk, MemoryDisk};
use crate::format::{self, Delta, Loc, Map, Ref};
use crate::frame::{self, BODY_BYTES_MAX, Kind};
use crate::scan::{self, damaged, read_record};
use crate::state::{Span, State};
use crate::{Limits, Shelf, StoreError};

const CACHE_OBJECTS_MAX: usize = 4 * OBJECTS_MAX;
const CACHE_BYTES_MAX: usize = 2 * DF_BYTES_MAX;

/// Opens and makes project files on the file system.
#[derive(Debug, Clone, Default)]
pub struct FileShelf {
    pub limits: Limits,
}

/// What an open does with a file that holds bytes after its last whole record.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OnDamage {
    /// Puts a copy of the file beside it, cuts the bytes, and says so.
    #[default]
    Repair,
    /// Leaves the file as it is and fails.
    Refuse,
}

/// Opens project files for a command that saves nothing: a damaged file stays as it is, and the
/// open fails. It makes no project.
#[derive(Debug, Clone, Default)]
pub struct ReadShelf {
    pub limits: Limits,
}

impl Shelf for ReadShelf {
    fn create(&self, _path: &Path) -> Result<Box<dyn crate::Store>, StoreError> {
        Err(StoreError::Io(
            "A command that saves nothing cannot make a project.".to_string(),
        ))
    }

    fn open(&self, path: &Path) -> Result<Box<dyn crate::Store>, StoreError> {
        let disk = FileDisk::open(path)?;
        let store = FileStore::open_with(Box::new(disk), self.limits, OnDamage::Refuse)?;
        Ok(Box::new(store))
    }

    fn discard(&self, _path: &Path, _store: Box<dyn crate::Store>) -> Result<(), StoreError> {
        Err(StoreError::Io(
            "A command that saves nothing removes no project.".to_string(),
        ))
    }
}

impl Shelf for FileShelf {
    fn create(&self, path: &Path) -> Result<Box<dyn crate::Store>, StoreError> {
        let disk = FileDisk::create(path)?;
        let made = FileStore::create(Box::new(disk), self.limits);
        if made
            .as_ref()
            .is_err_and(|error| *error != StoreError::Locked)
        {
            std::fs::remove_file(path).ok();
        }
        Ok(Box::new(made?))
    }

    fn open(&self, path: &Path) -> Result<Box<dyn crate::Store>, StoreError> {
        let disk = FileDisk::open(path)?;
        Ok(Box::new(FileStore::open(Box::new(disk), self.limits)?))
    }

    fn discard(&self, path: &Path, store: Box<dyn crate::Store>) -> Result<(), StoreError> {
        drop(store);
        std::fs::remove_file(path).map_err(|error| {
            StoreError::Io(format!("Could not remove {}: {error}", path.display()))
        })
    }
}

/// Opens the bytes of a project file in memory, such as the input of a fuzzer.
///
/// # Errors
///
/// [`StoreError`] when the bytes are not a whole project file.
pub fn read_bytes(bytes: &[u8]) -> Result<FileStore, StoreError> {
    FileStore::open(Box::new(MemoryDisk::new(bytes.to_vec())), Limits::default())
}

/// A project file: an append-only log of records.
pub struct FileStore {
    pub(crate) disk: Box<dyn Disk>,
    pub(crate) limits: Limits,
    pub(crate) state: State,
    cache: HashMap<Digest, Arc<Object>>,
    cache_bytes: usize,
    broken: Option<Repair>,
}

/// What puts a store whose write failed back in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Repair {
    /// Cut the bytes of a write that failed after the last whole record.
    Cut,
    /// Read the file again, after a compaction that may or may not have happened.
    Scan,
}

impl Drop for FileStore {
    fn drop(&mut self) {
        self.repair().ok();
    }
}

impl FileStore {
    /// Writes the header of a new project on an empty disk.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the disk is not empty or refuses.
    pub fn create(mut disk: Box<dyn Disk>, limits: Limits) -> Result<FileStore, StoreError> {
        disk.lock()?;
        if disk.size() != 0 {
            return Err(StoreError::Io("The file is not empty.".to_string()));
        }
        disk.append(&scan::header())?;
        disk.sync()?;
        FileStore::open(disk, limits)
    }

    /// # Errors
    ///
    /// [`StoreError`] when the disk is locked, refuses, or holds no whole project.
    pub fn open(disk: Box<dyn Disk>, limits: Limits) -> Result<FileStore, StoreError> {
        FileStore::open_with(disk, limits, OnDamage::Repair)
    }

    /// # Errors
    ///
    /// [`StoreError`] when the disk is locked, refuses, or holds no whole project, and
    /// [`StoreError::Cut`] when `on_damage` refuses a repair that the file needs.
    pub fn open_with(
        mut disk: Box<dyn Disk>,
        limits: Limits,
        on_damage: OnDamage,
    ) -> Result<FileStore, StoreError> {
        disk.lock()?;
        let state = scan::scan(&mut *disk, &limits, on_damage)?;
        Ok(FileStore {
            disk,
            limits,
            state,
            cache: HashMap::new(),
            cache_bytes: 0,
            broken: None,
        })
    }

    /// Puts the file back in order after a write that failed, or fails again.
    pub(crate) fn usable(&mut self) -> Result<(), StoreError> {
        self.repair().map_err(|error| {
            StoreError::Io(format!("The project file cannot be written now. {error}"))
        })
    }

    fn repair(&mut self) -> Result<(), StoreError> {
        match self.broken {
            None => return Ok(()),
            Some(Repair::Cut) => {
                self.disk.truncate(self.state.end)?;
                self.disk.sync()?;
            }
            Some(Repair::Scan) => self.state = self.scan_again()?,
        }
        self.broken = None;
        Ok(())
    }

    /// The state of a file that this store wrote, with what its open said.
    fn scan_again(&mut self) -> Result<State, StoreError> {
        let state = scan::scan_whole(&mut *self.disk, &self.limits)?;
        let repaired = self.state.repaired.take();
        Ok(State { repaired, ..state })
    }

    pub(crate) fn known(&self, version: VersionId) -> Result<(), StoreError> {
        match self.state.version(version.0) {
            Some(_) => Ok(()),
            None => Err(StoreError::NoVersion(version)),
        }
    }

    /// Appends records and makes them durable. Returns where each one went.
    pub(crate) fn write(&mut self, records: &[Vec<u8>]) -> Result<Vec<Span>, StoreError> {
        self.usable()?;
        let start = self.state.end;
        let mut bytes = Vec::with_capacity(records.iter().map(Vec::len).sum());
        let mut spans = Vec::with_capacity(records.len());
        for record in records {
            let at = start + bytes.len() as u64;
            spans.push(Span {
                at,
                len: record.len() as u64,
            });
            bytes.extend_from_slice(record);
        }
        let written = self.disk.append(&bytes).and_then(|()| self.disk.sync());
        if let Err(error) = written {
            self.broken = Some(Repair::Cut);
            self.repair().ok();
            return Err(error);
        }
        self.state.end = start + bytes.len() as u64;
        Ok(spans)
    }

    /// The body of a record that the state points at.
    pub(crate) fn read_body(&mut self, span: Span, kind: Kind) -> Result<Vec<u8>, StoreError> {
        let Some((head, payload)) = read_record(&mut *self.disk, span.at)? else {
            return Err(damaged(span.at));
        };
        if head.kind != kind {
            return Err(damaged(span.at));
        }
        frame::body(&payload, kind).ok_or_else(|| damaged(span.at))
    }

    pub(crate) fn map_of(&mut self, version: u32) -> Result<Map, StoreError> {
        if version == self.state.head() {
            return Ok(self.state.head_map.clone());
        }
        let manifest = self
            .state
            .manifests
            .range(..=version)
            .next_back()
            .map(|(id, span)| (*id, *span));
        let (start, mut map) = match manifest {
            Some((id, span)) => {
                let body = self.read_body(span, Kind::Manifest)?;
                (id, format::decode_map(&body).map_err(|_| damaged(span.at))?)
            }
            None => (0, Map::new()),
        };
        for id in start + 1..=version {
            if let Some(layer) = self.state.version(id) {
                layer.delta.apply(&mut map);
            }
        }
        Ok(map)
    }

    /// The image of a map, checked against the digest that was stored with it.
    pub(crate) fn build(&mut self, map: &Map, delta: &Delta) -> Result<Image, StoreError> {
        let mut wanted: BTreeMap<u32, Vec<(u32, &ObjectKey, Digest)>> = BTreeMap::new();
        for (key, reference) in map {
            let cached = self.cache.get(&reference.digest);
            if cached.is_none_or(|object| object.key() != key) {
                let Ref { digest, loc } = *reference;
                wanted
                    .entry(loc.blob)
                    .or_default()
                    .push((loc.index, key, digest));
            }
        }
        let mut found = Found::default();
        for (blob, objects) in wanted {
            self.read_objects(blob, &objects, &mut found)?;
        }
        let mut objects = Vec::with_capacity(map.len());
        for reference in map.values() {
            let object = found
                .objects
                .get(&reference.digest)
                .or_else(|| self.cache.get(&reference.digest));
            let Some(object) = object else {
                return Err(StoreError::Damaged(
                    "An object of the project is missing.".into(),
                ));
            };
            objects.push(Arc::clone(object));
        }
        self.remember(found.objects.into_values());
        let image = Image::from_objects(objects, delta.codepage.clone())
            .map_err(|_| StoreError::Damaged("A version has too many objects.".into()))?;
        if image.digest() != delta.digest {
            return Err(StoreError::Damaged(
                "A version does not match its checksum.".into(),
            ));
        }
        Ok(image)
    }

    pub(crate) fn read_objects(
        &mut self,
        blob: u32,
        objects: &[(u32, &ObjectKey, Digest)],
        found: &mut Found,
    ) -> Result<(), StoreError> {
        let Some(span) = self.state.blobs.get(&blob).map(|blob| blob.span) else {
            return Err(StoreError::Damaged(
                "An object of the project is missing.".into(),
            ));
        };
        let body = self.read_body(span, Kind::Objects)?;
        let texts = format::decode_texts(&body).map_err(|_| damaged(span.at))?;
        for (index, key, digest) in objects {
            if let Some(object) = found.objects.get(digest) {
                if object.key() == *key {
                    continue;
                }
                return Err(damaged(span.at));
            }
            let text = usize::try_from(*index)
                .ok()
                .and_then(|index| texts.get(index))
                .ok_or_else(|| damaged(span.at))?;
            found.bytes += text.len();
            if found.bytes > DF_BYTES_MAX {
                return Err(StoreError::Limit("schema size"));
            }
            let object = Object::read((*key).clone(), (*text).to_string())
                .filter(|object| object.digest() == digest)
                .ok_or_else(|| damaged(span.at))?;
            found.objects.insert(*digest, Arc::new(object));
        }
        Ok(())
    }

    pub(crate) fn remember(&mut self, objects: impl Iterator<Item = Arc<Object>>) {
        for object in objects {
            let bytes = object.text().len();
            if self.cache.len() >= CACHE_OBJECTS_MAX || self.cache_bytes + bytes > CACHE_BYTES_MAX {
                self.cache.clear();
                self.cache_bytes = 0;
            }
            if self.cache.insert(*object.digest(), object).is_none() {
                self.cache_bytes += bytes;
            }
        }
    }

    /// The delta of `image` over `base`, with records for the texts that the file lacks.
    pub(crate) fn plan(&self, base: &Map, image: &Image) -> Result<Plan, StoreError> {
        if !format::codepage_fits(image.codepage()) {
            return Err(StoreError::Limit("code page"));
        }
        if image
            .objects()
            .any(|object| object.key().name().len() > NAME_BYTES_MAX)
        {
            return Err(StoreError::Limit("name"));
        }
        let mut plan = Plan::new(self.state.next_blob);
        for object in image.objects() {
            let reference = base.get(object.key());
            match reference {
                Some(reference) if reference.digest == *object.digest() => continue,
                Some(_) => plan.changed += 1,
                None => plan.added += 1,
            }
            let known = self.state.index.get(object.digest()).map(|known| known.loc);
            let loc = match known {
                Some(loc) => loc,
                None => plan.keep(object)?,
            };
            let digest = *object.digest();
            plan.entries
                .push((object.key().clone(), Ref { digest, loc }));
        }
        let removed: Vec<ObjectKey> = base
            .keys()
            .filter(|key| image.object(key).is_none())
            .cloned()
            .collect();
        plan.removed = removed;
        plan.df_bytes = image
            .objects()
            .map(|object| object.text().len() as u64)
            .sum();
        if plan.df_bytes > DF_BYTES_MAX as u64 {
            return Err(StoreError::Limit("schema size"));
        }
        Ok(plan)
    }

    pub(crate) fn plan_records(&self, plan: &Plan) -> Result<Vec<Vec<u8>>, StoreError> {
        let mut records = Vec::with_capacity(plan.blobs.len() + 2);
        for (offset, objects) in plan.blobs.iter().enumerate() {
            let id = plan.first_blob + u32::try_from(offset).unwrap_or(u32::MAX);
            let body = format::encode_texts(objects.iter().map(|object| object.text()));
            records.push(frame::encode(Kind::Objects, id, &body)?);
        }
        Ok(records)
    }

    pub(crate) fn add_blobs(&mut self, plan: &Plan, spans: &[Span]) {
        for (offset, span) in spans.iter().take(plan.blobs.len()).enumerate() {
            let id = plan.first_blob + u32::try_from(offset).unwrap_or(u32::MAX);
            let added = self.state.add_blob(id, *span);
            assert!(added.is_ok(), "a new blob has a new id");
        }
        self.remember(plan.blobs.iter().flatten().cloned());
    }

    /// Rewrites the file without garbage when there is enough of it. The records
    /// are durable already, so a compaction that fails changes nothing for them.
    pub(crate) fn compact_if_due(&mut self) {
        let garbage = self.state.garbage_bytes();
        if garbage < self.limits.garbage_bytes || garbage < self.state.end / 2 {
            return;
        }
        let mut bytes = scan::header();
        for span in self.state.live_spans() {
            let start = bytes.len();
            bytes.resize(start + usize::try_from(span.len).unwrap_or(0), 0);
            let read = self.disk.read_at(span.at, &mut bytes[start..]);
            if read.is_err() || !frame::record_is_whole(&bytes[start..]) {
                return;
            }
        }
        self.disk.replace(&bytes).ok();
        match self.scan_again() {
            Ok(state) => self.state = state,
            Err(_) => self.broken = Some(Repair::Scan),
        }
    }

    pub(crate) fn info(&self, id: u32) -> Option<VersionInfo> {
        let version = self.state.version(id)?;
        let facts = &version.facts;
        Some(VersionInfo {
            id: VersionId(id),
            parent: (facts.parent != 0).then_some(VersionId(facts.parent)),
            created_ms: facts.created_ms,
            author: facts.author.clone(),
            message: facts.message.clone(),
            tags: Vec::new(),
            origin: facts.origin.clone(),
            added: facts.added,
            changed: facts.changed,
            removed: facts.removed,
            layer_bytes: version.layer_bytes,
            has_migration: self.state.migrations.contains_key(&id),
        })
    }

    pub(crate) fn stats(&self) -> StoreStats {
        StoreStats {
            file_bytes: self.state.end,
            full_bytes: self.state.full_bytes,
            versions: self.state.head(),
            objects: self.state.version_objects,
        }
    }

    pub(crate) fn decode_telemetry(&mut self, span: Span) -> Result<Telemetry, StoreError> {
        let body = self.read_body(span, Kind::Telemetry)?;
        serde_json::from_slice(&body).map_err(|_| damaged(span.at))
    }
}

/// The objects that were read for one answer, with the bytes of their texts.
#[derive(Default)]
pub(crate) struct Found {
    pub(crate) objects: HashMap<Digest, Arc<Object>>,
    bytes: usize,
}

/// The records that a delta needs.
pub(crate) struct Plan {
    pub(crate) first_blob: u32,
    pub(crate) blobs: Vec<Vec<Arc<Object>>>,
    blob_bytes: usize,
    kept: HashMap<Digest, Loc>,
    pub(crate) entries: Vec<(ObjectKey, Ref)>,
    pub(crate) removed: Vec<ObjectKey>,
    pub(crate) added: u32,
    pub(crate) changed: u32,
    pub(crate) df_bytes: u64,
}

const BLOB_BYTES_TARGET: usize = 1024 * 1024;

impl Plan {
    fn new(first_blob: u32) -> Plan {
        Plan {
            first_blob,
            blobs: Vec::new(),
            blob_bytes: 0,
            kept: HashMap::new(),
            entries: Vec::new(),
            removed: Vec::new(),
            added: 0,
            changed: 0,
            df_bytes: 0,
        }
    }

    fn keep(&mut self, object: &Arc<Object>) -> Result<Loc, StoreError> {
        if let Some(loc) = self.kept.get(object.digest()) {
            return Ok(*loc);
        }
        let bytes = object.text().len() + 4;
        if bytes + 4 > BODY_BYTES_MAX {
            return Err(StoreError::Limit("table"));
        }
        let full = self.blob_bytes + bytes > BLOB_BYTES_TARGET;
        if self
            .blobs
            .last()
            .is_none_or(|blob| full && !blob.is_empty())
        {
            self.blobs.push(Vec::new());
            self.blob_bytes = 0;
        }
        let offset = u32::try_from(self.blobs.len() - 1).unwrap_or(u32::MAX);
        let blob = self
            .first_blob
            .checked_add(offset)
            .filter(|blob| *blob < u32::MAX)
            .ok_or(StoreError::Limit("objects"))?;
        let Some(last) = self.blobs.last_mut() else {
            panic!("a blob was pushed")
        };
        let index = u32::try_from(last.len()).unwrap_or(u32::MAX);
        last.push(Arc::clone(object));
        self.blob_bytes += bytes;
        let loc = Loc { blob, index };
        self.kept.insert(*object.digest(), loc);
        Ok(loc)
    }

    pub(crate) fn delta(&self, image: &Image) -> Delta {
        Delta {
            codepage: image.codepage().map(str::to_string),
            digest: image.digest(),
            df_bytes: self.df_bytes,
            entries: self.entries.clone(),
            removed: self.removed.clone(),
        }
    }
}
