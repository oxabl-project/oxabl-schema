use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use oxabl_schema_api::Connection;

use crate::World;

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

/// Writes a file beside `path`, then moves it over `path`.
fn write_whole(path: &Path, bytes: &[u8], private: bool) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| io_text(parent, &e))?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    let temporary = PathBuf::from(temporary);
    match std::fs::remove_file(&temporary) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(io_text(&temporary, &error));
        }
        _ => {}
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut file = options
        .open(&temporary)
        .map_err(|e| io_text(&temporary, &e))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| io_text(&temporary, &e))?;
    drop(file);
    std::fs::rename(&temporary, path).map_err(|e| io_text(path, &e))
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

    fn connections(&self) -> Result<Vec<Connection>, String> {
        let path = self.connections_path()?;
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| format!("{} has an error: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(io_text(&path, &error)),
        }
    }

    fn save_connections(&self, connections: &[Connection]) -> Result<(), String> {
        let path = self.connections_path()?;
        let text = serde_json::to_vec_pretty(connections).map_err(|error| error.to_string())?;
        write_whole(&path, &text, true)
    }
}
