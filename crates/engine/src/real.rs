use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use oxabl_schema_api::Connection;

use crate::{PathKind, Saved, World};

/// The most bytes of a file that the app reads.
pub const READ_BYTES_MAX: u64 = oxabl_schema_image::DF_BYTES_MAX as u64;

/// The file system, the clock and the person's configuration.
#[derive(Debug, Clone, Default)]
pub struct RealWorld {
    /// Where the connections file is. `None` for the configuration directory.
    pub connections_file: Option<PathBuf>,
}

impl RealWorld {
    #[must_use]
    pub fn new() -> RealWorld {
        RealWorld::default()
    }

    fn connections_path(&self) -> Result<PathBuf, String> {
        if let Some(path) = &self.connections_file {
            return Ok(path.clone());
        }
        let base = config_dir().ok_or("The configuration directory is not known.")?;
        Ok(base.join("oxabl-schema").join("connections.json"))
    }
}

fn config_dir() -> Option<PathBuf> {
    let from = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        return from("APPDATA");
    }
    from("XDG_CONFIG_HOME").or_else(|| from("HOME").map(|home| home.join(".config")))
}

fn io_text(path: &Path, error: &std::io::Error) -> String {
    format!("{}: {error}", path.display())
}

/// Refuses a path that names a project file, by its name or by its bytes, so
/// that an export cannot put a `.df` file in the place of a project.
fn refuse_project(path: &Path) -> Result<(), String> {
    let named = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("oxs"));
    let project = || format!("{} is a project file. Choose another file.", path.display());
    if named {
        return Err(project());
    }
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_text(path, &error)),
    }
    let mut start = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(16).read_to_end(&mut start))
        .map_err(|e| io_text(path, &e))?;
    if oxabl_schema_store::is_project(&start) {
        return Err(project());
    }
    Ok(())
}

/// Opens a file to read only when it is a regular file, so that a pipe or a
/// device cannot keep the engine waiting.
fn open_regular(path: &Path) -> Result<std::fs::File, String> {
    let not_a_file = || format!("{} is not a file.", path.display());
    let metadata = std::fs::metadata(path).map_err(|e| io_text(path, &e))?;
    if !metadata.is_file() {
        return Err(not_a_file());
    }
    let file = std::fs::File::open(path).map_err(|e| io_text(path, &e))?;
    let opened = file.metadata().map_err(|e| io_text(path, &e))?;
    if !opened.is_file() {
        return Err(not_a_file());
    }
    Ok(file)
}

/// How many temporary names a write tries beside its file.
const TEMPORARY_NAMES_MAX: u32 = 64;

static TEMPORARY_COUNT: AtomicU32 = AtomicU32::new(0);

/// Makes a new file beside `path` under a name of the app's own.
fn temporary_beside(path: &Path, private: bool) -> Result<(PathBuf, std::fs::File), String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    for _ in 0..TEMPORARY_NAMES_MAX {
        let count = TEMPORARY_COUNT.fetch_add(1, Ordering::Relaxed);
        let temporary =
            path.with_file_name(format!(".{name}.{}-{count}.oxs-tmp", std::process::id()));
        match options.open(&temporary) {
            Ok(file) => return Ok((temporary, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(io_text(&temporary, &error)),
        }
    }
    Err(format!(
        "Could not find a free name beside {}. Remove the .oxs-tmp files there and try again.",
        path.display()
    ))
}

/// Gives a new file the permissions of the file that it will replace. On
/// Windows only the read-only flag is copied: the access list of the old file
/// cannot be read without `unsafe`, and the new file takes the list of its folder.
fn same_permissions(path: &Path, file: &std::fs::File) -> std::io::Result<()> {
    match std::fs::metadata(path) {
        Ok(old) if old.is_file() => file.set_permissions(old.permissions()),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Writes a file beside `path`, then moves it over `path`.
fn write_whole(path: &Path, bytes: &[u8], private: bool) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| io_text(parent, &e))?;
    }
    let (temporary, mut file) = temporary_beside(path, private)?;
    let written = same_permissions(path, &file)
        .and_then(|()| file.write_all(bytes))
        .and_then(|()| file.sync_all())
        .map_err(|e| io_text(&temporary, &e));
    drop(file);
    let moved =
        written.and_then(|()| std::fs::rename(&temporary, path).map_err(|e| io_text(path, &e)));
    if moved.is_err() {
        std::fs::remove_file(&temporary).ok();
    }
    moved
}

