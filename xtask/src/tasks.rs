//! `cargo xtask fuzz`, `simulate` and `docs-export`.

use crate::Failure;
use crate::tools::Need;
use crate::workspace::{SIMULATION_TEST, Workspace};
use std::path::Path;

const FUZZ_SECONDS_DEFAULT: u64 = 60;
const SIMULATION_SEEDS_DEFAULT: u64 = 1_000;
/// The most memory a fuzz input may take before libFuzzer calls it a failure, in MiB.
const FUZZ_RSS_LIMIT_MB: u32 = 2_048;
const FUZZ_TARGET_COUNT_MAX: usize = 64;
const CARGO_FUZZ: Need = Need::Tool {
    name: "cargo-fuzz",
    hint: "Install it (`cargo install --locked cargo-fuzz`) and a nightly toolchain (`rustup toolchain install nightly`).",
};

/// The value after a flag, as a number.
fn number_after(flag: &str, value: Option<&String>) -> Result<u64, Failure> {
    value
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| Failure::Usage(format!("{flag} needs a number")))
}

/// The fuzz targets: the `[[bin]]` names of `fuzz/Cargo.toml`.
fn fuzz_targets(root: &Path) -> Result<Vec<String>, String> {
    let manifest = std::fs::read_to_string(root.join("fuzz/Cargo.toml"))
        .map_err(|error| format!("fuzz/Cargo.toml: {error}"))?;
    let mut targets = Vec::new();
    let mut in_bin = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_bin = line == "[[bin]]";
        } else if in_bin && line.starts_with("name") {
            if let Some(name) = line.split('"').nth(1) {
                targets.push(name.to_owned());
            }
        }
    }
    if targets.len() > FUZZ_TARGET_COUNT_MAX {
        return Err(format!("more than {FUZZ_TARGET_COUNT_MAX} fuzz targets"));
    }
    Ok(targets)
}

/// `cargo xtask fuzz [TARGET] [--seconds N]`: each target, or one, for N seconds.
pub fn fuzz(root: &Path, arguments: &[String]) -> Result<(), Failure> {
    let mut seconds = FUZZ_SECONDS_DEFAULT;
    let mut only = None;
    let mut iterator = arguments.iter();
    while let Some(argument) = iterator.next() {
        match argument.as_str() {
            "--list" => {
                let targets = fuzz_targets(root).map_err(Failure::Failed)?;
                println!("{}", targets.join("\n"));
                return Ok(());
            }
            "--seconds" => seconds = number_after("--seconds", iterator.next())?,
            name if !name.starts_with('-') && only.is_none() => only = Some(name.to_owned()),
            other => return Err(Failure::Usage(format!("unknown argument {other}"))),
        }
    }
    let targets = fuzz_targets(root).map_err(Failure::Failed)?;
    if let Some(name) = &only {
        if !targets.contains(name) {
            return Err(Failure::Usage(format!(
                "unknown fuzz target {name}; targets: {}",
                targets.join(", ")
            )));
        }
    }
    CARGO_FUZZ.check().map_err(Failure::Failed)?;
    for target in targets
        .iter()
        .filter(|t| only.as_ref().is_none_or(|name| name == *t))
    {
        let corpus = format!("fuzz/corpus/{target}");
        std::fs::create_dir_all(root.join(&corpus))
            .map_err(|error| Failure::Failed(error.to_string()))?;
        let mut args: Vec<String> = vec![
            "+nightly".into(),
            "fuzz".into(),
            "run".into(),
            target.clone(),
            corpus,
        ];
        let seeds = format!("fuzz/seeds/{target}");
        if root.join(&seeds).is_dir() {
            args.push(seeds);
        }
        args.extend([
            "--".to_owned(),
            format!("-max_total_time={seconds}"),
            format!("-rss_limit_mb={FUZZ_RSS_LIMIT_MB}"),
        ]);
        crate::run_program(root, "cargo", &args, &[])?;
    }
    Ok(())
}

/// `cargo xtask simulate [--seeds N] [--release]`: the seeded simulations with many seeds.
pub fn simulate(root: &Path, arguments: &[String]) -> Result<(), Failure> {
    let mut seeds = SIMULATION_SEEDS_DEFAULT;
    let mut release = false;
    let mut iterator = arguments.iter();
    while let Some(argument) = iterator.next() {
        match argument.as_str() {
            "--seeds" => seeds = number_after("--seeds", iterator.next())?,
            "--release" => release = true,
            other => return Err(Failure::Usage(format!("unknown argument {other}"))),
        }
    }
    let workspace = Workspace::load(root).map_err(Failure::Failed)?;
    let packages = workspace.simulated();
    if packages.is_empty() {
        return Err(Failure::Failed(format!(
            "no crate has a `tests/{SIMULATION_TEST}.rs` yet"
        )));
    }
    let mut args: Vec<String> = vec!["test".into(), "--locked".into()];
    if release {
        args.push("--release".into());
    }
    for name in &packages {
        args.extend(["-p".to_owned(), name.clone()]);
    }
    args.extend(["--test".to_owned(), SIMULATION_TEST.to_owned()]);
    crate::run_program(root, "cargo", &args, &[("OXS_SEEDS", seeds.to_string())])
}

/// `cargo xtask docs-export <DIR>`: the guide as `.mdx` pages for the docs site. The docs crate
/// owns the format; this runs its `export` example.
pub fn docs_export(root: &Path, arguments: &[String]) -> Result<(), Failure> {
    let [directory] = arguments else {
        return Err(Failure::Usage("docs-export takes one directory".into()));
    };
    let directory = std::path::absolute(directory)
        .map_err(|error| Failure::Failed(format!("{directory}: {error}")))?;
    let args: Vec<String> = [
        "run",
        "--locked",
        "--quiet",
        "-p",
        "oxabl_schema_docs",
        "--example",
        "export",
        "--",
    ]
    .map(str::to_owned)
    .into_iter()
    .chain([directory.to_string_lossy().into_owned()])
    .collect();
    crate::run_program(root, "cargo", &args, &[])
}
