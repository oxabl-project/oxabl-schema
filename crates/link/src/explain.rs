//! A plain sentence for a runtime that did not start, from its words and
//! from what it printed.

use std::path::Path;
use std::time::Duration;

/// The most words of a command that the explanation looks through.
const WORDS_MAX: usize = 512;
/// The options of `ssh` that take a value.
const SSH_VALUES: &str = "BbcDEeFIiJLlmOoPpQRSWw";
/// The options of `docker exec` that take a value.
const EXEC_VALUES: [&str; 8] = [
    "-e",
    "--env",
    "-u",
    "--user",
    "-w",
    "--workdir",
    "--env-file",
    "--detach-keys",
];

/// Why the runtime did not start.
#[derive(Debug, Clone, Copy)]
pub enum Cause {
    /// The program of the command did not start.
    Spawn(std::io::ErrorKind),
    /// The runtime ended before it answered.
    Ended,
    /// The runtime did not answer in time.
    Silent(Duration),
}

/// What the command names: where it runs and what it connects.
#[derive(Debug, Default)]
struct Parts {
    program: String,
    ssh_host: Option<String>,
    container: Option<String>,
    host: Option<String>,
    port: Option<String>,
}

fn stem(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let name = name.strip_suffix(".exe").unwrap_or(name);
    name.to_ascii_lowercase()
}

/// Every word of the command, with the words of a script split apart.
fn flat(argv: &[String]) -> Vec<String> {
    argv.iter()
        .flat_map(|word| word.split_whitespace())
        .map(|word| word.trim_matches(['\'', '"', ';']).to_string())
        .filter(|word| !word.is_empty())
        .take(WORDS_MAX)
        .collect()
}

fn ssh_host(words: &[String]) -> Option<String> {
    let mut skip = false;
    for word in words.iter().skip(1) {
        if skip {
            skip = false;
            continue;
        }
        match word.strip_prefix('-') {
            Some(option) => {
                skip = option.len() == 1 && SSH_VALUES.contains(option);
            }
            None => {
                let host = word.rsplit('@').next().unwrap_or(word);
                return Some(host.to_string());
            }
        }
    }
    None
}

fn container(words: &[String]) -> Option<String> {
    let start = words.windows(2).position(|pair| {
        matches!(stem(&pair[0]).as_str(), "docker" | "podman") && pair[1] == "exec"
    })?;
    let mut skip = false;
    for word in words.iter().skip(start + 2) {
        if skip {
            skip = false;
        } else if EXEC_VALUES.contains(&word.as_str()) {
            skip = true;
        } else if !word.starts_with('-') {
            return Some(word.clone());
        }
    }
    None
}

fn option(words: &[String], name: &str) -> Option<String> {
    let at = words.iter().position(|word| word == name)?;
    let value = words.get(at + 1)?.trim_end_matches(['.', ',']);
    Some(value.to_string())
}

fn parts(argv: &[String]) -> Parts {
    let words = flat(argv);
    let program = argv.first().cloned().unwrap_or_default();
    Parts {
        ssh_host: (stem(&program) == "ssh")
            .then(|| ssh_host(&words))
            .flatten(),
        container: container(&words),
        host: option(&words, "-H"),
        port: option(&words, "-S"),
        program,
    }
}

/// The OpenEdge folder of a runtime path such as `/usr/dlc/bin/_progres`.
fn dlc(path: &str) -> Option<String> {
    if !matches!(stem(path).as_str(), "_progres" | "prowin" | "prowin32") {
        return None;
    }
    let bin = Path::new(path).parent()?;
    Some(bin.parent()?.display().to_string())
}

fn spawned(parts: &Parts, kind: std::io::ErrorKind) -> String {
    let program = &parts.program;
    match (kind, dlc(program)) {
        (std::io::ErrorKind::NotFound, Some(folder)) if !Path::new(&folder).is_dir() => format!(
            "There is no OpenEdge folder {folder} on this computer. Check the OpenEdge folder, or pick where OpenEdge runs."
        ),
        (std::io::ErrorKind::NotFound, Some(folder)) => format!(
            "The folder {folder} has no OpenEdge runtime ({program} is missing). Check the OpenEdge folder."
        ),
        (std::io::ErrorKind::NotFound, None) => format!(
            "The program {program} is not on this computer. Install it, or check the command."
        ),
        (std::io::ErrorKind::PermissionDenied, _) => {
            format!("This computer does not let the app run {program}. Check its permissions.")
        }
        (other, _) => format!("The program {program} did not start ({other})."),
    }
}

fn ssh(parts: &Parts, line: &str) -> Option<String> {
    let host = parts.ssh_host.as_deref().unwrap_or("the host");
    let text = if line.contains("host key verification failed") {
        format!(
            "The SSH key of {host} is not known yet. Run ssh {host} once in a terminal and accept the key."
        )
    } else if line.contains("remote host identification has changed") {
        format!("The SSH key of {host} has changed. Check why, then fix it in known_hosts.")
    } else if line.contains("permission denied (")
        || line.contains("too many authentication failures")
    {
        format!(
            "{host} refused the SSH login. Set up an SSH key for it: the app cannot type a password."
        )
    } else if line.contains("could not resolve hostname") {
        format!("The host {host} is not known. Check its name.")
    } else if line.starts_with("ssh:")
        && ["refused", "timed out", "no route", "unreachable"]
            .iter()
            .any(|word| line.contains(word))
    {
        format!("SSH cannot reach {host}. Check that it is up and that SSH runs there.")
    } else if line.contains("this account is currently not available") {
        format!("{host} does not let this user log in.")
    } else {
        return None;
    };
    Some(text)
}

