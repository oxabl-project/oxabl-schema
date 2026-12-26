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

/// The programs that start a runtime on another computer or in another system, where a file of this one does not reach.
const REMOTE: [&str; 8] = [
    "ssh", "docker", "podman", "kubectl", "nerdctl", "plink", "rex", "wsl",
];

/// The most passwords of one command: one for each database that it connects.
const PASSWORDS_MAX: usize = 16;

/// The programs that start the program that a later word names.
const WRAPPERS: [&str; 7] = ["sudo", "doas", "env", "nice", "nohup", "timeout", "setsid"];

fn is_one_of(word: &str, names: &[&str]) -> bool {
    Path::new(word)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| names.iter().any(|name| stem.eq_ignore_ascii_case(name)))
}

/// Whether the command starts a program on this computer, whatever the program is: a
/// runtime, or a script that starts one. Behind a wrapper such as `sudo`, a word that names a
/// remote program counts too, because the options of the wrapper hide which word is the program.
fn local_program(argv: &[String]) -> bool {
    let Some(program) = argv.first() else {
        return false;
    };
    let wrapped = is_one_of(program, &WRAPPERS);
    let words = if wrapped { argv } else { &argv[..1] };
    let options = words.iter().take_while(|word| *word != "-P");
    !options.into_iter().any(|word| is_one_of(word, &REMOTE))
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

/// The words with each `-P` and its value replaced by `-pf` and a parameter file in
/// `directory`, one for each password so that it stays next to its database. The same words
/// when the runtime is not on this computer or there is no password.
pub fn hide(
    argv: &[String],
    directory: &Path,
    token: &str,
) -> Result<(Vec<String>, Vec<ParameterFile>), LinkError> {
    if !local_program(argv) {
        return Ok((argv.to_vec(), Vec::new()));
    }
    let mut words = Vec::with_capacity(argv.len());
    let mut files: Vec<ParameterFile> = Vec::new();
    let mut at = 0;
    while at < argv.len() {
        let value = argv.get(at + 1).filter(|_| argv[at] == "-P");
        let Some(value) = value else {
            words.push(argv[at].clone());
            at += 1;
            continue;
        };
        if files.len() == PASSWORDS_MAX {
            return Err(LinkError::Start(format!(
                "A command can have {PASSWORDS_MAX} passwords at most."
            )));
        }
        let path = directory.join(format!("oxs-{token}-{}.pf", files.len()));
        let text = parameter_text(value)?;
        write_private(&path, &text).map_err(|error| {
            LinkError::Start(format!(
                "The app cannot write a file in {}: {}.",
                directory.display(),
                error.kind()
            ))
        })?;
        words.extend(["-pf".to_string(), path.display().to_string()]);
        files.push(ParameterFile(path));
        at += 2;
    }
    Ok((words, files))
}

/// The text of a parameter file that holds `password`, or why it cannot.
fn parameter_text(password: &str) -> Result<String, LinkError> {
    if cfg!(windows) && password.contains('\\') {
        return Err(LinkError::Start(
            "A password with a backslash cannot be sent to OpenEdge on Windows. Use another password, or start the runtime yourself."
                .to_string(),
        ));
    }
    let Some(value) = quoted(password) else {
        return Err(LinkError::Start(
            "A password with a line break cannot be kept out of the list of processes. Use another password, or start the runtime yourself."
                .to_string(),
        ));
    };
    Ok(format!("-P {value}\n"))
}
