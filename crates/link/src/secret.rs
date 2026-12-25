//! A password of a runtime on this computer goes in a parameter file that
//! only this user reads, so that the list of processes does not show it.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::LinkError;

/// A parameter file, removed when it is dropped.
pub struct ParameterFile(PathBuf);

impl Drop for ParameterFile {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

fn local_runtime(argv: &[String]) -> bool {
    argv.first().is_some_and(|program| {
        Path::new(program)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| {
                ["_progres", "prowin", "prowin32"]
                    .iter()
                    .any(|name| stem.eq_ignore_ascii_case(name))
            })
    })
}

/// The value in double quotes, with `~` before a tilde, a quote or a
/// backslash, which is how OpenEdge reads a value of a parameter file.
fn quoted(value: &str) -> Option<String> {
    if value.contains(['\n', '\r']) {
        return None;
    }
    let escaped = value
        .replace('~', "~~")
        .replace('"', "~\"")
        .replace('\\', "~\\");
    Some(format!("\"{escaped}\""))
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

/// The words without `-P` and its value, which go into a parameter file in
/// `directory` that the words name with `-pf`. The same words when the
/// runtime is not on this computer or there is no password.
pub fn hide(
    argv: &[String],
    directory: &Path,
    token: &str,
) -> Result<(Vec<String>, Option<ParameterFile>), LinkError> {
    let at = argv.iter().position(|word| word == "-P");
    let (Some(at), true) = (at, local_runtime(argv)) else {
        return Ok((argv.to_vec(), None));
    };
    if cfg!(windows) && argv.get(at + 1).is_some_and(|value| value.contains('\\')) {
        return Err(LinkError::Start(
            "A password with a backslash cannot be sent to OpenEdge on Windows. Use another password, or start the runtime yourself."
                .to_string(),
        ));
    }
    let Some(value) = argv.get(at + 1).and_then(|value| quoted(value)) else {
        return Ok((argv.to_vec(), None));
    };
    let path = directory.join(format!("oxs-{token}.pf"));
    write_private(&path, &format!("-P {value}\n")).map_err(|error| {
        LinkError::Start(format!(
            "The app cannot write a file in {}: {}.",
            directory.display(),
            error.kind()
        ))
    })?;
    let file = ParameterFile(path);
    let mut words = argv[..at].to_vec();
    words.extend(["-pf".to_string(), file.0.display().to_string()]);
    words.extend(argv.iter().skip(at + 2).cloned());
    Ok((words, Some(file)))
}