fn docker(parts: &Parts, line: &str) -> Option<String> {
    let name = parts.container.as_deref().unwrap_or("of the command");
    let text = if line.contains("no such container") {
        format!("There is no container {name}. Check its name.")
    } else if line.contains("is not running") && line.contains("container") {
        format!("The container {name} is not running. Start it.")
    } else if line.contains("docker daemon") || line.contains("docker.sock") {
        "Docker does not run, or this user may not use it.".to_string()
    } else if (line.contains("docker") || line.contains("podman")) && missing(line) {
        "Docker is not installed where the command runs.".to_string()
    } else {
        return None;
    };
    Some(text)
}

fn missing(line: &str) -> bool {
    line.contains("not found") || line.contains("no such file or directory")
}

/// A runtime that the shell of the command did not find.
fn runtime_missing(line: &str) -> Option<String> {
    if !missing(line) || !(line.contains("_progres") || line.contains("prowin")) {
        return None;
    }
    let path = line
        .split([' ', ':', '"', '\''])
        .find(|word| word.contains("_progres") || word.contains("prowin"))?;
    let place = dlc(path).unwrap_or_else(|| path.to_string());
    Some(format!(
        "OpenEdge is not at {place} where the command runs. Check the OpenEdge folder."
    ))
}

/// The number of an OpenEdge message, such as 43 in `... errno = 2. (43)`.
fn message_number(line: &str) -> Option<u32> {
    let open = line.rfind('(')?;
    let close = open + line[open..].find(')')?;
    line[open + 1..close].parse().ok()
}

fn server(parts: &Parts) -> String {
    match (&parts.host, &parts.port) {
        (Some(host), Some(port)) => format!("{host} port {port}"),
        (None, Some(port)) => format!("port {port}"),
        _ => "the host and port".to_string(),
    }
}

fn openedge(parts: &Parts, line: &str, original: &str) -> Option<String> {
    let text = match message_number(line)? {
        43 => "The database file is not there. Check the database path.".to_string(),
        704 | 1423 => format!(
            "No database server answers at {}. Start the database, or check the port.",
            server(parts)
        ),
        1432 | 5486 => format!(
            "The database server at {} cannot be reached. Check the host and the port.",
            server(parts)
        ),
        437 | 700 => format!(
            "The server at {} serves another database. Check the database name and the port.",
            server(parts)
        ),
        710 | 711 => "The database refused the user or the password.".to_string(),
        16395 => "This database takes no user and password. Leave them empty.".to_string(),
        276 => "A database server holds the database. Connect to it with a host and a port, or stop it.".to_string(),
        263 => "Another program holds the database alone. Close it, or start a database server.".to_string(),
        293 => "OpenEdge cannot read the program of the app. Check the folders of the connection.".to_string(),
        4032 => return None,
        _ => format!("OpenEdge said: {}", original.trim_start_matches("** ")),
    };
    Some(text)
}

/// The first line of what the runtime printed that explains the failure.
fn printed(parts: &Parts, noise: &[String]) -> Option<String> {
    for original in noise {
        let line = original.to_ascii_lowercase();
        let found = ssh(parts, &line)
            .or_else(|| docker(parts, &line))
            .or_else(|| runtime_missing(&line))
            .or_else(|| openedge(parts, &line, original));
        if found.is_some() {
            return found;
        }
    }
    let line = noise
        .iter()
        .find(|line| missing(&line.to_ascii_lowercase()))?;
    Some(format!(
        "A program of the command is missing: {}",
        line.trim()
    ))
}

fn silent(parts: &Parts, wait: Duration) -> String {
    let seconds = wait.as_secs();
    if parts.ssh_host.is_some() {
        return format!(
            "OpenEdge did not answer in {seconds} seconds. If SSH asks for a password, set up a key; else check that the database is up."
        );
    }
    format!(
        "OpenEdge did not answer in {seconds} seconds. Check that the database is up, and the host and the port."
    )
}

/// One plain sentence, what to do, then a blank line and what the runtime printed.
pub fn start_failure(argv: &[String], cause: Cause, noise: &[String]) -> String {
    let parts = parts(argv);
    let summary = match cause {
        Cause::Spawn(kind) => spawned(&parts, kind),
        Cause::Ended => printed(&parts, noise).unwrap_or_else(|| {
            "OpenEdge ended before it answered. Check the command; the details show what it printed."
                .to_string()
        }),
        Cause::Silent(wait) => printed(&parts, noise).unwrap_or_else(|| silent(&parts, wait)),
    };
    with_details(&summary, noise)
}

/// `summary`, then a blank line and the lines that the runtime printed.
pub fn with_details(summary: &str, noise: &[String]) -> String {
    let mut text = summary.to_string();
    if !noise.is_empty() {
        text.push_str("\n\n");
        text.push_str(&noise.join("\n"));
    }
    text
}
