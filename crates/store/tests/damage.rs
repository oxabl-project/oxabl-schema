//! A project file that a disk, a crash or a person damaged opens to what it held before the damage; a file that keeps changing stays small; and the texts of
//! a version have limits.

mod common;

use common::Must;
use oxabl_schema_api::{AppliedMigration, Origin, RenameHint, TableActivity, Telemetry, VersionId};
use oxabl_schema_image::Image;
use oxabl_schema_store::{
    Disk, FileShelf, FileStore, Limits, MemoryDisk, NewVersion, Shelf, Store, StoreError,
    StoredMigration, read_bytes,
};

const SMALL: &str = "ADD TABLE \"t\"\n  DUMP-NAME \"t\"\n\nADD FIELD \"f\" OF \"t\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  ORDER 10\n\nADD SEQUENCE \"s\"\n  INITIAL 0\n  INCREMENT 1\n\n";

fn image(label: &str) -> Image {
    let text = SMALL.replace("ORDER 10", &format!("LABEL \"{label}\"\n  ORDER 10"));
    Image::from_df(&text).must("the schema loads").image
}

fn version(message: &str, tag: Option<&str>) -> NewVersion {
    NewVersion {
        created_ms: 1_700_000_000_000,
        author: "someone".into(),
        message: message.into(),
        origin: Origin::File("small.df".into()),
        tag: tag.map(str::to_owned),
    }
}

fn telemetry(taken_ms: i64) -> Telemetry {
    Telemetry {
        taken_ms,
        tables: vec![TableActivity {
            table: "t".into(),
            reads: Some(7),
            ..TableActivity::default()
        }],
        ..Telemetry::default()
    }
}

fn applied() -> AppliedMigration {
    AppliedMigration {
        connection: "dev".into(),
        from: Some(VersionId(1)),
        to: VersionId(2),
        started_ms: 1,
        updated_ms: 2,
        steps: Vec::new(),
        done: true,
        schema_digest: Some("00ff".into()),
    }
}

fn project(limits: Limits) -> (tempfile::TempDir, Box<dyn Store>, std::path::PathBuf) {
    let directory = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).must("a directory");
    let path = directory.path().join("small.oxs");
    let store = FileShelf { limits }.create(&path).must("a new project");
    (directory, store, path)
}

/// A file with a record of each kind; the last write is a measurement.
fn every_kind() -> Vec<u8> {
    let (_directory, mut store, path) = project(Limits::default());
    store
        .commit(&image("one"), &version("first", None))
        .must("a commit");
    store
        .commit(&image("two"), &version("second", Some("v2")))
        .must("a commit");
    let migration = StoredMigration {
        renames: vec![RenameHint {
            object: oxabl_schema_api::ObjectName {
                kind: oxabl_schema_api::ObjectKind::Table,
                table: None,
                name: "t".into(),
            },
            new_name: "u".into(),
        }],
        scripts: Vec::new(),
    };
    store
        .save_migration(VersionId(2), &migration)
        .must("a migration");
    store.save_draft(Some(&image("draft"))).must("a draft");
    store
        .record_applied(&applied())
        .must("an applied migration");
    store.record(&telemetry(1)).must("a measurement");
    store.record(&telemetry(2)).must("a measurement");
    drop(store);
    std::fs::read(&path).must("the file")
}

/// What a person sees of a project.
#[derive(Debug, PartialEq)]
struct Seen {
    versions: Vec<(u32, String, Vec<String>)>,
    images: Vec<Image>,
    draft: Option<Image>,
    migrations: Vec<Option<StoredMigration>>,
    applied: Vec<AppliedMigration>,
    measurements: usize,
}

fn seen(store: &mut dyn Store) -> Result<Seen, StoreError> {
    let versions: Vec<_> = store
        .versions()
        .into_iter()
        .map(|info| (info.id.0, info.message, info.tags))
        .collect();
    let mut images = Vec::new();
    let mut migrations = Vec::new();
    for (id, _, _) in &versions {
        images.push(store.image(VersionId(*id))?);
        migrations.push(store.migration(VersionId(*id))?);
    }
    Ok(Seen {
        images,
        draft: store.draft()?,
        migrations,
        applied: store.applied()?,
        measurements: store.history(100)?.len(),
        versions,
    })
}

fn seen_in(bytes: &[u8]) -> Result<Seen, StoreError> {
    let mut store = read_bytes(bytes)?;
    seen(&mut store)
}

