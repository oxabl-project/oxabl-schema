//! What the store does with a file that a crash, a full disk or another program left in a state
//! that needs repair, and what it says about it.

mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use common::Must;
use oxabl_schema_api::{Origin, VersionId};
use oxabl_schema_image::Image;
use oxabl_schema_store::{
    Disk, FileDisk, FileShelf, FileStore, Limits, NewVersion, Shelf, Store, StoreError, is_project,
    read_bytes,
};

const SMALL: &str = "ADD TABLE \"t\"\n  DUMP-NAME \"t\"\n\nADD FIELD \"f\" OF \"t\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  ORDER 10\n\n";

fn image(label: &str) -> Image {
    let text = SMALL.replace("ORDER 10", &format!("LABEL \"{label}\"\n  ORDER 10"));
    Image::from_df(&text).must("the schema loads").image
}

fn version(message: &str) -> NewVersion {
    NewVersion {
        created_ms: 1_700_000_000_000,
        author: "someone".into(),
        message: message.into(),
        origin: Origin::File("small.df".into()),
        tag: None,
    }
}

fn folder() -> tempfile::TempDir {
    tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).must("a directory")
}

/// A project of two versions: its path, the length of the file after the first, and its bytes.
fn two_versions(directory: &tempfile::TempDir) -> (PathBuf, usize, Vec<u8>) {
    let path = directory.path().join("small.oxs");
    let mut store = FileShelf::default().create(&path).must("a new project");
    store
        .commit(&image("one"), &version("first"))
        .must("a commit");
    let short = usize::try_from(store.stats().file_bytes).must("a small file");
    store
        .commit(&image("two"), &version("second"))
        .must("a commit");
    drop(store);
    let bytes = std::fs::read(&path).must("the file");
    (path, short, bytes)
}

fn versions_of(bytes: &[u8]) -> Result<usize, StoreError> {
    read_bytes(bytes).map(|store| store.versions().len())
}

#[test]
fn only_a_project_file_is_called_one() {
    let directory = folder();
    let (_, _, bytes) = two_versions(&directory);
    assert!(is_project(&bytes));
    assert!(is_project(&bytes[..8]));
    assert!(!is_project(&bytes[..7]));
    assert!(!is_project(&[]));
    assert!(!is_project(b"OXSCHEMB and more"));
    assert!(!is_project(&bytes[1..]));
    assert!(!is_project(b"ADD TABLE \"t\"\n"));
}

#[test]
fn a_last_change_that_was_cut_says_what_the_open_did() {
    let directory = folder();
    let (path, _, bytes) = two_versions(&directory);
    let mut torn = bytes.clone();
    let len = torn.len();
    torn[len - 16..].fill(0);
    assert_eq!(versions_of(&torn).must("the file opens"), 1);
    let memory = read_bytes(&torn).must("the file opens");
    assert_eq!(
        memory.repaired().as_deref(),
        Some(
            "The last change in the project file was not written whole. The app opened the file without it."
        )
    );
    std::fs::write(&path, &torn).must("a torn file");
    let store = FileShelf::default().open(&path).must("the file opens");
    let cut = usize::try_from(memory.stats().file_bytes).must("a small file");
    let kept = format!("{}.cut-at-{cut}", path.display());
    assert_eq!(
        store.repaired().as_deref(),
        Some(
            format!(
                "The last change in the project file was not written whole. The app opened the file without it and kept its bytes in {kept}."
            )
            .as_str()
        )
    );
    assert!(std::fs::metadata(&kept).is_ok());
}

#[test]
fn the_zeros_of_a_cut_change_are_told_from_other_damage() {
    let directory = folder();
    let (_, short, bytes) = two_versions(&directory);
    for zeros in [16, 17, 100] {
        let mut torn = bytes.clone();
        let len = torn.len();
        torn[len - zeros..].fill(0);
        assert_eq!(versions_of(&torn).must("the file opens"), 1, "{zeros}");
    }
    let mut short_of_zeros = bytes.clone();
    let len = short_of_zeros.len();
    short_of_zeros[len - 15..].fill(0);
    short_of_zeros[len - 16] ^= 0xff;
    assert!(matches!(
        versions_of(&short_of_zeros),
        Err(StoreError::Damaged(_))
    ));
    let mut flipped = bytes.clone();
    flipped[len - 40] ^= 1;
    assert!(matches!(versions_of(&flipped), Err(StoreError::Damaged(_))));
    assert_eq!(versions_of(&bytes[..short]).must("version 1 opens"), 1);
}

#[test]
fn a_tail_that_is_no_record_is_cut_when_it_is_short_or_zero_and_damage_otherwise() {
    let directory = folder();
    let (_, short, bytes) = two_versions(&directory);
    let first = &bytes[..short];
    let with = |tail: &[u8]| [first, tail].concat();
    assert_eq!(versions_of(&with(&[7; 24])).must("a short tail"), 1);
    assert_eq!(versions_of(&with(&[0; 25])).must("a zero head"), 1);
    assert_eq!(versions_of(&with(&[0; 600])).must("a zero tail"), 1);
    assert!(matches!(
        versions_of(&with(&[7; 25])),
        Err(StoreError::Damaged(_))
    ));
    let mut late = vec![0; 1024 * 1024 + 100];
    assert_eq!(versions_of(&with(&late)).must("a long zero tail"), 1);
    late.push(7);
    assert!(matches!(
        versions_of(&with(&late)),
        Err(StoreError::Damaged(_))
    ));
}

