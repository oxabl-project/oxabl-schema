//! A project file on the file system keeps its versions across opens.

mod common;

use std::path::{Path, PathBuf};

use common::Must;
use oxabl_schema_api::{AppliedMigration, Origin, SimulationStep, VersionId};
use oxabl_schema_image::Image;
use oxabl_schema_store::{
    FileDisk, FileShelf, FileStore, Limits, NewVersion, ReadShelf, Shelf, Store, StoreError,
};

const SPORTS: &str = include_str!("../../image/tests/fixtures/sp2k.df");

fn sports() -> Image {
    Image::from_df(SPORTS).must("the fixture loads").image
}

fn version(message: &str) -> NewVersion {
    NewVersion {
        created_ms: 1_700_000_000_000,
        author: "someone".to_string(),
        message: message.to_string(),
        origin: Origin::File("sports.df".to_string()),
        tag: None,
    }
}

fn project() -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).must("a directory");
    let path = directory.path().join("sports.oxs");
    (directory, path)
}

fn open(path: &Path) -> Result<Box<dyn Store>, StoreError> {
    FileShelf::default().open(path)
}

fn two_versions(path: &Path) -> (Image, Image) {
    let first = sports();
    let second = first
        .edit(&[oxabl_schema::DfEdit::Rename {
            object: oxabl_schema::ObjectRef::table("Customer"),
            new_name: "Client".to_string(),
        }])
        .must("the rename is valid");
    let mut store = FileShelf::default().create(path).must("a new project");
    store.commit(&first, &version("first")).must("a commit");
    store.commit(&second, &version("second")).must("a commit");
    (first, second)
}

#[test]
fn versions_come_back_after_an_open() {
    let (_directory, path) = project();
    let (first, second) = two_versions(&path);
    let mut store = open(&path).must("the project opens");
    assert_eq!(store.head(), Some(VersionId(2)));
    assert_eq!(store.image(VersionId(1)).must("version 1"), first);
    assert_eq!(store.image(VersionId(2)).must("version 2"), second);
    let versions = store.versions();
    assert_eq!(versions[1].message, "second");
    assert_eq!(versions[1].parent, Some(VersionId(1)));
    assert_eq!((versions[1].added, versions[1].removed), (1, 1));
    assert!(versions[1].layer_bytes < versions[0].layer_bytes / 5);
    let stats = store.stats();
    assert!(stats.file_bytes < stats.full_bytes / 3);
}

#[test]
fn a_second_open_is_refused() {
    let (_directory, path) = project();
    two_versions(&path);
    let _store = open(&path).must("the project opens");
    assert_eq!(open(&path).err(), Some(StoreError::Locked));
}

#[test]
fn another_program_can_read_an_open_project() {
    let (_directory, path) = project();
    two_versions(&path);
    let _store = open(&path).must("the project opens");
    let bytes = std::fs::read(&path).must("a copy reads the file");
    assert!(bytes.starts_with(b"OXSCHEMA"));
}

#[test]
fn an_open_waits_for_a_program_that_is_ending() {
    let (_directory, path) = project();
    two_versions(&path);
    let store = open(&path).must("the project opens");
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(store);
        });
        let next = open(&path).must("the project opens after the first program ends");
        assert_eq!(next.head(), Some(VersionId(2)));
    });
}

#[test]
fn other_files_are_refused() {
    let (directory, path) = project();
    std::fs::write(&path, SPORTS).must("a file");
    assert_eq!(open(&path).err(), Some(StoreError::NotAProject));
    let newer = directory.path().join("newer.oxs");
    let mut bytes = b"OXSCHEMA".to_vec();
    bytes.extend_from_slice(&[9, 0, 0, 0, 0, 0, 0, 0]);
    std::fs::write(&newer, bytes).must("a file");
    assert_eq!(open(&newer).err(), Some(StoreError::TooNew));
    let missing = open(&directory.path().join("missing.oxs"));
    assert!(matches!(missing, Err(StoreError::Io(_))));
    assert!(matches!(
        FileShelf::default().create(&newer),
        Err(StoreError::Exists(_))
    ));
}

