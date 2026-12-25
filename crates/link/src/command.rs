//! The words that start the runtime, from a [`Connection`].

use std::path::{Path, PathBuf};

use oxabl_schema_api::Connection;

use crate::LinkError;
use crate::program;
use crate::session;

/// The longest command, in words.
const WORDS_MAX: usize = 256;
/// Options of a database connection that take a value.
const DATABASE_OPTIONS: [&str; 10] = [
    "-db", "-ld", "-H", "-S", "-N", "-U", "-P", "-pf", "-dt", "-ct",
];
const DATABASE_FLAGS: [&str; 2] = ["-1", "-RO"];

/// What starts one runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub argv: Vec<String>,
    pub environment: Vec<(String, String)>,
    /// The working directory of the runtime.
    pub directory: PathBuf,
    /// The folder of the scratch databases, as the runtime names it.
    pub scratch_root: String,
    /// The program text to write first on stdin, when the command reads it.
    pub program_input: Option<String>,
    /// The program file that the app wrote for this start alone, which goes
    /// once the runtime has read it.
    pub program_file: Option<PathBuf>,
    pub secrets: Vec<String>,
}

/// The folder that the connection names, or the folder of the person.
fn host_directory(connection: &Connection) -> Result<PathBuf, LinkError> {
    let Some(chosen) = &connection.directory else {
        return program::own_directory();
    };
    let path = PathBuf::from(chosen);
    std::fs::create_dir_all(&path).ok();
    program::check_chosen(&path)?;
    Ok(path)
}

fn join(directory: &str, name: &str) -> String {
    let directory = directory.trim_end_matches(['/', '\\']);
    format!("{directory}/{name}")
}

/// `command` without the options that connect a database.
#[must_use]
pub fn without_database(command: &[String]) -> Vec<String> {
    let mut words = Vec::with_capacity(command.len());
    let mut skip = false;
    for word in command {
        if skip {
            skip = false;
        } else if DATABASE_OPTIONS.contains(&word.as_str()) {
            skip = true;
        } else if !DATABASE_FLAGS.contains(&word.as_str()) {
            words.push(word.clone());
        }
    }
    words
}

fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

struct Values<'a> {
    program: &'a str,
    program_bytes: &'a str,
    directory: &'a str,
}

/// Replaces the placeholders of one word; the values of variables become secrets.
fn expand(
    word: &str,
    values: &Values<'_>,
    variable: &dyn Fn(&str) -> Option<String>,
    secrets: &mut Vec<String>,
) -> Result<String, LinkError> {
    let mut out = String::with_capacity(word.len());
    let mut rest = word;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let Some(end) = tail.find('}') else {
            out.push_str(tail);
            return Ok(out);
        };
        let name = &tail[1..end];
        match name {
            "program" => out.push_str(values.program),
            "program_bytes" => out.push_str(values.program_bytes),
            "directory" => out.push_str(values.directory),
            _ => match name.strip_prefix("env:") {
                Some(variable_name) if is_name(variable_name) => {
                    let value = variable(variable_name).ok_or_else(|| {
                        LinkError::Start(format!("The variable {variable_name} is not set."))
                    })?;
                    secrets.push(value.clone());
                    out.push_str(&value);
                }
                _ => out.push_str(&tail[..=end]),
            },
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// `DLC` for a command whose first word is `<dlc>/bin/_progres`.
fn dlc_of(argv: &[String]) -> Option<(String, String)> {
    let first = Path::new(argv.first()?);
    let name = first.file_stem()?.to_str()?;
    if !name.eq_ignore_ascii_case("_progres") && !name.eq_ignore_ascii_case("prowin") {
        return None;
    }
    let bin = first.parent()?;
    if !bin.file_name()?.to_str()?.eq_ignore_ascii_case("bin") {
        return None;
    }
    Some(("DLC".into(), bin.parent()?.to_str()?.to_string()))
}

/// `ssh` never waits for a password that nobody can type.
fn batch_ssh(argv: &mut Vec<String>) {
    let ssh = argv.first().is_some_and(|program| {
        Path::new(program)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| stem.eq_ignore_ascii_case("ssh"))
    });
    if ssh && !argv.iter().any(|word| word.contains("BatchMode")) {
        argv.splice(1..1, ["-o".to_string(), "BatchMode=yes".to_string()]);
    }
}

/// A database file that the runtime on this computer opens and that is not there.
fn missing_database(argv: &[String]) -> Option<String> {
    dlc_of(argv)?;
    if argv.iter().any(|word| word == "-H" || word == "-S") {
        return None;
    }
    let at = argv.iter().position(|word| word == "-db")?;
    let database = Path::new(argv.get(at + 1)?);
    if !database.is_absolute() {
        return None;
    }
    let file = if database
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("db"))
    {
        database.to_path_buf()
    } else {
        database.with_extension("db")
    };
    (!file.exists()).then(|| {
        format!(
            "There is no database {} on this computer. Check the database path.",
            file.display()
        )
    })
}

/// Makes the words to start the runtime and writes the program where the
/// runtime reads it.
pub fn launch(
    connection: &Connection,
    scratch: bool,
    variable: &dyn Fn(&str) -> Option<String>,
) -> Result<Launch, LinkError> {
    let words = if !scratch {
        connection.command.clone()
    } else if connection.scratch_command.is_empty() {
        without_database(&connection.command)
    } else {
        connection.scratch_command.clone()
    };
    if words.is_empty() || words.len() > WORDS_MAX {
        return Err(LinkError::Start("The connection has no command.".into()));
    }
    let directory = host_directory(connection)?;
    let runtime_directory = connection
        .runtime_directory
        .clone()
        .or_else(|| connection.directory.clone())
        .unwrap_or_else(|| directory.display().to_string());
    let from_input = words.iter().any(|word| word.contains("{program_bytes}"));
    let text = program::text();
    let name = program::random_name(&session::token());
    let mut program_file = None;
    let program = if from_input && connection.runtime_directory.is_none() {
        name.clone()
    } else if from_input {
        join(&runtime_directory, &name)
    } else if connection.directory.is_none() && connection.runtime_directory.is_some() {
        join(&runtime_directory, &program::file_name())
    } else {
        program_file = Some(program::install(&directory, &name)?);
        join(&runtime_directory, &name)
    };
    let values = Values {
        program: &program,
        program_bytes: &text.len().to_string(),
        directory: &runtime_directory,
    };
    let mut secrets = Vec::new();
    let mut argv = Vec::with_capacity(words.len());
    for word in &words {
        match expand(word, &values, variable, &mut secrets) {
            Ok(expanded) => argv.push(expanded),
            Err(error) => {
                remove(program_file.as_deref());
                return Err(error);
            }
        }
    }
    for pair in argv.windows(2) {
        if pair[0] == "-P" {
            secrets.push(pair[1].clone());
        }
    }
    batch_ssh(&mut argv);
    if let Some(problem) = missing_database(&argv) {
        remove(program_file.as_deref());
        return Err(LinkError::Start(problem));
    }
    Ok(Launch {
        environment: dlc_of(&argv).into_iter().collect(),
        argv,
        directory,
        scratch_root: connection
            .runtime_directory
            .clone()
            .or_else(|| connection.directory.clone())
            .unwrap_or_default(),
        program_input: from_input.then_some(text),
        program_file,
        secrets,
    })
}

/// Removes the program file of one start.
pub fn remove(program_file: Option<&Path>) {
    if let Some(path) = program_file {
        std::fs::remove_file(path).ok();
    }
}
