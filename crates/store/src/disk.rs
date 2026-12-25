use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::StoreError;

/// Windows can hold the lock of a program for a moment after it ended.
const LOCK_ATTEMPTS: u32 = 20;
const LOCK_RETRY: Duration = Duration::from_millis(50);

/// The file under a store, so that a simulated disk can stand in.
pub trait Disk: Send {
    fn size(&self) -> u64;
    fn read_at(&mut self, at: u64, bytes: &mut [u8]) -> Result<(), StoreError>;
    fn append(&mut self, bytes: &[u8]) -> Result<(), StoreError>;
    /// Makes every byte so far durable.
    fn sync(&mut self) -> Result<(), StoreError>;
    fn truncate(&mut self, len: u64) -> Result<(), StoreError>;
    /// Puts `bytes` in place of the whole file at once, durably.
    fn replace(&mut self, bytes: &[u8]) -> Result<(), StoreError>;
    /// Keeps other processes out, or fails with [`StoreError::Locked`]. A lock that this disk
    /// holds already stays: Windows refuses a second one, also to its holder.
    fn lock(&mut self) -> Result<(), StoreError>;
}

/// A project file on the file system.
#[derive(Debug)]
pub struct FileDisk {
    file: File,
    path: PathBuf,
    len: u64,
    locked: bool,
}

impl FileDisk {
    /// # Errors
    ///
    /// [`StoreError::Io`] when the file is there already or cannot be made.
    pub fn create(path: &Path) -> Result<FileDisk, StoreError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|error| match error.kind() {
                ErrorKind::AlreadyExists => {
                    StoreError::Io(format!("{} is already there.", path.display()))
                }
                _ => io_error("Could not make the project file", &error),
            })?;
        sync_directory(path)?;
        Ok(FileDisk {
            file,
            path: path.to_path_buf(),
            len: 0,
            locked: false,
        })
    }

    /// # Errors
    ///
    /// [`StoreError::Io`] when the file is not there or cannot be written.
    pub fn open(path: &Path) -> Result<FileDisk, StoreError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|error| match error.kind() {
                ErrorKind::NotFound => StoreError::Io(format!("{} is not there.", path.display())),
                ErrorKind::PermissionDenied => StoreError::Io(format!(
                    "{} cannot be written. Check that you may change it.",
                    path.display()
                )),
                _ => io_error("Could not open the project file", &error),
            })?;
        let len = file
            .metadata()
            .map_err(|error| io_error("Could not read the project file", &error))?
            .len();
        Ok(FileDisk {
            file,
            path: path.to_path_buf(),
            len,
            locked: false,
        })
    }

    fn temporary_path(&self) -> PathBuf {
        let mut name = self.path.file_name().unwrap_or_default().to_os_string();
        name.push(".compact");
        self.path.with_file_name(name)
    }

    fn write_temporary(&self, bytes: &[u8]) -> Result<File, StoreError> {
        let failed = |error: std::io::Error| io_error("Could not compact the project file", &error);
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(self.temporary_path())
            .map_err(failed)?;
        lock(&file)?;
        file.write_all(bytes).map_err(failed)?;
        file.sync_all().map_err(failed)?;
        Ok(file)
    }
}

impl Disk for FileDisk {
    fn size(&self) -> u64 {
        self.len
    }

    fn read_at(&mut self, at: u64, bytes: &mut [u8]) -> Result<(), StoreError> {
        let failed = |error: std::io::Error| io_error("Could not read the project file", &error);
        self.file.seek(SeekFrom::Start(at)).map_err(failed)?;
        self.file.read_exact(bytes).map_err(failed)
    }

    fn append(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        let failed = |error: std::io::Error| io_error("Could not write the project file", &error);
        self.file.seek(SeekFrom::Start(self.len)).map_err(failed)?;
        self.file.write_all(bytes).map_err(failed)?;
        self.len += u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        Ok(())
    }

    fn sync(&mut self) -> Result<(), StoreError> {
        self.file
            .sync_data()
            .map_err(|error| io_error("Could not write the project file", &error))
    }

    fn truncate(&mut self, len: u64) -> Result<(), StoreError> {
        self.file
            .set_len(len)
            .map_err(|error| io_error("Could not write the project file", &error))?;
        self.len = len;
        Ok(())
    }

    fn replace(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        let file = self.write_temporary(bytes)?;
        std::fs::rename(self.temporary_path(), &self.path)
            .map_err(|error| io_error("Could not compact the project file", &error))?;
        sync_directory(&self.path)?;
        self.file = file;
        self.locked = true;
        self.len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        Ok(())
    }

    fn lock(&mut self) -> Result<(), StoreError> {
        if self.locked {
            return Ok(());
        }
        lock(&self.file)?;
        self.locked = true;
        match std::fs::remove_file(self.temporary_path()) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(io_error(
                "Could not remove an unfinished compaction",
                &error,
            )),
            _ => Ok(()),
        }
    }
}

/// A project file in memory, such as one that a fuzzer made.
#[derive(Debug, Clone, Default)]
pub struct MemoryDisk {
    bytes: Vec<u8>,
}

impl MemoryDisk {
    #[must_use]
    pub fn new(bytes: Vec<u8>) -> MemoryDisk {
        MemoryDisk { bytes }
    }
}

impl Disk for MemoryDisk {
    fn size(&self) -> u64 {
        u64::try_from(self.bytes.len()).unwrap_or(u64::MAX)
    }

    fn read_at(&mut self, at: u64, bytes: &mut [u8]) -> Result<(), StoreError> {
        let start = usize::try_from(at).map_err(|_| short())?;
        let end = start.checked_add(bytes.len()).ok_or_else(short)?;
        bytes.copy_from_slice(self.bytes.get(start..end).ok_or_else(short)?);
        Ok(())
    }

    fn append(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn sync(&mut self) -> Result<(), StoreError> {
        Ok(())
    }

    fn truncate(&mut self, len: u64) -> Result<(), StoreError> {
        self.bytes
            .truncate(usize::try_from(len).unwrap_or(usize::MAX));
        Ok(())
    }

    fn replace(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        bytes.clone_into(&mut self.bytes);
        Ok(())
    }

    fn lock(&mut self) -> Result<(), StoreError> {
        Ok(())
    }
}

fn short() -> StoreError {
    StoreError::Io("The project file ends too soon.".to_string())
}

fn lock(file: &File) -> Result<(), StoreError> {
    for attempt in 0..LOCK_ATTEMPTS {
        if attempt > 0 {
            std::thread::sleep(LOCK_RETRY);
        }
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(error)) => {
                return Err(io_error("Could not lock the project file", &error));
            }
        }
    }
    Err(StoreError::Locked)
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> Result<(), StoreError> {
    let directory = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    File::open(directory)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| io_error("Could not write the folder of the project file", &error))
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> Result<(), StoreError> {
    Ok(())
}

fn io_error(what: &str, error: &std::io::Error) -> StoreError {
    StoreError::Io(format!("{what}: {error}."))
}
