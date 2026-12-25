//! The shelf in memory keeps a project as the file does. One life of a project runs on both.

mod common;

use std::path::{Path, PathBuf};

use common::Must;
use oxabl_schema_api::{
    AppliedMigration, MigrationScript, Origin, ScriptPhase, Telemetry, VersionId,
};
use oxabl_schema_engine::MemoryShelf;
use oxabl_schema_image::Image;
use oxabl_schema_store::{FileShelf, NewVersion, Shelf, Store, StoreError, StoredMigration};

const VERSIONS_MAX: u32 = 10_000;
const HISTORY_MAX: i64 = 10_000;
const APPLIED_MAX: usize = 1_024;

fn table(name: &str, fields: &[&str]) -> String {
    let mut text = format!("ADD TABLE \"{name}\"\n  AREA \"Data\"\n\n");
    for (at, field) in fields.iter().enumerate() {
        text.push_str(&format!(
            "ADD FIELD \"{field}\" OF \"{name}\" AS character\n  FORMAT \"x(8)\"\n  POSITION {}\n  ORDER {}\n\n",
            at + 2,
            (at + 1) * 10
        ));
    }
    text
}

fn image(tables: &[(&str, &[&str])]) -> Image {
    let mut text: String = tables.iter().map(|(n, f)| table(n, f)).collect();
    text.push_str(".\nPSC\ncpstream=UTF-8\n.\n0000000000\n");
    Image::from_df(&text).must().image
}

fn new_version(message: &str, tag: Option<&str>) -> NewVersion {
    NewVersion {
        created_ms: 5_000,
        author: "tester".into(),
        message: message.into(),
        origin: Origin::Edit,
        tag: tag.map(str::to_owned),
    }
}

fn applied(connection: &str, to: u32) -> AppliedMigration {
    AppliedMigration {
        connection: connection.into(),
        from: None,
        to: VersionId(to),
        started_ms: 1,
        updated_ms: 2,
        steps: Vec::new(),
        done: true,
        schema_digest: None,
    }
}

fn measure(at: i64) -> Telemetry {
    Telemetry {
        taken_ms: at,
        ..Telemetry::default()
    }
}

fn text_bytes(image: &Image) -> u64 {
    image.objects().map(|o| o.text().len() as u64).sum()
}

fn life(shelf: &dyn Shelf, path: &Path, exact_bytes: bool) {
    let mut store = shelf.create(path).must();
    assert!(shelf.create(path).is_err());
    assert_eq!(shelf.open(path).err(), Some(StoreError::Locked));
    assert!(store.versions().is_empty());
    assert_eq!(store.head(), None);
    assert_eq!(store.draft().must(), None);
    assert!(store.history(10).must().is_empty());
    assert!(store.applied().must().is_empty());
    assert_eq!(
        store.image(VersionId(1)).err(),
        Some(StoreError::NoVersion(VersionId(1)))
    );

    let (one, two) = commits(&mut *store, exact_bytes);

    tags(&mut *store, &two);
    drafts_and_migrations(&mut *store, &one);
    measurements_and_records(&mut *store);

    drop(store);
    let reopened = shelf.open(path).must();
    assert_eq!(reopened.versions().len(), 4);
    let store = reopened;
    shelf.discard(path, store).must();
    assert!(shelf.open(path).is_err());
}

