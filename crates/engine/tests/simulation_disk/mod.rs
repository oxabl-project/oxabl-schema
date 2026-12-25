//! Project files on a simulated disk that fills up, fails to sync and fails
//! to compact, under the real store.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use oxabl_schema_store::{Disk, FileStore, Limits, Shelf, Store, StoreError};

use super::{Dice, FAULT_PER_MILLE, roll};

/// Small, so that the simulation compacts often.
const LIMITS: Limits = Limits {
    telemetry_samples: 16,
    telemetry_bytes: u64::MAX,
    garbage_bytes: 4 * 1024,
};

#[derive(Default)]
struct Platter {
    bytes: Vec<u8>,
    open: bool,
}

type Files = Arc<Mutex<HashMap<PathBuf, Arc<Mutex<Platter>>>>>;

fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Project files on a disk that fails at random.
#[derive(Clone)]
pub struct DiskShelf {
    files: Files,
    dice: Dice,
}

impl DiskShelf {
    pub fn new(dice: &Dice) -> DiskShelf {
        DiskShelf {
            files: Files::default(),
            dice: Arc::clone(dice),
        }
    }

    fn disk(&self, platter: &Arc<Mutex<Platter>>) -> Box<FaultyDisk> {
        Box::new(FaultyDisk {
            platter: Arc::clone(platter),
            dice: Arc::clone(&self.dice),
            locked: false,
        })
    }
}

impl Shelf for DiskShelf {
    fn create(&self, path: &Path) -> Result<Box<dyn Store>, StoreError> {
        let platter = Arc::new(Mutex::new(Platter::default()));
        {
            let mut files = hold(&self.files);
            if files.contains_key(path) {
                return Err(StoreError::Io(format!(
                    "{} is already there.",
                    path.display()
                )));
            }
            files.insert(path.to_path_buf(), Arc::clone(&platter));
        }
        match FileStore::create(self.disk(&platter), LIMITS) {
            Ok(store) => Ok(Box::new(store)),
            Err(error) => {
                hold(&self.files).remove(path);
                Err(error)
            }
        }
    }

    fn open(&self, path: &Path) -> Result<Box<dyn Store>, StoreError> {
        let platter = hold(&self.files).get(path).cloned();
        let Some(platter) = platter else {
            return Err(StoreError::Io(format!("{} is not there.", path.display())));
        };
        Ok(Box::new(FileStore::open(self.disk(&platter), LIMITS)?))
    }

    fn discard(&self, path: &Path, store: Box<dyn Store>) -> Result<(), StoreError> {
        drop(store);
        hold(&self.files).remove(path);
        Ok(())
    }
}

struct FaultyDisk {
    platter: Arc<Mutex<Platter>>,
    dice: Dice,
    locked: bool,
}

impl Drop for FaultyDisk {
    fn drop(&mut self) {
        if self.locked {
            hold(&self.platter).open = false;
        }
    }
}

impl FaultyDisk {
    fn fails(&self) -> bool {
        roll(&self.dice, FAULT_PER_MILLE)
    }
}

fn full() -> StoreError {
    StoreError::Io("The disk is full.".into())
}

impl Disk for FaultyDisk {
    fn size(&self) -> u64 {
        hold(&self.platter).bytes.len() as u64
    }

    fn read_at(&mut self, at: u64, bytes: &mut [u8]) -> Result<(), StoreError> {
        let platter = hold(&self.platter);
        let start = usize::try_from(at).unwrap_or(usize::MAX);
        let part = start
            .checked_add(bytes.len())
            .and_then(|end| platter.bytes.get(start..end));
        let Some(part) = part else {
            return Err(StoreError::Io("The file ends too soon.".into()));
        };
        bytes.copy_from_slice(part);
        Ok(())
    }

    /// A full disk takes a part of the bytes, then fails.
    fn append(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        if self.fails() {
            let half = bytes.len() / 2;
            hold(&self.platter).bytes.extend_from_slice(&bytes[..half]);
            return Err(full());
        }
        hold(&self.platter).bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn sync(&mut self) -> Result<(), StoreError> {
        if self.fails() {
            return Err(StoreError::Io("The disk did not keep the bytes.".into()));
        }
        Ok(())
    }

    /// A cut needs no room, so it does not fail here.
    fn truncate(&mut self, len: u64) -> Result<(), StoreError> {
        let len = usize::try_from(len).unwrap_or(usize::MAX);
        hold(&self.platter).bytes.truncate(len);
        Ok(())
    }

    /// Fails before or after the new file takes the place of the old one.
    fn replace(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        if self.fails() {
            if roll(&self.dice, 500) {
                bytes.clone_into(&mut hold(&self.platter).bytes);
            }
            return Err(full());
        }
        bytes.clone_into(&mut hold(&self.platter).bytes);
        Ok(())
    }

    fn lock(&mut self) -> Result<(), StoreError> {
        if self.locked {
            return Ok(());
        }
        let mut platter = hold(&self.platter);
        if platter.open {
            return Err(StoreError::Locked);
        }
        platter.open = true;
        self.locked = true;
        Ok(())
    }
}
