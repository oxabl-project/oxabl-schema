//! The ABL program that the runtime runs, and its file.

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

/// Writes the program into `directory` unless it is there already.
pub fn install(directory: &Path) -> Result<PathBuf, LinkError> {
    let text = text();
    let path = directory.join(file_name());
    if std::fs::read(&path).is_ok_and(|found| found == text.as_bytes()) {
        return Ok(path);
    }
    let failed = |error: std::io::Error| {
        LinkError::Start(format!(
            "The program file could not be written in {}: {}.",
            directory.display(),
            error.kind()
        ))
    };
    std::fs::create_dir_all(directory).map_err(failed)?;
    let partial = directory.join(format!("{}.{}.part", file_name(), std::process::id()));
    std::fs::write(&partial, text.as_bytes()).map_err(failed)?;
    std::fs::rename(&partial, &path).map_err(failed)?;
    Ok(path)
}
