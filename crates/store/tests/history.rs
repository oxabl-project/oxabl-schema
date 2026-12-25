//! The history of one object comes from the layers, not from whole images.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use common::Must;
use oxabl_schema::{DfEdit, ObjectRef};
use oxabl_schema_api::{Origin, VersionId};
use oxabl_schema_image::{Image, ObjectKey};
use oxabl_schema_store::{Disk, FileStore, Limits, MemoryDisk, NewVersion, Store, StoreError};

const TABLES: usize = 8;

/// A disk in memory that counts what is read from it.
struct Counting {
    inner: MemoryDisk,
    reads: Arc<AtomicU64>,
    bytes: Arc<AtomicU64>,
}

impl Disk for Counting {
    fn size(&self) -> u64 {
        self.inner.size()
    }
    fn read_at(&mut self, at: u64, bytes: &mut [u8]) -> Result<(), StoreError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        self.inner.read_at(at, bytes)
    }
    fn append(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        self.inner.append(bytes)
    }
    fn sync(&mut self) -> Result<(), StoreError> {
        self.inner.sync()
    }
    fn truncate(&mut self, len: u64) -> Result<(), StoreError> {
        self.inner.truncate(len)
    }
    fn replace(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        self.inner.replace(bytes)
    }
    fn lock(&mut self) -> Result<(), StoreError> {
        self.inner.lock()
    }
}

struct Counted {
    store: FileStore,
    reads: Arc<AtomicU64>,
    bytes: Arc<AtomicU64>,
}

fn store() -> Counted {
    let reads = Arc::new(AtomicU64::new(0));
    let bytes = Arc::new(AtomicU64::new(0));
    let disk = Counting {
        inner: MemoryDisk::default(),
        reads: Arc::clone(&reads),
        bytes: Arc::clone(&bytes),
    };
    let store = FileStore::create(Box::new(disk), Limits::default()).must("a store");
    Counted {
        store,
        reads,
        bytes,
    }
}

fn version(n: u64) -> NewVersion {
    NewVersion {
        created_ms: 1_700_000_000_000,
        author: "someone".into(),
        message: format!("version {n}"),
        origin: Origin::Edit,
        tag: None,
    }
}

fn name(table: usize) -> String {
    format!("t{table}")
}

fn first() -> Image {
    let mut text = String::new();
    for table in 0..TABLES {
        let t = name(table);
        text.push_str(&format!(
            "ADD TABLE \"{t}\"\n  AREA \"Data\"\n\nADD FIELD \"f\" OF \"{t}\" AS integer\n  FORMAT \"9\"\n  INITIAL \"0\"\n  ORDER 10\n\n"
        ));
    }
    Image::from_df(&text).must("the schema loads").image
}

fn relabel(image: &Image, table: usize, label: &str) -> Image {
    image
        .set_attribute(&ObjectRef::table(&name(table)), "LABEL", Some(label))
        .must("a label")
}

/// A small generator, so the test needs no dependency.
fn next(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *seed >> 33
}

#[test]
fn the_history_of_a_table_is_every_version_that_touched_it() {
    let mut counted = store();
    let mut image = first();
    counted.store.commit(&image, &version(1)).must("a commit");
    let mut expected: BTreeMap<usize, Vec<u32>> =
        (0..TABLES).map(|table| (table, vec![1])).collect();
    let mut removed = [false; TABLES];
    let mut seed = 7;
    for n in 2..=300_u32 {
        let table = usize::try_from(next(&mut seed) % TABLES as u64).must("a table");
        image = if removed[table] {
            let text = format!("ADD TABLE \"{}\"\n  AREA \"Data\"\n", name(table));
            image.apply_df(&text).must("an add").image
        } else if next(&mut seed).is_multiple_of(10) {
            let object = ObjectRef::table(&name(table));
            image
                .edit(&[DfEdit::RemoveDirective { object }])
                .must("a removal")
        } else {
            relabel(&image, table, &format!("Label {n}"))
        };
        removed[table] = image.object(&ObjectKey::table(&name(table))).is_none();
        expected.entry(table).or_default().push(n);
        counted
            .store
            .commit(&image, &version(u64::from(n)))
            .must("a commit");
    }
    let head = counted.store.head().must("a head");
    for (table, versions) in expected {
        let key = ObjectKey::table(&name(table));
        let history = counted
            .store
            .object_history(&key, head, 1_000)
            .must("a history");
        let found: Vec<u32> = history.iter().map(|(v, _)| v.0).collect();
        let mut wanted = versions.clone();
        wanted.reverse();
        assert_eq!(found, wanted, "table {table}");
        for (at, object) in history {
            let image = counted.store.image(at).must("an image");
            assert_eq!(
                image.object(&key).map(|o| o.text()),
                object.as_ref().map(|o| o.text())
            );
        }
    }
}