fn commits(store: &mut dyn Store, exact_bytes: bool) -> (Image, Image) {
    let one = image(&[("Alpha", &["a", "b"]), ("Beta", &["c"]), ("Gamma", &["d"])]);
    let two = image(&[
        ("Alpha", &["a", "b", "e"]),
        ("Beta", &["c"]),
        ("Delta", &["f"]),
    ]);
    assert_eq!(
        store.commit(&one, &new_version("first", None)).must(),
        VersionId(1)
    );
    assert_eq!(
        store
            .commit(&two, &new_version("second", Some("live")))
            .must(),
        VersionId(2)
    );
    let versions = store.versions();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0].parent, None);
    assert_eq!(versions[1].parent, Some(VersionId(1)));
    let first = u32::try_from(one.len()).must();
    assert_eq!(
        (versions[0].added, versions[0].changed, versions[0].removed),
        (first, 0, 0)
    );
    assert_eq!(
        (versions[1].added, versions[1].changed, versions[1].removed),
        (1, 1, 1)
    );
    assert_eq!(versions[1].tags, vec!["live".to_string()]);
    assert_eq!(versions[1].author, "tester");
    assert_eq!(versions[1].message, "second");
    assert_eq!(versions[1].created_ms, 5_000);
    assert_eq!(store.head(), Some(VersionId(2)));
    assert_eq!(store.image(VersionId(1)).must().digest(), one.digest());
    assert_eq!(store.image(VersionId(2)).must().digest(), two.digest());
    if exact_bytes {
        assert_eq!(versions[0].layer_bytes, text_bytes(&one));
        let changed = two.changed_keys(&one);
        let expected: u64 = changed
            .iter()
            .filter_map(|key| two.object(key))
            .map(|o| o.text().len() as u64)
            .sum();
        assert_eq!(versions[1].layer_bytes, expected);
        let stats = store.stats();
        assert_eq!(stats.full_bytes, text_bytes(&one) + text_bytes(&two));
        assert_eq!(
            stats.file_bytes,
            versions[0].layer_bytes + versions[1].layer_bytes
        );
    }
    let stats = store.stats();
    assert_eq!(stats.versions, 2);
    if exact_bytes {
        assert_eq!(stats.objects, u32::try_from(two.len()).must());
    }
    (one, two)
}

fn tags(store: &mut dyn Store, two: &Image) {
    let long = "t".repeat(256);
    assert_eq!(
        store.tag(VersionId(1), "").err(),
        Some(StoreError::Limit("tag"))
    );
    assert_eq!(
        store.tag(VersionId(1), &"t".repeat(257)).err(),
        Some(StoreError::Limit("tag"))
    );
    store.tag(VersionId(1), &long).must();
    assert_eq!(store.versions()[0].tags, vec![long.clone()]);
    assert_eq!(
        store.tag(VersionId(9), "x").err(),
        Some(StoreError::NoVersion(VersionId(9)))
    );
    store.tag(VersionId(1), "live").must();
    let mut both = store.versions()[0].tags.clone();
    both.sort();
    assert_eq!(both, vec!["live".to_string(), long.clone()]);
    assert!(store.versions()[1].tags.is_empty());
    let bad = NewVersion {
        tag: Some(String::new()),
        ..new_version("bad", None)
    };
    assert_eq!(
        store.commit(two, &bad).err(),
        Some(StoreError::Limit("tag"))
    );
    let too_long = NewVersion {
        tag: Some("t".repeat(257)),
        ..new_version("bad", None)
    };
    assert_eq!(
        store.commit(two, &too_long).err(),
        Some(StoreError::Limit("tag"))
    );
    assert_eq!(store.versions().len(), 2);
    let keeps = NewVersion {
        tag: Some(long.clone()),
        ..new_version("third", None)
    };
    assert_eq!(store.commit(two, &keeps).must(), VersionId(3));
    let versions = store.versions();
    assert!(versions[0].tags.iter().all(|tag| *tag != long));
    assert_eq!(versions[2].tags, vec![long]);
    assert_eq!(
        (versions[2].added, versions[2].changed, versions[2].removed),
        (0, 0, 0)
    );
}

