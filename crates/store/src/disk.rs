use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::StoreError;
use crate::scan::MAGIC;

/// Windows can hold a file of a program for a moment after it ended.
const LOCK_ATTEMPTS: u32 = 20;
const LOCK_RETRY: Duration = Duration::from_millis(50);
/// How often an open follows the path to a file that took the place of the one it locked.
const REOPEN_ATTEMPTS: u32 = 8;
/// How many names the copy of a damaged file tries beside the project file.
const ASIDE_NAMES_MAX: u32 = 64;
const COPY_CHUNK_BYTES: usize = 1024 * 1024;

/// On Windows the open is the lock: other programs may read the file, and may
/// not write it. A lock of a range would keep a backup from reading it.
#[cfg(windows)]
const SHARE_READ_AND_DELETE: u32 = 0x1 | 0x4;
#[cfg(windows)]
const ERROR_SHARING_VIOLATION: i32 = 32;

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
    /// Copies the whole file, which is to be cut at `at`, into a file beside it,
    /// and names the copy. A disk that has no place beside it keeps nothing.
    fn set_aside(&mut self, at: u64) -> Result<Option<String>, StoreError> {
        let _ = at;
        Ok(None)
    }
    /// Keeps other processes from writing, or fails with [`StoreError::Locked`].
    /// They may still read. A lock that this disk holds already stays.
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
    /// [`StoreError::Exists`] when the file is there already, and [`StoreError::Io`] when it
    /// cannot be made.
    pub fn create(path: &Path) -> Result<FileDisk, StoreError> {
        let mut options = options();
        options.create_new(true);
        let file = open_shared(&options, path).map_err(|error| match error {
            Opened::Io(error) if error.kind() == ErrorKind::AlreadyExists => {
                StoreError::Exists(path.display().to_string())
            }
            Opened::Io(error) => io_error("Could not make the project file", &error),
            Opened::Locked => StoreError::Locked,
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
    /// [`StoreError::Io`] when the file is not there or cannot be written, and
    /// [`StoreError::Locked`] when another program on Windows has it open.
    pub fn open(path: &Path) -> Result<FileDisk, StoreError> {
        let path = &behind_links(path);
        let file = open_shared(&options(), path).map_err(|error| match error {
            Opened::Io(error) if error.kind() == ErrorKind::NotFound => {
                StoreError::Io(format!("{} is not there.", path.display()))
            }
            Opened::Io(error) if error.kind() == ErrorKind::PermissionDenied => {
                StoreError::Io(format!(
                    "{} cannot be written. Check that you may change it.",
                    path.display()
                ))
            }
            Opened::Io(error) => io_error("Could not open the project file", &error),
            Opened::Locked => StoreError::Locked,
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

    /// Writes a new file beside this one, with the permissions of this one.
    fn write_temporary(&self, bytes: &[u8]) -> Result<File, StoreError> {
        let failed = |error: std::io::Error| io_error("Could not compact the project file", &error);
        let permissions = self.file.metadata().map_err(failed)?.permissions();
        let path = self.temporary_path();
        let mut options = options();
        options.create_new(true);
        let mut file = open_shared(&options, &path).map_err(|error| match error {
            Opened::Io(error) => failed(error),
            Opened::Locked => StoreError::Locked,
        })?;
        let written = file
            .set_permissions(permissions)
            .map_err(failed)
            .and_then(|()| lock(&file))
            .and_then(|()| file.write_all(bytes).map_err(failed))
            .and_then(|()| file.sync_all().map_err(failed));
        if let Err(error) = written {
            drop(file);
            std::fs::remove_file(&path).ok();
            return Err(error);
        }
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
        if let Err(error) = std::fs::rename(self.temporary_path(), &self.path) {
            drop(file);
            std::fs::remove_file(self.temporary_path()).ok();
            return Err(io_error("Could not compact the project file", &error));
        }
        self.file = file;
        self.locked = true;
        self.len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        sync_directory(&self.path)
    }

    fn set_aside(&mut self, at: u64) -> Result<Option<String>, StoreError> {
        let (path, mut file) = self.new_aside(at)?;
        let copied = self
            .copy_to(&mut file)
            .and_then(|()| file.sync_all().map_err(|error| not_kept(&error)));
        if let Err(error) = copied {
            drop(file);
            std::fs::remove_file(&path).ok();
            return Err(error);
        }
        sync_directory(&path)?;
        Ok(Some(path.display().to_string()))
    }

    fn lock(&mut self) -> Result<(), StoreError> {
        if self.locked {
            return Ok(());
        }
        for _ in 0..REOPEN_ATTEMPTS {
            lock(&self.file)?;
            if self.names_file()? {
                self.locked = true;
                self.len = self
                    .file
                    .metadata()
                    .map_err(|error| io_error("Could not read the project file", &error))?
                    .len();
                return self.remove_temporary();
            }
            let again = FileDisk::open(&self.path)?;
            self.file = again.file;
        }
        Err(StoreError::Locked)
    }
}

impl FileDisk {
    fn copy_to(&mut self, copy: &mut File) -> Result<(), StoreError> {
        let permissions = self
            .file
            .metadata()
            .map_err(|error| not_kept(&error))?
            .permissions();
        copy.set_permissions(permissions)
            .map_err(|error| not_kept(&error))?;
        let mut at = 0;
        let mut chunk = vec![0; COPY_CHUNK_BYTES];
        while at < self.len {
            let bytes = (self.len - at).min(COPY_CHUNK_BYTES as u64);
            chunk.truncate(usize::try_from(bytes).unwrap_or(COPY_CHUNK_BYTES));
            self.read_at(at, &mut chunk)?;
            copy.write_all(&chunk).map_err(|error| not_kept(&error))?;
            at += bytes;
        }
        Ok(())
    }

    /// Makes a file beside this one under a name that no file has yet.
    fn new_aside(&self, at: u64) -> Result<(PathBuf, File), StoreError> {
        for attempt in 0..ASIDE_NAMES_MAX {
            let mut name = self.path.file_name().unwrap_or_default().to_os_string();
            name.push(format!(".cut-at-{at}"));
            if attempt > 0 {
                name.push(format!("-{attempt}"));
            }
            let path = self.path.with_file_name(name);
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => return Ok((path, file)),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(not_kept(&error)),
            }
        }
        Err(StoreError::Io(format!(
            "The project file is damaged, and the app could not keep a copy of it: {ASIDE_NAMES_MAX} files named {}.cut-at-{at} are there already. Move them out of the folder, then open the project again. The project file was not changed.",
            self.path.file_name().unwrap_or_default().to_string_lossy()
        )))
    }

    /// Whether the path still names the file that this disk holds: another
    /// program may have put a new file in its place before the lock.
    #[cfg(unix)]
    fn names_file(&self) -> Result<bool, StoreError> {
        use std::os::unix::fs::MetadataExt;
        let failed = |error: std::io::Error| io_error("Could not read the project file", &error);
        let held = self.file.metadata().map_err(failed)?;
        match std::fs::metadata(&self.path) {
            Ok(named) => Ok(named.dev() == held.dev() && named.ino() == held.ino()),
            Err(error) if error.kind() == ErrorKind::NotFound => Err(StoreError::Io(format!(
                "{} is not there.",
                self.path.display()
            ))),
            Err(error) => Err(failed(error)),
        }
    }

    /// No other program can open the file for writing while this disk has it
    /// open, so none can have put a new one in its place.
    #[cfg(not(unix))]
    fn names_file(&self) -> Result<bool, StoreError> {
        Ok(true)
    }

    /// Removes what a compaction that did not end left. A file of another program with that name
    /// stays, and the project is not compacted.
    fn remove_temporary(&self) -> Result<(), StoreError> {
        let path = self.temporary_path();
        if !is_unfinished(&path) {
            return Ok(());
        }
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(io_error(
                "Could not remove an unfinished compaction",
                &error,
            )),
            _ => Ok(()),
        }
    }
}

/// Whether a file starts as a project does, or holds nothing: its first bytes are zeros or are
/// not there when a crash came before they reached the disk.
fn is_unfinished(path: &Path) -> bool {
    let is_file = std::fs::symlink_metadata(path).is_ok_and(|found| found.is_file());
    let mut start = Vec::new();
    let read = is_file
        && File::open(path)
            .and_then(|file| file.take(MAGIC.len() as u64).read_to_end(&mut start))
            .is_ok();
    read && (MAGIC.starts_with(&start) || start.iter().all(|byte| *byte == 0))
}

/// The file that a path names through symbolic links, so that what replaces the file and what
/// stands beside it are where the file is.
fn behind_links(path: &Path) -> PathBuf {
    let link = std::fs::symlink_metadata(path).is_ok_and(|found| found.is_symlink());
    let real = if link { path.canonicalize().ok() } else { None };
    real.unwrap_or_else(|| path.to_path_buf())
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

fn options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(SHARE_READ_AND_DELETE);
    }
    options
}

enum Opened {
    Io(std::io::Error),
    Locked,
}

/// Opens a file, and waits a moment for another program on Windows to let it go.
fn open_shared(options: &OpenOptions, path: &Path) -> Result<File, Opened> {
    for attempt in 0..LOCK_ATTEMPTS {
        if attempt > 0 {
            std::thread::sleep(LOCK_RETRY);
        }
        match options.open(path) {
            Ok(file) => return Ok(file),
            Err(error) if shared_elsewhere(&error) => {}
            Err(error) => return Err(Opened::Io(error)),
        }
    }
    Err(Opened::Locked)
}

#[cfg(windows)]
fn shared_elsewhere(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(ERROR_SHARING_VIOLATION)
}

#[cfg(not(windows))]
fn shared_elsewhere(_error: &std::io::Error) -> bool {
    false
}

#[cfg(not(windows))]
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

#[cfg(windows)]
fn lock(_file: &File) -> Result<(), StoreError> {
    Ok(())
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

fn not_kept(error: &std::io::Error) -> StoreError {
    StoreError::Io(format!(
        "The project file is damaged, and the app could not keep a copy beside it: {error}. Free some disk space, or allow new files in the folder, then open the project again. The project file was not changed."
    ))
}

fn io_error(what: &str, error: &std::io::Error) -> StoreError {
    StoreError::Io(format!("{what}: {error}."))
}