#[test]
fn a_history_over_ten_thousand_versions_reads_only_what_it_returns() {
    let mut counted = store();
    let mut image = first();
    counted.store.commit(&image, &version(1)).must("a commit");
    for n in 2..=10_000_u32 {
        let table = if [2_000, 6_000, 9_999].contains(&n) {
            0
        } else {
            1 + usize::try_from(n).must("n") % (TABLES - 1)
        };
        image = relabel(&image, table, &format!("Label {n}"));
        counted
            .store
            .commit(&image, &version(u64::from(n)))
            .must("a commit");
    }
    let size = counted.store.stats().file_bytes;
    counted.reads.store(0, Ordering::Relaxed);
    counted.bytes.store(0, Ordering::Relaxed);
    let key = ObjectKey::table(&name(0));
    let history = counted
        .store
        .object_history(&key, VersionId(10_000), 10)
        .must("a history");
    let found: Vec<u32> = history.iter().map(|(v, _)| v.0).collect();
    assert_eq!(found, [9_999, 6_000, 2_000, 1]);
    let reads = counted.reads.load(Ordering::Relaxed);
    let bytes = counted.bytes.load(Ordering::Relaxed);
    assert!(reads <= 2 * found.len() as u64, "{reads} reads");
    assert!(bytes * 100 < size, "{bytes} bytes of {size}");
}

/// A store that answers `object_history` with the default of the trait, from whole images.
struct ByImages(FileStore);

impl Store for ByImages {
    fn versions(&self) -> Vec<oxabl_schema_api::VersionInfo> {
        self.0.versions()
    }
    fn head(&self) -> Option<VersionId> {
        self.0.head()
    }
    fn image(&mut self, version: VersionId) -> Result<Image, StoreError> {
        self.0.image(version)
    }
    fn commit(&mut self, image: &Image, version: &NewVersion) -> Result<VersionId, StoreError> {
        self.0.commit(image, version)
    }
    fn tag(&mut self, version: VersionId, tag: &str) -> Result<(), StoreError> {
        self.0.tag(version, tag)
    }
    fn draft(&mut self) -> Result<Option<Image>, StoreError> {
        self.0.draft()
    }
    fn save_draft(&mut self, draft: Option<&Image>) -> Result<(), StoreError> {
        self.0.save_draft(draft)
    }
    fn migration(
        &mut self,
        version: VersionId,
    ) -> Result<Option<oxabl_schema_store::StoredMigration>, StoreError> {
        self.0.migration(version)
    }
    fn save_migration(
        &mut self,
        version: VersionId,
        migration: &oxabl_schema_store::StoredMigration,
    ) -> Result<(), StoreError> {
        self.0.save_migration(version, migration)
    }
    fn record(&mut self, telemetry: &oxabl_schema_api::Telemetry) -> Result<(), StoreError> {
        self.0.record(telemetry)
    }
    fn history(&mut self, limit: u32) -> Result<Vec<oxabl_schema_api::Telemetry>, StoreError> {
        self.0.history(limit)
    }
    fn stats(&self) -> oxabl_schema_api::StoreStats {
        self.0.stats()
    }
    fn record_applied(
        &mut self,
        applied: &oxabl_schema_api::AppliedMigration,
    ) -> Result<(), StoreError> {
        self.0.record_applied(applied)
    }
    fn applied(&mut self) -> Result<Vec<oxabl_schema_api::AppliedMigration>, StoreError> {
        self.0.applied()
    }
}

#[test]
fn the_history_from_images_agrees_with_the_history_from_layers() {
    let mut counted = store();
    let mut image = first();
    counted.store.commit(&image, &version(1)).must("a commit");
    let mut seed = 11;
    for n in 2..=60_u32 {
        let table = usize::try_from(next(&mut seed) % 3).must("a table");
        image = if next(&mut seed).is_multiple_of(7) {
            let object = ObjectRef::table(&name(table));
            match image.edit(&[DfEdit::RemoveDirective { object }]) {
                Ok(removed) => removed,
                Err(_) => image,
            }
        } else if image.object(&ObjectKey::table(&name(table))).is_none() {
            let text = format!("ADD TABLE \"{}\"\n  AREA \"Data\"\n", name(table));
            image.apply_df(&text).must("an add").image
        } else {
            relabel(&image, table, &format!("Label {n}"))
        };
        counted
            .store
            .commit(&image, &version(u64::from(n)))
            .must("a commit");
    }
    let mut layers = counted.store;
    let mut wanted = Vec::new();
    for table in 0..4 {
        for (at, limit) in [
            (60, 1_000),
            (60, 1),
            (60, 3),
            (30, 1_000),
            (30, 2),
            (1, 1_000),
            (2, 0),
        ] {
            let key = ObjectKey::table(&name(table));
            let history = layers
                .object_history(&key, VersionId(at), limit)
                .must("a history");
            wanted.push((table, at, limit, history));
        }
    }
    let mut images = ByImages(layers);
    for (table, at, limit, history) in wanted {
        let key = ObjectKey::table(&name(table));
        let found = images
            .object_history(&key, VersionId(at), limit)
            .must("a history");
        assert_eq!(found, history, "table {table} at {at}, at most {limit}");
    }
    let past_head = images.object_history(&ObjectKey::table(&name(0)), VersionId(61), 10);
    assert_eq!(past_head.err(), Some(StoreError::NoVersion(VersionId(61))));
    assert_eq!(images.repaired(), None);
}
