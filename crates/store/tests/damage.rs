//! A project file that a disk, a crash or a person damaged opens to what it held, to what it held
//! before its last write, or not at all; a file that keeps changing stays small; and the texts of
//! a version have limits.

mod common;

use common::Must;
use oxabl_schema_api::{
    AppliedMigration, Origin, RenameHint, SimulationStep, TableActivity, Telemetry, VersionId,
};
use oxabl_schema_image::Image;
use oxabl_schema_store::{
    FileShelf, Limits, NewVersion, Shelf, Store, StoreError, StoredMigration, read_bytes,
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
        steps: vec![SimulationStep {
            name: "Load".into(),
            passed: true,
            elapsed_ms: 3,
            message: None,
            version: Some(VersionId(2)),
        }],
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

#[test]
fn a_damaged_byte_is_found_or_cut_with_the_last_write() {
    let bytes = every_kind();
    let whole = seen_in(&bytes).must("the file opens");
    assert_eq!(whole.measurements, 2);
    let before_last = Seen {
        measurements: 1,
        ..seen_in(&bytes).must("the file opens")
    };
    let mut found = 0;
    for at in 0..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[at] ^= 0x20;
        match seen_in(&damaged) {
            Err(_) => found += 1,
            Ok(seen) => assert!(
                seen == whole || seen == before_last,
                "byte {at} of {} gives {seen:?}",
                bytes.len()
            ),
        }
    }
    assert!(found > bytes.len() / 2, "{found} of {} found", bytes.len());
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
fn a_file_of_many_drafts_stays_small() {
    let limits = Limits {
        garbage_bytes: 4 * 1024,
        ..Limits::default()
    };
    let (_directory, mut store, path) = project(limits);
    store
        .commit(&image("base"), &version("base", None))
        .must("a commit");
    let base = store.stats().file_bytes;
    let mut largest = 0;
    for round in 0..300 {
        let draft = image(&format!("draft number {round}"));
        store.save_draft(Some(&draft)).must("a draft");
        largest = largest.max(store.stats().file_bytes);
    }
    assert!(largest < base + 16 * 1024, "{largest} bytes after {base}");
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