#[cfg(unix)]
#[test]
fn an_open_follows_a_file_that_took_the_place_of_its_own() {
    let directory = folder();
    let (path, _, _) = two_versions(&directory);
    let mut disk = FileDisk::open(&path).must("the file opens");
    let before = disk.size();
    let newer = directory.path().join("newer.oxs");
    let mut store = FileShelf::default().create(&newer).must("a new project");
    for round in 0..6 {
        store
            .commit(&image(&format!("round {round}")), &version("more"))
            .must("a commit");
    }
    drop(store);
    std::fs::rename(&newer, &path).must("a file in its place");
    let now = std::fs::metadata(&path).must("the file").len();
    assert_ne!(before, now);
    disk.lock().must("the lock follows the path");
    assert_eq!(disk.size(), now);
    let store = FileStore::open(Box::new(disk), Limits::default()).must("the project opens");
    assert_eq!(store.versions().len(), 6);
}

#[cfg(unix)]
#[test]
fn a_file_that_went_away_before_the_lock_is_named() {
    let directory = folder();
    let (path, _, _) = two_versions(&directory);
    let mut disk = FileDisk::open(&path).must("the file opens");
    std::fs::remove_file(&path).must("the file goes");
    let Err(StoreError::Io(said)) = disk.lock() else {
        panic!("the lock went through")
    };
    assert!(said.contains("is not there"), "{said}");
}

#[test]
fn an_unfinished_compaction_is_removed_when_a_project_opens() {
    let directory = folder();
    let (path, _, _) = two_versions(&directory);
    let left = directory.path().join("small.oxs.compact");
    std::fs::write(&left, b"half a file").must("a leftover");
    let store = FileShelf::default().open(&path).must("the project opens");
    assert_eq!(store.versions().len(), 2);
    assert!(!left.exists());
}

struct Inner {
    bytes: Vec<u8>,
    cut_append: bool,
    refuse_truncates: u32,
}

/// A disk whose next write lands in part, and whose truncates can be refused.
#[derive(Clone)]
struct Flaky(Arc<Mutex<Inner>>);

impl Flaky {
    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().must("the disk")
    }
}

fn refused() -> StoreError {
    StoreError::Io("The disk refuses.".into())
}

impl Disk for Flaky {
    fn size(&self) -> u64 {
        self.inner().bytes.len() as u64
    }

    fn read_at(&mut self, at: u64, bytes: &mut [u8]) -> Result<(), StoreError> {
        let inner = self.inner();
        let start = usize::try_from(at).must("a small file");
        bytes.copy_from_slice(
            inner
                .bytes
                .get(start..start + bytes.len())
                .must("bytes there"),
        );
        Ok(())
    }

