//! Project automation. `cargo xtask ci` runs the jobs of `.github/workflows/ci.yml` here, so a
//! local run and a CI run execute the same code.

mod changed;
mod checks;
mod ci;
mod jobs;
mod mutants;
mod release;
mod runner;
mod sha256;
mod tasks;
mod tools;
mod workspace;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
usage: cargo xtask ci [--list | --plan] [--verbose] [--changed [--base REF]] [JOB...]
       cargo xtask mutants [--diff [--base REF] | -p CRATE] [--shard K/N] [--update-baseline]
       cargo xtask fuzz [TARGET] [--seconds N] | --list
       cargo xtask simulate [--seeds N]
       cargo xtask package [--target TRIPLE] [--deb] [--out DIR]
       cargo xtask version <x.y.z>
       cargo xtask version --print | --check
       cargo xtask changelog <x.y.z>
       cargo xtask sha256 <FILE>
       cargo xtask docs-export <DIR>";

/// The base of `--changed` and `--diff` when none is given.
pub const DEFAULT_BASE: &str = "origin/master";

/// What every job and step needs to know about the run.
pub struct Context {
    pub root: PathBuf,
    /// Stream the output of each step to the terminal as well as to its log.
    pub verbose: bool,
    /// Logs live here, one directory for each job, with `summary.txt`.
    pub log_dir: PathBuf,
}

/// Why a command did not succeed.
pub enum Failure {
    /// The command line was wrong.
    Usage(String),
    /// The work failed.
    Failed(String),
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let root = root();
    let Some((command, rest)) = arguments.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let outcome = match command.as_str() {
        "ci" => ci::run(&root, rest),
        "mutants" => mutants::run(&root, rest),
        "fuzz" => tasks::fuzz(&root, rest),
        "simulate" => tasks::simulate(&root, rest),
        "package" => release::package(&root, rest),
        "version" => release::version(&root, rest),
        "changelog" => release::changelog(&root, rest),
        "sha256" => release::sha256(rest),
        "docs-export" => tasks::docs_export(&root, rest),
        _ => Err(Failure::Usage(format!("unknown command {command}"))),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage(message)) => {
            eprintln!("{message}\n{USAGE}");
            ExitCode::from(2)
        }
        Err(Failure::Failed(message)) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// The checkout: the parent of the `xtask` directory, or the directory that
/// `OXS_XTASK_ROOT` names (the tests of xtask point it at a temporary checkout).
fn root() -> PathBuf {
    if let Some(root) = std::env::var_os("OXS_XTASK_ROOT") {
        return PathBuf::from(root);
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    plain_path(root.canonicalize().unwrap_or(root))
}

/// `canonicalize` gives `\\?\C:\...` on Windows, and a path of that form does not take `/` in a
/// joined part.
fn plain_path(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

/// Where cargo writes its output for this checkout.
pub fn target_dir(root: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from)
}

/// Run a program and return its standard output, or say why it failed.
pub fn output_of(root: &Path, program: &str, arguments: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new(program)
        .args(arguments)
        .current_dir(root)
        .output()
        .map_err(|error| format!("cannot start `{program}`: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "`{program} {}` failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|_| format!("`{program}` wrote text that is not UTF-8"))
}

/// Run a program with the terminal's streams and fail when it fails.
pub fn run_program(
    root: &Path,
    program: &str,
    arguments: &[String],
    env: &[(&str, String)],
) -> Result<(), Failure> {
    println!("$ {program} {}", arguments.join(" "));
    let status = std::process::Command::new(program)
        .args(arguments)
        .current_dir(root)
        .envs(env.iter().map(|(name, value)| (*name, value.as_str())))
        .status()
        .map_err(|error| Failure::Failed(format!("cannot start `{program}`: {error}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(Failure::Failed(format!("`{program}` exited with {status}")))
    }
}