#[test]
fn a_torn_tail_and_damage_leave_the_versions_before_them() {
    let (_directory, path) = project();
    let (first, _) = two_versions(&path);
    let bytes = std::fs::read(&path).must("the file");
    std::fs::write(&path, &bytes[..bytes.len() - 3]).must("a torn tail");
    let mut store = open(&path).must("the project opens");
    assert_eq!(store.head(), Some(VersionId(1)));
    assert_eq!(store.image(VersionId(1)).must("version 1"), first);
    drop(store);
    let mut damaged = bytes.clone();
    damaged[200] ^= 1;
    std::fs::write(&path, &damaged).must("a damaged file");
    let store = open(&path).must("the project opens");
    assert!(store.versions().len() < 2);
    assert!(store.repaired().is_some());
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_written_is_named() {
    use std::os::unix::fs::PermissionsExt;
    let (_directory, path) = project();
    two_versions(&path);
    let permissions = std::fs::Permissions::from_mode(0o444);
    std::fs::set_permissions(&path, permissions).must("read only");
    let Err(StoreError::Io(message)) = open(&path) else {
        panic!("a file that cannot be written does not open")
    };
    assert!(message.contains("cannot be written"), "{message}");
}

fn applied(connection: &str, steps: usize, done: bool) -> AppliedMigration {
    AppliedMigration {
        connection: connection.to_string(),
        from: Some(VersionId(1)),
        to: VersionId(2),
        started_ms: 1,
        updated_ms: 2,
        steps: (0..steps)
            .map(|at| SimulationStep {
                name: format!("Load part {at}"),
                passed: true,
                elapsed_ms: 3,
                message: None,
                version: Some(VersionId(2)),
                todo: None,
            })
            .collect(),
        done,
        schema_digest: done.then(|| "00ff".to_string()),
    }
}

#[test]
fn applied_migrations_keep_the_newest_record_of_each_connection() {
    let (_directory, path) = project();
    two_versions(&path);
    let mut store = open(&path).must("the project opens");
    store
        .record_applied(&applied("dev", 1, false))
        .must("a record");
    store
        .record_applied(&applied("test", 2, true))
        .must("a record");
    store
        .record_applied(&applied("dev", 2, true))
        .must("a record");
    drop(store);
    let mut store = open(&path).must("the project opens");
    let records = store.applied().must("the records");
    assert_eq!(
        records,
        vec![applied("dev", 2, true), applied("test", 2, true)]
    );
}

#[test]
fn a_refused_tag_makes_no_version() {
    let (_directory, path) = project();
    let mut store = FileShelf::default().create(&path).must("a new project");
    let mut tagged = version("first");
    tagged.tag = Some("v1".to_string());
    assert_eq!(
        store.commit(&sports(), &tagged).must("a commit"),
        VersionId(1)
    );
    let mut refused = version("second");
    refused.tag = Some("x".repeat(1_000));
    assert!(store.commit(&Image::default(), &refused).is_err());
    drop(store);
    let store = open(&path).must("the project opens");
    let versions = store.versions();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].tags, vec!["v1".to_string()]);
}

/// A second open of a file that a program holds: on Unix the file opens and
/// waits for the lock; on Windows the open itself is refused.
fn second_open(path: &Path) -> Option<FileDisk> {
    if cfg!(windows) {
        assert_eq!(FileDisk::open(path).err(), Some(StoreError::Locked));
        return None;
    }
    Some(FileDisk::open(path).must("the file opens"))
}

#[test]
fn an_open_reads_what_the_program_before_it_wrote() {
    let (_directory, path) = project();
    two_versions(&path);
    let mut first = open(&path).must("the project opens");
    let waiting = second_open(&path);
    first
        .commit(&Image::default(), &version("third"))
        .must("a commit");
    drop(first);
    let disk = waiting.unwrap_or_else(|| FileDisk::open(&path).must("the file opens"));
    let mut store = FileStore::open(Box::new(disk), Limits::default()).must("the project opens");
    assert_eq!(store.head(), Some(VersionId(3)));
    store.commit(&sports(), &version("fourth")).must("a commit");
    drop(store);
    let store = open(&path).must("the project opens");
    assert_eq!(store.versions().len(), 4);
}