    fn append(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        let mut inner = self.inner();
        if inner.cut_append {
            inner.cut_append = false;
            inner.bytes.extend_from_slice(&bytes[..bytes.len() / 2]);
            return Err(refused());
        }
        inner.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn sync(&mut self) -> Result<(), StoreError> {
        Ok(())
    }

    fn truncate(&mut self, len: u64) -> Result<(), StoreError> {
        let mut inner = self.inner();
        if inner.refuse_truncates > 0 {
            inner.refuse_truncates -= 1;
            return Err(refused());
        }
        inner
            .bytes
            .truncate(usize::try_from(len).must("a small file"));
        Ok(())
    }

    fn replace(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        bytes.clone_into(&mut self.inner().bytes);
        Ok(())
    }

    fn lock(&mut self) -> Result<(), StoreError> {
        Ok(())
    }
}

#[test]
fn a_store_that_could_not_cut_a_failed_write_cuts_it_when_it_ends() {
    let disk = Flaky(Arc::new(Mutex::new(Inner {
        bytes: Vec::new(),
        cut_append: false,
        refuse_truncates: 0,
    })));
    let mut store =
        FileStore::create(Box::new(disk.clone()), Limits::default()).must("a new project");
    store
        .commit(&image("one"), &version("first"))
        .must("a commit");
    let whole = disk.inner().bytes.clone();
    {
        let mut inner = disk.inner();
        inner.cut_append = true;
        inner.refuse_truncates = 1;
    }
    assert!(store.commit(&image("two"), &version("second")).is_err());
    assert!(disk.inner().bytes.len() > whole.len());
    drop(store);
    assert_eq!(disk.inner().bytes, whole);
}

#[test]
fn a_store_that_could_not_cut_a_failed_write_cuts_it_before_the_next_one() {
    let disk = Flaky(Arc::new(Mutex::new(Inner {
        bytes: Vec::new(),
        cut_append: false,
        refuse_truncates: 0,
    })));
    let mut store =
        FileStore::create(Box::new(disk.clone()), Limits::default()).must("a new project");
    store
        .commit(&image("one"), &version("first"))
        .must("a commit");
    {
        let mut inner = disk.inner();
        inner.cut_append = true;
        inner.refuse_truncates = 3;
    }
    assert!(store.commit(&image("two"), &version("second")).is_err());
    let Err(StoreError::Io(said)) = store.commit(&image("two"), &version("second")) else {
        panic!("the write went through")
    };
    assert!(
        said.starts_with("The project file cannot be written now."),
        "{said}"
    );
    assert_eq!(store.head(), Some(VersionId(1)));
    disk.inner().refuse_truncates = 0;
    store
        .commit(&image("two"), &version("second"))
        .must("a commit after the repair");
    drop(store);
    let bytes = disk.inner().bytes.clone();
    assert_eq!(versions_of(&bytes).must("the file opens"), 2);
}

#[test]
fn a_file_that_cannot_be_made_or_opened_is_named() {
    let directory = folder();
    let (path, _, _) = two_versions(&directory);
    let said = |error: Option<StoreError>| match error {
        Some(StoreError::Io(said)) => said,
        other => panic!("not a message of the disk: {other:?}"),
    };
    let there = FileDisk::create(&path).err();
    let named = path.display().to_string();
    assert_eq!(there, Some(StoreError::Exists(named.clone())));
    let there = there.map(|e| e.to_string());
    assert_eq!(there, Some(format!("{named} is already there.")));
    let nowhere = directory.path().join("missing").join("a.oxs");
    let made = said(FileDisk::create(&nowhere).err());
    assert!(
        made.starts_with("Could not make the project file"),
        "{made}"
    );
    let gone = said(FileDisk::open(&directory.path().join("gone.oxs")).err());
    assert!(gone.ends_with("gone.oxs is not there."), "{gone}");
    let opened = said(FileDisk::open(directory.path()).err());
    // Windows refuses to open a folder as it refuses a file of another person.
    let wanted = if cfg!(windows) {
        "cannot be written. Check that you may change it."
    } else {
        "Could not open the project file"
    };
    assert!(opened.contains(wanted), "{opened}");
}

#[test]
fn a_cut_change_takes_the_next_free_name_and_stops_when_there_is_none() {
    let directory = folder();
    let (path, _, bytes) = two_versions(&directory);
    let mut torn = bytes.clone();
    let len = torn.len();
    torn[len - 40..].fill(0);
    let cut =
        usize::try_from(read_bytes(&torn).must("it opens").stats().file_bytes).must("a small file");
    let name = |suffix: String| {
        directory
            .path()
            .join(format!("small.oxs.cut-at-{cut}{suffix}"))
    };
    let taken: Vec<PathBuf> = std::iter::once(name(String::new()))
        .chain((1..64).map(|attempt| name(format!("-{attempt}"))))
        .collect();
    for taken in &taken[..63] {
        std::fs::write(taken, b"mine").must("a file that was there");
    }
    std::fs::write(&path, &torn).must("a torn file");
    let store = FileShelf::default().open(&path).must("the project opens");
    assert!(store.repaired().must("it says").ends_with("-63."));
    assert!(torn.ends_with(&std::fs::read(&taken[63]).must("the cut")));
    drop(store);
    std::fs::write(&path, &torn).must("a torn file again");
    let Err(StoreError::Io(said)) = FileShelf::default().open(&path).map(|_| ()) else {
        panic!("the open went on")
    };
    assert!(said.contains("64 files named small.oxs.cut-at-"), "{said}");
    assert!(said.contains("Move them out of the folder"), "{said}");
    assert_eq!(std::fs::read(&path).must("the file"), torn);
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_looked_up_before_the_lock_is_not_called_missing() {
    use std::os::unix::fs::PermissionsExt;
    let directory = folder();
    let (path, _, _) = two_versions(&directory);
    let mut disk = FileDisk::open(&path).must("the file opens");
    let closed = std::fs::Permissions::from_mode(0o600);
    std::fs::set_permissions(directory.path(), closed).must("a folder that cannot be searched");
    let refused = disk.lock();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o755))
        .must("the folder back");
    let Err(StoreError::Io(said)) = refused else {
        panic!("the lock went through: {refused:?}")
    };
    assert!(
        said.starts_with("Could not read the project file"),
        "{said}"
    );
}

#[test]
fn an_unfinished_compaction_that_cannot_be_removed_stops_the_open() {
    let directory = folder();
    let (path, _, _) = two_versions(&directory);
    let left = directory.path().join("small.oxs.compact");
    std::fs::create_dir(&left).must("a folder in the way");
    std::fs::write(left.join("inside"), b"x").must("a file inside");
    let Err(StoreError::Io(said)) = FileShelf::default().open(&path).map(|_| ()) else {
        panic!("the open went on")
    };
    assert!(
        said.starts_with("Could not remove an unfinished compaction"),
        "{said}"
    );
}