/// Bytes that the test can still read after the store that held them is gone.
#[derive(Clone, Default)]
struct SharedDisk(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl Disk for SharedDisk {
    fn size(&self) -> u64 {
        self.0.lock().must("the bytes").len() as u64
    }

    fn read_at(&mut self, at: u64, bytes: &mut [u8]) -> Result<(), StoreError> {
        MemoryDisk::new(self.0.lock().must("the bytes").clone()).read_at(at, bytes)
    }

    fn append(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        self.0.lock().must("the bytes").extend_from_slice(bytes);
        Ok(())
    }

    fn sync(&mut self) -> Result<(), StoreError> {
        Ok(())
    }

    fn truncate(&mut self, len: u64) -> Result<(), StoreError> {
        let len = usize::try_from(len).must("a small file");
        self.0.lock().must("the bytes").truncate(len);
        Ok(())
    }

    fn replace(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        bytes.clone_into(&mut self.0.lock().must("the bytes"));
        Ok(())
    }

    fn lock(&mut self) -> Result<(), StoreError> {
        Ok(())
    }
}

#[test]
fn every_damaged_byte_of_a_record_is_found_and_costs_only_what_follows() {
    let bytes = every_kind();
    let whole = seen_in(&bytes).must("the file opens");
    assert_eq!((whole.versions.len(), whole.measurements), (2, 2));
    let mut counts = std::collections::BTreeSet::new();
    for at in 16..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[at] ^= 0x20;
        let disk = SharedDisk::default();
        disk.0.lock().must("the bytes").clone_from(&damaged);
        let mut store = FileStore::open(Box::new(disk.clone()), Limits::default())
            .must("the damaged file opens");
        assert!(store.repaired().is_some(), "byte {at} was not seen");
        let left = seen(&mut store).must("what is left reads");
        let count = left.versions.len();
        counts.insert(count);
        assert_eq!(left.images, whole.images[..count], "byte {at}");
        assert!(left != whole, "byte {at} lost nothing");
        let cut = disk.0.lock().must("the bytes").clone();
        assert!(cut.len() <= at && bytes.starts_with(&cut), "byte {at}");
    }
    assert_eq!(counts.into_iter().collect::<Vec<_>>(), [0, 1, 2]);
}

#[test]
fn a_tail_cut_anywhere_in_the_last_write_loses_only_that_write() {
    let (_directory, mut store, path) = project(Limits::default());
    store
        .commit(&image("one"), &version("first", None))
        .must("a commit");
    let short = usize::try_from(store.stats().file_bytes).must("a small file");
    store
        .commit(&image("two"), &version("second", None))
        .must("a commit");
    drop(store);
    let bytes = std::fs::read(&path).must("the file");
    let first = seen_in(&bytes[..short]).must("version 1 opens");
    assert_eq!(first.versions.len(), 1);
    for end in short..bytes.len() {
        let seen = seen_in(&bytes[..end]).must("a torn tail opens");
        assert_eq!(seen, first, "a cut at byte {end} of {}", bytes.len());
    }
    assert_eq!(seen_in(&bytes).must("the file opens").versions.len(), 2);
}

#[test]
fn a_file_of_many_drafts_compacts_when_its_garbage_is_due() {
    let garbage = 4 * 1024;
    let limits = Limits {
        garbage_bytes: garbage,
        ..Limits::default()
    };
    let (_directory, mut store, path) = project(limits);
    store
        .commit(&image("base"), &version("base", None))
        .must("a commit");
    let base = store.stats().file_bytes;
    store
        .save_draft(Some(&image("draft number 0")))
        .must("a draft");
    let draft = store.stats().file_bytes - base;
    let (mut largest, mut shrunk) = (0, 0);
    for round in 1..300 {
        let before = store.stats().file_bytes;
        let draft = image(&format!("draft number {round}"));
        store.save_draft(Some(&draft)).must("a draft");
        let after = store.stats().file_bytes;
        largest = largest.max(after);
        shrunk += u32::from(after < before);
    }
    assert!(shrunk > 10, "{shrunk} compactions");
    assert!(
        largest >= base + garbage,
        "{largest} bytes: it compacted before its garbage was due"
    );
    assert!(
        largest <= base + garbage + 3 * draft,
        "{largest} bytes after {base}"
    );
    let last = store.draft().must("the draft");
    drop(store);
    let mut again = FileShelf { limits }.open(&path).must("the project opens");
    assert_eq!(again.draft().must("the draft"), last);
    assert_eq!(again.versions().len(), 1);
}

