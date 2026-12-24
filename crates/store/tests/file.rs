//! A project file on the file system keeps its versions across opens.

mod common;

use std::path::{Path, PathBuf};

use common::Must;
use oxabl_schema_api::{Origin, VersionId};
use oxabl_schema_image::Image;
use oxabl_schema_store::{FileShelf, NewVersion, Shelf, Store, StoreError};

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
        Err(StoreError::Io(_))
    ));
}

#[test]
fn a_torn_tail_is_cut_and_damage_is_named() {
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
    assert!(matches!(open(&path).err(), Some(StoreError::Damaged(_))));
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