fn drafts_and_migrations(store: &mut dyn Store, draft: &Image) {
    store.save_draft(Some(draft)).must();
    assert_eq!(
        store.draft().must().map(|d| d.digest()),
        Some(draft.digest())
    );
    store.save_draft(None).must();
    assert_eq!(store.draft().must(), None);
    store.save_draft(Some(draft)).must();
    let next = image(&[("Alpha", &["z"])]);
    store.commit(&next, &new_version("fourth", None)).must();
    assert_eq!(store.draft().must(), None);

    assert_eq!(
        store.migration(VersionId(9)).err(),
        Some(StoreError::NoVersion(VersionId(9)))
    );
    assert_eq!(store.migration(VersionId(2)).must(), None);
    let script = MigrationScript {
        name: "fill".into(),
        phase: ScriptPhase::After,
        abl: "MESSAGE 1.".into(),
        generated: false,
    };
    let stored = StoredMigration {
        renames: Vec::new(),
        scripts: vec![script],
    };
    assert_eq!(
        store.save_migration(VersionId(9), &stored).err(),
        Some(StoreError::NoVersion(VersionId(9)))
    );
    store.save_migration(VersionId(2), &stored).must();
    assert_eq!(store.migration(VersionId(2)).must(), Some(stored));
    let flags: Vec<bool> = store.versions().iter().map(|v| v.has_migration).collect();
    assert_eq!(flags, vec![false, true, false, false]);
}

fn measurements_and_records(store: &mut dyn Store) {
    for at in 1..=5 {
        store.record(&measure(at)).must();
    }
    let taken = |list: Vec<Telemetry>| list.iter().map(|t| t.taken_ms).collect::<Vec<_>>();
    assert_eq!(taken(store.history(3).must()), vec![3, 4, 5]);
    assert_eq!(taken(store.history(5).must()), vec![1, 2, 3, 4, 5]);
    assert_eq!(taken(store.history(99).must()), vec![1, 2, 3, 4, 5]);
    assert!(store.history(0).must().is_empty());

    assert!(store.record_applied(&applied("", 1)).is_err());
    store.record_applied(&applied("zed", 1)).must();
    store.record_applied(&applied("amy", 2)).must();
    store.record_applied(&applied("zed", 3)).must();
    let records = store.applied().must();
    let seen: Vec<(&str, u32)> = records
        .iter()
        .map(|r| (r.connection.as_str(), r.to.0))
        .collect();
    assert_eq!(seen, vec![("amy", 2), ("zed", 3)]);
}

#[test]
fn a_project_in_memory_lives_as_a_project_on_disk() {
    life(&MemoryShelf::new(), Path::new("memory.oxs"), true);
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("shelf");
    std::fs::create_dir_all(&directory).must();
    let path = directory.join("life.oxs");
    if path.exists() {
        std::fs::remove_file(&path).must();
    }
    life(&FileShelf::default(), &path, false);
}

#[test]
fn a_project_in_memory_holds_its_limits() {
    let shelf = MemoryShelf::new();
    let mut store = shelf.create(Path::new("limits.oxs")).must();
    let small = image(&[("Alpha", &["a"])]);
    for at in 0..VERSIONS_MAX {
        assert!(
            store.commit(&small, &new_version("v", None)).is_ok(),
            "version {at}"
        );
    }
    assert_eq!(
        store.commit(&small, &new_version("v", None)).err(),
        Some(StoreError::Limit("versions"))
    );
    assert_eq!(store.stats().versions, VERSIONS_MAX);

    for at in 0..=HISTORY_MAX {
        store.record(&measure(at)).must();
    }
    let history = store.history(u32::MAX).must();
    assert_eq!(history.len(), usize::try_from(HISTORY_MAX).must());
    assert_eq!(history[0].taken_ms, 1);
    assert_eq!(history[history.len() - 1].taken_ms, HISTORY_MAX);

    for at in 0..APPLIED_MAX {
        store
            .record_applied(&applied(&format!("c{at:04}"), 1))
            .must();
    }
    assert_eq!(
        store.record_applied(&applied("one-more", 1)).err(),
        Some(StoreError::Limit("connections"))
    );
    store.record_applied(&applied("c0000", 2)).must();
    assert_eq!(store.applied().must().len(), APPLIED_MAX);
}
