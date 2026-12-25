//! The ABL program that the runtime runs, and its file.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::LinkError;

const PARTS: [&str; 9] = [
    include_str!("agent/head.p"),
    include_str!("agent/facts.p"),
    include_str!("agent/rows.p"),
    include_str!("agent/search.p"),
    include_str!("agent/measure.p"),
    include_str!("agent/change.p"),
    include_str!("agent/scratch.p"),
    include_str!("agent/storage.p"),
    include_str!("agent/main.p"),
];

/// The folder of the app below the folder of the person.
const FOLDER: &str = "oxabl-schema";

/// The whole program text.
#[must_use]
pub fn text() -> String {
    PARTS.join("\n")
}

fn digest(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// The name of the program file, which changes with its text.
#[must_use]
pub fn file_name() -> String {
    format!("oxs-agent-{:016x}.p", digest(&text()))
}

/// The name of the program file of one start, which nobody can guess.
#[must_use]
pub fn random_name(random: &str) -> String {
    format!("oxs-agent-{random}.p")
}

fn unusable(path: &Path, why: &str) -> LinkError {
    LinkError::Start(format!(
        "The app cannot use the folder {}: {why}.",
        path.display()
    ))
}

/// The folder of the person where the runtime works and reads its program:
/// no other user may write in it.
pub fn own_directory() -> Result<PathBuf, LinkError> {
    let base = base_directory()
        .ok_or_else(|| LinkError::Start("The app finds no folder of its own.".into()))?;
    let path = base.join(FOLDER);
    owned::create(&path)?;
    owned::check(&path)?;
    Ok(path)
}

#[cfg(unix)]
fn base_directory() -> Option<PathBuf> {
    let absolute = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    absolute("XDG_RUNTIME_DIR")
        .or_else(|| absolute("XDG_CACHE_HOME"))
        .or_else(|| absolute("HOME").map(|home| home.join(".cache")))
}

#[cfg(windows)]
fn base_directory() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

#[cfg(unix)]
mod owned {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::path::Path;

    use super::unusable;
    use crate::LinkError;

    pub fn create(path: &Path) -> Result<(), LinkError> {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .map_err(|error| unusable(path, &error.kind().to_string()))
    }

    /// A folder, not a link, of this user, that only this user reaches.
    pub fn check(path: &Path) -> Result<(), LinkError> {
        let found =
            std::fs::symlink_metadata(path).map_err(|e| unusable(path, &e.kind().to_string()))?;
        if !found.file_type().is_dir() {
            return Err(unusable(path, "it is not a folder"));
        }
        if found.uid() != rustix::process::geteuid().as_raw() {
            return Err(unusable(path, "it belongs to another user"));
        }
        if found.mode() & 0o077 != 0 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
                .map_err(|e| unusable(path, &e.kind().to_string()))?;
        }
        Ok(())
    }

    /// A folder that a person chose: no other user may write in it.
    pub fn chosen(path: &Path) -> Result<(), LinkError> {
        let Ok(found) = std::fs::symlink_metadata(path) else {
            return Ok(());
        };
        if found.uid() != rustix::process::geteuid().as_raw() || found.mode() & 0o002 != 0 {
            return Err(unusable(path, "other users can write in it"));
        }
        Ok(())
    }

    pub fn options() -> std::fs::OpenOptions {
        use std::os::unix::fs::OpenOptionsExt;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        options
    }
}

#[cfg(windows)]
mod owned {
    use std::path::Path;

    use super::unusable;
    use crate::LinkError;

    pub fn create(path: &Path) -> Result<(), LinkError> {
        std::fs::create_dir_all(path).map_err(|error| unusable(path, &error.kind().to_string()))
    }

    /// A folder, not a link, below the folder of this user.
    pub fn check(path: &Path) -> Result<(), LinkError> {
        let found =
            std::fs::symlink_metadata(path).map_err(|e| unusable(path, &e.kind().to_string()))?;
        if !found.file_type().is_dir() {
            return Err(unusable(path, "it is not a folder"));
        }
        Ok(())
    }

    pub fn chosen(_path: &Path) -> Result<(), LinkError> {
        Ok(())
    }

    pub fn options() -> std::fs::OpenOptions {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        options
    }
}

/// Refuses a folder that a person chose and that other users can write in.
pub fn check_chosen(path: &Path) -> Result<(), LinkError> {
    owned::chosen(path)
}

/// Writes the program into a new file `name` of `directory`, which must not
/// be there yet.
pub fn install(directory: &Path, name: &str) -> Result<PathBuf, LinkError> {
    let path = directory.join(name);
    let failed = |error: std::io::Error| {
        LinkError::Start(format!(
            "The program file could not be written in {}: {}.",
            directory.display(),
            error.kind()
        ))
    };
    let mut file = owned::options().open(&path).map_err(failed)?;
    let written = file
        .write_all(text().as_bytes())
        .and_then(|()| file.sync_all());
    if let Err(error) = written {
        drop(file);
        std::fs::remove_file(&path).ok();
        return Err(failed(error));
    }
    Ok(path)
}
