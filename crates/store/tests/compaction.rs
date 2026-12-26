//! What a compaction does over a disk that damages the file while the store has it open.

mod common;

use std::sync::{Arc, Mutex};

use common::Must;
use oxabl_schema_api::Origin;
use oxabl_schema_image::Image;
use oxabl_schema_store::{Disk, FileStore, Limits, NewVersion, Store, StoreError, read_bytes};

#[derive(Default)]
struct Inner {
    bytes: Vec<u8>,
    replaced: usize,
    /// The next whole-file write loses its last bytes and says that it went well.
    cuts_replace: bool,
}

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Inner>>);

impl Shared {
    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().must("the disk")
    }
}

impl Disk for Shared {
    fn size(&self) -> u64 {
        self.inner().bytes.len() as u64
    }

    fn read_at(&mut self, at: u64, bytes: &mut [u8]) -> Result<(), StoreError> {
        let start = usize::try_from(at).must("a small file");
        let inner = self.inner();
        let there = inner.bytes.get(start..start + bytes.len());
        bytes.copy_from_slice(there.ok_or_else(|| StoreError::Io("no such bytes".into()))?);
        Ok(())
    }

    fn append(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        self.inner().bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn sync(&mut self) -> Result<(), StoreError> {
        Ok(())
    }

    fn truncate(&mut self, len: u64) -> Result<(), StoreError> {
        let len = usize::try_from(len).must("a small file");
        self.inner().bytes.truncate(len);
        Ok(())
    }

    fn replace(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        let mut inner = self.inner();
        inner.replaced += 1;
        let cut = if inner.cuts_replace { 8 } else { 0 };
        inner.bytes = bytes[..bytes.len() - cut].to_vec();
        Ok(())
    }

    fn lock(&mut self) -> Result<(), StoreError> {
        Ok(())
    }
}

fn image(label: &str) -> Image {
    let text = format!("ADD TABLE \"t\"\n  LABEL \"{label}\"\n\n");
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

/// A project of one version that compacts as soon as half of it is garbage, and its length.
fn project(disk: &Shared) -> (FileStore, usize) {
    let limits = Limits {
        garbage_bytes: 1,
        ..Limits::default()
    };
    let mut store = FileStore::create(Box::new(disk.clone()), limits).must("a new project");
    store
        .commit(&image("one"), &version("first"))
        .must("a commit");
    let whole = disk.inner().bytes.len();
    (store, whole)
}

fn save_drafts(store: &mut FileStore) -> Result<(), StoreError> {
    (0..20).try_for_each(|round| store.save_draft(Some(&image(&format!("draft {round}")))))
}

#[test]
fn a_file_that_was_damaged_while_it_was_open_is_not_compacted() {
    let sound = Shared::default();
    let (mut store, whole) = project(&sound);
    save_drafts(&mut store).must("the drafts");
    assert!(sound.inner().replaced > 0, "a sound file is compacted");
    for at in [whole - 1, whole / 2] {
        let disk = Shared::default();
        let (mut store, _) = project(&disk);
        disk.inner().bytes[at] ^= 1;
        save_drafts(&mut store).ok();
        assert_eq!(disk.inner().replaced, 0, "byte {at}");
    }
}

#[test]
fn a_compaction_that_wrote_a_cut_file_stops_the_next_write() {
    let disk = Shared::default();
    let (mut store, _) = project(&disk);
    disk.inner().cuts_replace = true;
    let error = save_drafts(&mut store).err();
    let Some(StoreError::Io(said)) = error else {
        panic!("a write went over a cut file: {error:?}");
    };
    assert!(
        said.starts_with("The project file cannot be written now."),
        "{said}"
    );
    assert_eq!(disk.inner().replaced, 1);
    let bytes = disk.inner().bytes.clone();
    assert_eq!(
        read_bytes(&bytes).must("the file opens").versions().len(),
        1
    );
}