#[test]
fn the_texts_of_a_version_have_a_limit() {
    let (_directory, mut store, _path) = project(Limits::default());
    let most = "x".repeat(64 * 1024);
    let over = format!("{most}x");
    let author = |text: &str| NewVersion {
        author: text.to_owned(),
        ..version("m", None)
    };
    let origin = |text: &str| NewVersion {
        origin: Origin::File(text.to_owned()),
        ..version("m", None)
    };
    let cases = [
        (author(&most), author(&over), "author"),
        (version(&most, None), version(&over, None), "message"),
        (origin(&most), origin(&over), "origin"),
    ];
    for (round, (fits, refused, what)) in cases.into_iter().enumerate() {
        let schema = image(&format!("round {round}"));
        assert_eq!(
            store.commit(&schema, &refused).err(),
            Some(StoreError::Limit(what))
        );
        store.commit(&schema, &fits).must("a text at the limit");
    }
    assert_eq!(store.versions().len(), 3);
}

#[test]
fn a_draft_like_the_last_one_or_the_head_writes_nothing() {
    let (_directory, mut store, _path) = project(Limits::default());
    store
        .save_draft(Some(&Image::default()))
        .must("an empty draft");
    assert_eq!(store.draft().must("the draft"), None);
    store
        .save_draft(Some(&image("first")))
        .must("a first draft");
    assert_eq!(store.draft().must("the draft"), Some(image("first")));
    store
        .commit(&image("base"), &version("base", None))
        .must("a commit");
    let base = store.stats().file_bytes;
    store.save_draft(None).must("no draft");
    store
        .save_draft(Some(&image("base")))
        .must("the head as a draft");
    assert_eq!(store.stats().file_bytes, base);
    assert_eq!(store.draft().must("the draft"), None);
    store.save_draft(Some(&image("draft"))).must("a draft");
    let drafted = store.stats().file_bytes;
    assert!(drafted > base);
    store
        .save_draft(Some(&image("draft")))
        .must("the same draft");
    assert_eq!(store.stats().file_bytes, drafted);
    store.save_draft(None).must("no draft");
    assert_eq!(store.draft().must("the draft"), None);
    let head = image("base");
    let other_code_page =
        Image::from_objects(head.objects().cloned(), Some("UTF-8".into())).must("an image");
    store
        .save_draft(Some(&other_code_page))
        .must("a draft with another code page");
    assert_eq!(store.draft().must("the draft"), Some(other_code_page));
}

#[test]
fn tags_and_connections_have_limits() {
    let (_directory, mut store, path) = project(Limits::default());
    store
        .commit(&image("one"), &version("one", None))
        .must("a commit");
    let one = VersionId(1);
    assert_eq!(store.tag(one, ""), Err(StoreError::Limit("tag")));
    assert_eq!(
        store.tag(one, &"t".repeat(257)),
        Err(StoreError::Limit("tag"))
    );
    store.tag(one, &"t".repeat(256)).must("a tag at the limit");
    assert_eq!(
        store.tag(VersionId(9), "nine"),
        Err(StoreError::NoVersion(VersionId(9)))
    );
    let migration = StoredMigration::default();
    assert_eq!(
        store.save_migration(VersionId(9), &migration),
        Err(StoreError::NoVersion(VersionId(9)))
    );
    let named = |connection: String| AppliedMigration {
        connection,
        ..applied()
    };
    assert_eq!(
        store.record_applied(&named(String::new())),
        Err(StoreError::Limit("connection name"))
    );
    let long = named("c".repeat(64 * 1024 + 1));
    assert_eq!(
        store.record_applied(&long),
        Err(StoreError::Limit("connection name"))
    );
    store
        .record_applied(&named("c".repeat(64 * 1024)))
        .must("a name at the limit");
    for at in 1..1024 {
        store
            .record_applied(&named(format!("dev{at}")))
            .must("a connection");
    }
    let refused = store.record_applied(&named("one more".into()));
    assert_eq!(refused, Err(StoreError::Limit("connections")));
    store
        .record_applied(&named("dev1".into()))
        .must("a known connection");
    assert_eq!(store.applied().must("the records").len(), 1024);
    FileShelf::default()
        .discard(&path, store)
        .must("the file goes");
    assert!(!path.exists());
}