#[test]
fn a_file_that_a_compaction_put_in_place_stays_locked() {
    let (_directory, path) = project();
    let limits = Limits {
        garbage_bytes: 1,
        ..Limits::default()
    };
    let mut first = FileShelf { limits }.create(&path).must("a new project");
    let small = Image::from_df("ADD TABLE \"t\"\n\n").must("a schema").image;
    first.commit(&small, &version("first")).must("a commit");
    let waiting = second_open(&path);
    let before = first.stats().file_bytes;
    first.save_draft(Some(&sports())).must("a draft");
    first.save_draft(None).must("a draft");
    assert!(
        first.stats().file_bytes <= before,
        "the file did not compact"
    );
    let second = match waiting {
        Some(disk) => FileStore::open(Box::new(disk), limits).map(|_| ()),
        None => FileDisk::open(&path).map(|_| ()),
    };
    assert_eq!(second.err(), Some(StoreError::Locked));
    first.tag(VersionId(1), "kept").must("a tag");
    drop(first);
    let store = open(&path).must("the project opens");
    assert_eq!(store.versions()[0].tags, vec!["kept".to_string()]);
}

#[test]
fn a_last_change_whose_end_did_not_reach_the_disk_is_set_aside() {
    let (directory, path) = project();
    let (first, _) = two_versions(&path);
    let bytes = std::fs::read(&path).must("the file");
    let mut torn = bytes.clone();
    let len = torn.len();
    torn[len - 40..].fill(0);
    std::fs::write(&path, &torn).must("a torn file");
    let mut store = open(&path).must("the project opens");
    assert_eq!(store.head(), Some(VersionId(1)));
    assert_eq!(store.image(VersionId(1)).must("version 1"), first);
    let said = store.repaired().must("the open says what it cut");
    let kept: Vec<_> = std::fs::read_dir(directory.path())
        .must("the folder")
        .map(|entry| entry.must("an entry").path())
        .filter(|kept| kept != &path)
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(said.contains(&kept[0].display().to_string()), "{said}");
    let aside = std::fs::read(&kept[0]).must("the damaged file");
    assert_eq!(aside, torn);
    drop(store);
    assert_eq!(open(&path).must("the project opens").repaired(), None);
}

#[test]
fn a_read_open_refuses_a_damaged_file_and_leaves_it_as_it_is() {
    let (directory, path) = project();
    two_versions(&path);
    let torn = tear(&path);
    let refused = ReadShelf::default()
        .open(&path)
        .err()
        .must("the open fails");
    let StoreError::Cut(said) = refused else {
        panic!("{refused:?}")
    };
    assert!(said.contains("1 whole version"), "{said}");
    assert_eq!(std::fs::read(&path).must("the file"), torn);
    assert_eq!(beside(directory.path(), &path), Vec::<PathBuf>::new());
    let whole = open(&path).must("the project opens");
    assert_eq!(whole.head(), Some(VersionId(1)));
    drop(whole);
    let store = ReadShelf::default().open(&path).must("the project");
    assert!(ReadShelf::default().discard(&path, store).is_err());
    assert!(path.exists());
}

fn tear(path: &Path) -> Vec<u8> {
    let mut torn = std::fs::read(path).must("the file");
    let len = torn.len();
    torn[len - 40..].fill(0);
    std::fs::write(path, &torn).must("a torn file");
    torn
}

fn beside(directory: &Path, path: &Path) -> Vec<PathBuf> {
    let mut kept: Vec<_> = std::fs::read_dir(directory)
        .must("the folder")
        .map(|entry| entry.must("an entry").path())
        .filter(|kept| kept != path)
        .collect();
    kept.sort();
    kept
}

#[test]
fn a_second_cut_at_the_same_place_keeps_the_first() {
    let (directory, path) = project();
    two_versions(&path);
    let torn = tear(&path);
    drop(open(&path).must("the project opens"));
    let first = beside(directory.path(), &path);
    assert_eq!(first.len(), 1, "{first:?}");
    std::fs::write(&first[0], b"older").must("an older cut");
    std::fs::write(&path, &torn).must("a torn file again");
    let store = open(&path).must("the project opens");
    let said = store.repaired().must("the open says what it cut");
    let kept = beside(directory.path(), &path);
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert_eq!(std::fs::read(&first[0]).must("the older cut"), b"older");
    let second = kept
        .iter()
        .find(|kept| **kept != first[0])
        .must("a new cut");
    assert!(said.contains(&second.display().to_string()), "{said}");
    assert_eq!(std::fs::read(second).must("the new cut"), torn);
}

#[cfg(unix)]
#[test]
fn a_cut_that_cannot_be_kept_leaves_the_file_and_says_what_to_do() {
    use std::os::unix::fs::PermissionsExt;
    let (directory, path) = project();
    two_versions(&path);
    let torn = tear(&path);
    let folder = std::fs::Permissions::from_mode(0o555);
    std::fs::set_permissions(directory.path(), folder).must("a folder without new files");
    let refused = open(&path).err();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o755))
        .must("the folder back");
    let Some(StoreError::Io(said)) = refused else {
        panic!("the open went on: {refused:?}");
    };
    assert!(said.contains("Free some disk space"), "{said}");
    assert_eq!(std::fs::read(&path).must("the file"), torn);
    assert!(beside(directory.path(), &path).is_empty());
    assert!(open(&path).must("the project opens").repaired().is_some());
}

