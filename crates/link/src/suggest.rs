//! A first connection from a few facts that a person knows.

use oxabl_schema_api::{Access, Connection};

/// Where the runtime is and which database it connects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Suggestion {
    pub name: String,
    /// The OpenEdge install, as the runtime sees it.
    pub dlc: String,
    /// A database file, or the name of a database on a server.
    pub database: String,
    pub host: Option<String>,
    pub port: Option<String>,
    pub user: Option<String>,
    /// The environment variable that holds the password. Never the password.
    pub password_variable: Option<String>,
    /// A container that holds the runtime, reached with `docker exec`.
    pub container: Option<String>,
    /// The install is on Windows.
    pub windows: bool,
}

/// The password variable, when its name is a plain name that a shell takes as it is.
fn variable(suggestion: &Suggestion) -> Option<&str> {
    let name = suggestion.password_variable.as_deref()?;
    let plain = !name.is_empty()
        && name.len() <= 128
        && !name.starts_with(|letter: char| letter.is_ascii_digit())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    plain.then_some(name)
}

fn database_words(suggestion: &Suggestion, password: &str) -> Vec<String> {
    let mut words = vec!["-db".to_string(), suggestion.database.clone()];
    match (&suggestion.host, &suggestion.port) {
        (Some(host), Some(port)) => {
            words.extend(["-H".into(), host.clone(), "-S".into(), port.clone()]);
        }
        (None, Some(port)) => words.extend(["-S".into(), port.clone()]),
        _ => {}
    }
    if let Some(user) = &suggestion.user {
        words.extend(["-U".into(), user.clone()]);
    }
    if variable(suggestion).is_some() {
        words.extend(["-P".into(), password.to_string()]);
    }
    words
}

fn local(suggestion: &Suggestion, database: bool) -> Vec<String> {
    let separator = if suggestion.windows { '\\' } else { '/' };
    let dlc = suggestion.dlc.trim_end_matches(['/', '\\']);
    let runtime = if suggestion.windows {
        format!("{dlc}{separator}bin{separator}_progres.exe")
    } else {
        format!("{dlc}{separator}bin{separator}_progres")
    };
    let mut words = vec![runtime, "-b".to_string()];
    if database {
        let password = variable(suggestion)
            .map(|name| format!("{{env:{name}}}"))
            .unwrap_or_default();
        words.extend(database_words(suggestion, &password));
    }
    words.extend(["-p".to_string(), "{program}".to_string()]);
    words
}

fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

fn docker(suggestion: &Suggestion, container: &str, database: bool) -> Vec<String> {
    let mut script = String::from("cd /tmp && F={program}; head -c {program_bytes} > \"$F\"");
    let password = variable(suggestion).filter(|_| database);
    if let Some(name) = password {
        script.push_str(&format!(
            " && (umask 077; printf '%s \"%s\"\\n' -P \"$(printf '%s' \"${name}\" | sed 's/[\\\\\"]/\\\\&/g')\" > \"$F.pf\")"
        ));
    }
    script.push_str(" && \"$DLC/bin/_progres\" -b");
    if database {
        let mut words = database_words(suggestion, "");
        if password.is_some() {
            words.truncate(words.len() - 2);
            words.extend(["-pf".to_string(), "\"$F.pf\"".to_string()]);
        }
        for word in words {
            script.push(' ');
            script.push_str(&if word.starts_with('"') {
                word
            } else {
                quoted(&word)
            });
        }
    }
    script.push_str(" -p \"$F\"; rm -f \"$F\" \"$F.pf\"");
    let mut words = vec![
        "docker".to_string(),
        "exec".into(),
        "-i".into(),
        "-e".into(),
        format!("DLC={}", suggestion.dlc),
    ];
    if let Some(name) = variable(suggestion) {
        words.extend(["-e".into(), name.to_string()]);
    }
    words.extend([container.to_string(), "sh".into(), "-c".into(), script]);
    words
}

/// A connection that a person can check and save. It is read-only.
#[must_use]
pub fn suggest(suggestion: &Suggestion) -> Connection {
    let (command, scratch_command, runtime_directory) = match &suggestion.container {
        Some(container) => (
            docker(suggestion, container, true),
            docker(suggestion, container, false),
            Some("/tmp".to_string()),
        ),
        None => (local(suggestion, true), local(suggestion, false), None),
    };
    Connection {
        name: suggestion.name.clone(),
        command,
        directory: None,
        runtime_directory,
        access: Access::ReadOnly,
        scratch_command,
    }
}