#[test]
fn damage_before_a_large_record_is_found() {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut noise = |length: usize| -> String {
        (0..length)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                char::from(
                    b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
                        [(state % 62) as usize],
                )
            })
            .collect()
    };
    let mut text = String::from("ADD TABLE \"big\"\n\n");
    for field in 0..45 {
        let label = noise(50_000);
        text.push_str(&format!(
            "ADD FIELD \"f{field}\" OF \"big\" AS character\n  FORMAT \"x(8)\"\n  LABEL \"{label}\"\n\n"
        ));
    }
    let big = Image::from_df(&text).must("the schema loads").image;
    let (_directory, mut store, path) = project(Limits::default());
    store
        .commit(&image("small"), &version("small", None))
        .must("a commit");
    let start = store.stats().file_bytes;
    store.commit(&big, &version("big", None)).must("a commit");
    let end = store.stats().file_bytes;
    store
        .commit(&image("after"), &version("after", None))
        .must("a commit");
    drop(store);
    let mut bytes = std::fs::read(&path).must("the file");
    assert!(bytes.len() > 3 * 1024 * 1024 / 2, "{} bytes", bytes.len());
    let at = usize::try_from(start + (end - start) / 2).must("a small file");
    bytes[at] ^= 0x20;
    let store = read_bytes(&bytes).must("the file opens");
    assert_eq!(store.versions().len(), 1);
    assert!(store.repaired().is_some());
}

#[test]
fn compaction_waits_until_garbage_is_half_the_file() {
    let limits = Limits {
        garbage_bytes: 1024,
        ..Limits::default()
    };
    let (_directory, mut store, _path) = project(limits);
    store
        .commit(&many(200, "base"), &version("base", None))
        .must("a commit");
    let base = store.stats().file_bytes;
    let mut largest = 0;
    for round in 0..200 {
        let draft = image(&format!("draft {round}"));
        store.save_draft(Some(&draft)).must("a draft");
        largest = largest.max(store.stats().file_bytes);
    }
    assert!(
        largest >= 2 * base,
        "{largest} bytes: it compacted before the garbage was half of {base}"
    );
    assert!(
        largest <= 2 * base + 4 * 1024,
        "{largest} bytes after {base}"
    );
}

#[test]
fn many_like_tables_take_little_room() {
    let (_directory, mut store, _path) = project(Limits::default());
    store
        .commit(&many(400, "one"), &version("one", None))
        .must("a commit");
    let stats = store.stats();
    assert!(
        stats.file_bytes * 8 < stats.full_bytes,
        "{} bytes for {} of text",
        stats.file_bytes,
        stats.full_bytes
    );
    assert_eq!((stats.versions, stats.objects), (1, 400));
    let layer = store.versions()[0].layer_bytes;
    assert!(
        layer > 0 && layer <= stats.file_bytes,
        "{layer} of {}",
        stats.file_bytes
    );
}

/// A schema of `tables` tables that differ in little but their names.
fn many(tables: usize, label: &str) -> Image {
    let mut text = String::new();
    for table in 0..tables {
        text.push_str(&format!(
            "ADD TABLE \"t{table}\"\n  DUMP-NAME \"t{table}\"\n\n"
        ));
        for field in 0..8 {
            text.push_str(&format!(
                "ADD FIELD \"f{field}\" OF \"t{table}\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  LABEL \"{label} {field}\"\n  ORDER {field}0\n\n"
            ));
        }
    }
    Image::from_df(&text).must("the schema loads").image
}

#[test]
fn measurements_keep_the_newest_within_their_limits() {
    let by_count = Limits {
        telemetry_samples: 5,
        ..Limits::default()
    };
    let (_directory, mut store, path) = project(by_count);
    for taken in 0..8 {
        store.record(&telemetry(taken)).must("a measurement");
    }
    let kept: Vec<i64> = store
        .history(100)
        .must("the history")
        .iter()
        .map(|t| t.taken_ms)
        .collect();
    assert_eq!(kept, [3, 4, 5, 6, 7]);
    drop(store);
    let mut again = FileShelf { limits: by_count }
        .open(&path)
        .must("the project opens");
    assert_eq!(again.history(2).must("the history").len(), 2);
    drop(again);
    let (_directory, mut store, _path) = project(Limits::default());
    let before = store.stats().file_bytes;
    store.record(&telemetry(10)).must("a measurement");
    let record = store.stats().file_bytes - before;
    let fit_three = Limits {
        telemetry_bytes: 3 * record + record / 2,
        ..Limits::default()
    };
    assert_eq!(
        newest(fit_three, 10..20),
        [17, 18, 19],
        "records of {record} bytes"
    );
    let tiny = Limits {
        telemetry_bytes: 1,
        ..Limits::default()
    };
    assert_eq!(
        newest(tiny, 10..14),
        [13],
        "the newest stays alone over the limit"
    );
}

/// What a project of these limits keeps of measurements taken at `taken`.
fn newest(limits: Limits, taken: std::ops::Range<i64>) -> Vec<i64> {
    let (_directory, mut store, _path) = project(limits);
    for at in taken {
        store.record(&telemetry(at)).must("a measurement");
    }
    let kept = store.history(100).must("the history");
    kept.iter().map(|t| t.taken_ms).collect()
}