#[test]
fn a_file_that_lost_its_end_says_how_many_versions_are_left() {
    let (directory, path) = project();
    let mut store = FileShelf::default().create(&path).must("a new project");
    for at in 0..10 {
        let text = format!("ADD TABLE \"t\"\n  LABEL \"{at}\"\n\n");
        let image = Image::from_df(&text).must("a schema").image;
        store.commit(&image, &version("more")).must("a commit");
    }
    drop(store);
    let bytes = std::fs::read(&path).must("the file");
    let half = &bytes[..bytes.len() / 2];
    std::fs::write(&path, half).must("half a file");
    let store = open(&path).must("the project opens");
    let left = store.versions().len();
    assert!((2..9).contains(&left), "{left}");
    let said = store.repaired().must("the open says what it lost");
    assert!(said.contains(&format!("{left} whole versions")), "{said}");
    let kept = beside(directory.path(), &path);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(std::fs::read(&kept[0]).must("the copy"), half);
}

#[test]
fn a_page_that_did_not_reach_the_disk_costs_only_the_last_write() {
    const PAGE: usize = 4096;
    let (_directory, path) = project();
    let mut store = FileShelf::default().create(&path).must("a new project");
    let small = Image::from_df("ADD TABLE \"t\"\n\n").must("a schema").image;
    store.commit(&small, &version("first")).must("a commit");
    let short = usize::try_from(store.stats().file_bytes).must("a small file");
    store.commit(&sports(), &version("second")).must("a commit");
    drop(store);
    let bytes = std::fs::read(&path).must("the file");
    assert!(bytes.len() > 2 * PAGE, "{} bytes", bytes.len());
    for page in 0..bytes.len().div_ceil(PAGE) {
        let mut holed = bytes.clone();
        let end = ((page + 1) * PAGE).min(bytes.len());
        holed[(page * PAGE).max(short)..end].fill(0);
        std::fs::write(&path, &holed).must("a file with a hole");
        let mut store = open(&path).must("the project opens");
        assert_eq!(store.versions().len(), 1, "page {page}");
        assert_eq!(store.image(VersionId(1)).must("version 1"), small);
        assert!(store.repaired().is_some());
    }
}

#[cfg(unix)]
#[test]
fn a_project_opened_through_a_link_stays_one_file() {
    use std::os::unix::fs::PermissionsExt;
    let (directory, real) = project();
    let links = directory.path().join("links");
    std::fs::create_dir(&links).must("a folder");
    let link = links.join("link.oxs");
    let shelf = FileShelf {
        limits: Limits {
            garbage_bytes: 1,
            ..Limits::default()
        },
    };
    let small = Image::from_df("ADD TABLE \"t\"\n\n").must("a schema").image;
    let mut store = shelf.create(&real).must("a new project");
    store.commit(&small, &version("first")).must("a commit");
    drop(store);
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).must("a private file");
    std::os::unix::fs::symlink(&real, &link).must("a link");
    let mut store = shelf.open(&link).must("the project opens");
    let before = store.stats().file_bytes;
    store.save_draft(Some(&sports())).must("a draft");
    store.save_draft(None).must("no draft");
    assert!(store.stats().file_bytes <= before, "it did not compact");
    store.commit(&sports(), &version("second")).must("a commit");
    assert_eq!(shelf.open(&real).err(), Some(StoreError::Locked));
    drop(store);
    let kind = std::fs::symlink_metadata(&link).must("the link");
    assert!(kind.is_symlink(), "the link is a file now");
    let mode = std::fs::metadata(&real).must("the file").permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
    assert_eq!(open(&real).must("the project opens").versions().len(), 2);
    tear(&link);
    let store = shelf.open(&link).must("the project opens");
    assert!(store.repaired().is_some());
    assert_eq!(beside(&links, &link), Vec::<PathBuf>::new());
    let kept = beside(directory.path(), &real);
    let kept = kept.iter().find(|kept| **kept != links).must("the copy");
    let mode = std::fs::metadata(kept).must("the copy").permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
}