impl World for RealWorld {
    fn now_ms(&self) -> i64 {
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    }

    fn author(&self) -> String {
        std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_default()
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, String> {
        let file = open_regular(path)?;
        let mut bytes = Vec::new();
        file.take(READ_BYTES_MAX + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| io_text(path, &e))?;
        if bytes.len() as u64 > READ_BYTES_MAX {
            return Err(format!("{} is too large.", path.display()));
        }
        Ok(bytes)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        refuse_project(path)?;
        write_whole(path, bytes, false)
    }

    fn kind(&self, path: &Path) -> Result<PathKind, String> {
        match std::fs::symlink_metadata(path) {
            Ok(found) if found.is_symlink() => Ok(PathKind::Link),
            Ok(found) if found.is_file() => Ok(PathKind::File),
            Ok(_) => Ok(PathKind::Other),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(PathKind::Missing),
            Err(error) => Err(io_text(path, &error)),
        }
    }

    fn remove(&self, path: &Path) -> Result<(), String> {
        std::fs::remove_file(path).map_err(|e| io_text(path, &e))
    }

    fn connections(&self) -> Result<Vec<Connection>, String> {
        Ok(self
            .saved()?
            .into_iter()
            .map(|saved| saved.connection)
            .collect())
    }

    fn save_connections(&self, connections: &[Connection]) -> Result<(), String> {
        let kept = self.saved()?;
        let saved: Vec<Saved> = connections
            .iter()
            .map(|connection| Saved {
                connection: connection.clone(),
                earlier_names: kept
                    .iter()
                    .find(|old| old.connection.name == connection.name)
                    .map(|old| old.earlier_names.clone())
                    .unwrap_or_default(),
            })
            .collect();
        self.keep_saved(&saved)
    }

    fn saved(&self) -> Result<Vec<Saved>, String> {
        let path = self.connections_path()?;
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(io_text(&path, &error)),
        };
        let broken = |error: serde_json::Error| format!("{} has an error: {error}", path.display());
        let values: Vec<serde_json::Value> = serde_json::from_slice(&bytes).map_err(broken)?;
        values
            .into_iter()
            .map(|value| unpack(value).map_err(broken))
            .collect()
    }

    fn keep_saved(&self, saved: &[Saved]) -> Result<(), String> {
        let path = self.connections_path()?;
        let values: Result<Vec<serde_json::Value>, serde_json::Error> =
            saved.iter().map(pack).collect();
        let text = serde_json::to_vec_pretty(&values.map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
        write_whole(&path, &text, true)
    }
}

/// The key of the earlier names inside the object of a connection, so that a
/// list from before the app kept them reads as it is.
const EARLIER_KEY: &str = "earlier_names";

fn unpack(mut value: serde_json::Value) -> Result<Saved, serde_json::Error> {
    let earlier = value
        .as_object_mut()
        .and_then(|object| object.remove(EARLIER_KEY));
    Ok(Saved {
        connection: serde_json::from_value(value)?,
        earlier_names: match earlier {
            Some(names) => serde_json::from_value(names)?,
            None => Vec::new(),
        },
    })
}

fn pack(saved: &Saved) -> Result<serde_json::Value, serde_json::Error> {
    let mut value = serde_json::to_value(&saved.connection)?;
    if let (false, Some(object)) = (saved.earlier_names.is_empty(), value.as_object_mut()) {
        object.insert(
            EARLIER_KEY.to_string(),
            serde_json::to_value(&saved.earlier_names)?,
        );
    }
    Ok(value)
}
