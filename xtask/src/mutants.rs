//! `cargo xtask mutants`: run cargo-mutants (`.cargo/mutants.toml`) and compare the survivors with
//! the known ones in `.cargo/mutants-baseline.txt`.
//!
//! A survivor is keyed by its file and description, without line and column, so a key stays
//! valid when the code above it moves. A timeout counts as a survivor.

use crate::Failure;
use crate::tools::Need;
use std::collections::BTreeMap;
use std::path::Path;

const BASELINE: &str = ".cargo/mutants-baseline.txt";
const BASELINE_HEADER: &str = "\
# Known survivors of `cargo xtask mutants`: one mutant per line, as `<file>: <description>`.
# A mutant that occurs twice needs two lines. Remove a line when a test catches its mutant.
";
const LINE_COUNT_MAX: usize = 100_000;
/// The longest that one build of a mutant may take, in seconds.
const BUILD_TIMEOUT_SECONDS: &str = "600";
const CARGO_MUTANTS: Need = Need::Tool {
    name: "cargo-mutants",
    hint: "Install it (`cargo install --locked cargo-mutants`).",
};

struct Request {
    diff: bool,
    base: String,
    update: bool,
    forwarded: Vec<String>,
}

fn parse(arguments: &[String]) -> Result<Request, Failure> {
    let mut request = Request {
        diff: false,
        base: crate::DEFAULT_BASE.to_owned(),
        update: false,
        forwarded: Vec::new(),
    };
    let mut iterator = arguments.iter();
    while let Some(argument) = iterator.next() {
        match argument.as_str() {
            "--diff" => request.diff = true,
            "--update-baseline" => request.update = true,
            "--base" => {
                request.base = iterator
                    .next()
                    .cloned()
                    .ok_or_else(|| Failure::Usage("--base needs a ref".into()))?;
            }
            other => request.forwarded.push(other.to_owned()),
        }
    }
    if !request.diff && request.forwarded.is_empty() && !request.update {
        return Err(Failure::Usage(
            "mutants needs --diff, -p CRATE or another cargo-mutants argument".into(),
        ));
    }
    Ok(request)
}

pub fn run(root: &Path, arguments: &[String]) -> Result<(), Failure> {
    let request = parse(arguments)?;
    CARGO_MUTANTS.check().map_err(Failure::Failed)?;
    let out = crate::target_dir(root).join("xtask-mutants");
    std::fs::create_dir_all(&out).map_err(|error| Failure::Failed(error.to_string()))?;
    let mut args: Vec<String> = [
        "mutants",
        "--no-shuffle",
        "--build-timeout",
        BUILD_TIMEOUT_SECONDS,
    ]
    .map(str::to_owned)
    .to_vec();
    args.extend(["--output".to_owned(), out.to_string_lossy().into_owned()]);
    if request.diff {
        let merge_base = crate::output_of(root, "git", &["merge-base", &request.base, "HEAD"])
            .map_err(Failure::Failed)?;
        let diff = crate::output_of(root, "git", &["diff", merge_base.trim(), "--", "*.rs"])
            .map_err(Failure::Failed)?;
        if diff.trim().is_empty() {
            println!("No Rust change since {}.", request.base);
            return Ok(());
        }
        let file = out.join("branch.diff");
        std::fs::write(&file, diff).map_err(|error| Failure::Failed(error.to_string()))?;
        args.extend(["--in-diff".to_owned(), file.to_string_lossy().into_owned()]);
    }
    args.extend(request.forwarded.iter().cloned());
    // cargo-mutants exits with 2 when a mutant survived and 3 on a timeout; the baseline judges.
    // A compiler cache or a target directory that the parallel copies share can hand back a build
    // of the code without the mutant, which then seems to survive, so each copy builds alone.
    let status = std::process::Command::new("cargo")
        .args(&args)
        .env_remove("RUSTC_WRAPPER")
        .env_remove("CARGO_BUILD_RUSTC_WRAPPER")
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_TARGET_DIR")
        .current_dir(root)
        .status()
        .map_err(|error| Failure::Failed(format!("cannot start cargo mutants: {error}")))?;
    if !matches!(status.code(), Some(0 | 2 | 3)) {
        return Err(Failure::Failed(format!(
            "cargo mutants exited with {status}"
        )));
    }
    let survivors = survivors(&out.join("mutants.out")).map_err(Failure::Failed)?;
    if request.update {
        let mut text = BASELINE_HEADER.to_owned();
        for key in &survivors {
            text.push_str(key);
            text.push('\n');
        }
        return std::fs::write(root.join(BASELINE), text)
            .map_err(|error| Failure::Failed(error.to_string()));
    }
    compare(root, &survivors)
}

fn compare(root: &Path, survivors: &[String]) -> Result<(), Failure> {
    let known = read(&root.join(BASELINE)).map_err(Failure::Failed)?;
    let known = keys(&known).map_err(Failure::Failed)?;
    let mut left: BTreeMap<&str, usize> = BTreeMap::new();
    for key in &known {
        *left.entry(key.as_str()).or_default() += 1;
    }
    let mut new = Vec::new();
    for key in survivors {
        match left.get_mut(key.as_str()) {
            Some(count) if *count > 0 => *count -= 1,
            _ => new.push(key.as_str()),
        }
    }
    println!(
        "{} survivor(s), {} not in {BASELINE}",
        survivors.len(),
        new.len()
    );
    if new.is_empty() {
        return Ok(());
    }
    Err(Failure::Failed(format!(
        "Add a test that catches each of these, or add its line to {BASELINE}:\n{}",
        new.join("\n")
    )))
}

/// The keys of the missed and timed-out mutants of a run.
fn survivors(output: &Path) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    for kind in ["missed", "timeout"] {
        found.extend(keys(&read(&output.join(format!("{kind}.txt")))?)?);
    }
    found.sort();
    Ok(found)
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))
}

fn keys(text: &str) -> Result<Vec<String>, String> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    if lines.len() > LINE_COUNT_MAX {
        return Err(format!("more than {LINE_COUNT_MAX} mutants in one file"));
    }
    Ok(lines.into_iter().map(key).collect())
}

/// `path:line:column: description` gives `path: description`.
fn key(line: &str) -> String {
    let mut parts = line.splitn(4, ':');
    let fields = (parts.next(), parts.next(), parts.next(), parts.next());
    let number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    match fields {
        (Some(path), Some(row), Some(column), Some(description))
            if number(row) && number(column) =>
        {
            format!("{path}: {}", description.trim_start())
        }
        _ => line.to_owned(),
    }
}
