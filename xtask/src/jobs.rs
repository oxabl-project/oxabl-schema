//! The jobs of `.github/workflows/ci.yml`. A job is a list of steps that stops at its first
//! failure. The runner setup (checkout, toolchain, system packages) stays in the workflow.

use crate::Context;
use crate::changed::{Packages, Selection};
use crate::checks;
use crate::tools::{Need, find_on_path};
use crate::workspace::{APP, SIMULATION_TEST};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Every job, in the order of `ci.yml`.
pub const NAMES: &[&str] = &[
    "check",
    "fmt",
    "clippy",
    "test",
    "e2e",
    "simulation",
    "docs",
    "windows",
    "audit",
];
/// Jobs that a local `--changed` run without job names leaves to CI.
pub const HEAVY: &[&str] = &["e2e", "simulation", "windows", "audit"];
/// The seeds of the `simulation` job: more than a plain `cargo test` runs.
const SIMULATION_SEEDS: &str = "64";
const WINDOWS_TARGET: &str = "x86_64-pc-windows-msvc";
const SCREEN: &str = "-screen 0 1440x900x24";
/// Where a Linux distribution puts the Vulkan driver file of Mesa's software renderer.
const LAVAPIPE_ICDS: &[&str] = &[
    "/usr/share/vulkan/icd.d/lvp_icd.x86_64.json",
    "/usr/share/vulkan/icd.d/lvp_icd.json",
];

pub struct Job {
    pub name: &'static str,
    pub steps: Vec<Step>,
}

pub struct Step {
    pub name: &'static str,
    pub needs: Vec<Need>,
    pub action: Action,
}

pub enum Action {
    Run(Command),
    Check(fn(&Context) -> checks::Outcome),
}

/// One program run, in the checkout.
pub struct Command {
    pub program: &'static str,
    pub args: Vec<String>,
    pub env: Vec<(&'static str, String)>,
    pub env_remove: Vec<&'static str>,
}

impl Command {
    fn new(program: &'static str, args: &[&str]) -> Command {
        assert!(!program.is_empty(), "a command names a program");
        Command {
            program,
            args: args.iter().map(|&a| a.to_owned()).collect(),
            env: Vec::new(),
            env_remove: Vec::new(),
        }
    }

    fn cargo(args: &[&str]) -> Command {
        Command::new("cargo", args)
    }

    fn with_args(mut self, args: Vec<String>) -> Command {
        self.args.extend(args);
        self
    }

    fn with_env(mut self, name: &'static str, value: impl Into<String>) -> Command {
        self.env.push((name, value.into()));
        self
    }
}

fn step(name: &'static str, command: Command) -> Step {
    Step {
        name,
        needs: Vec::new(),
        action: Action::Run(command),
    }
}

fn check(name: &'static str, run: fn(&Context) -> checks::Outcome) -> Step {
    Step {
        name,
        needs: Vec::new(),
        action: Action::Check(run),
    }
}

impl Step {
    fn needing(mut self, need: Need) -> Step {
        self.needs.push(need);
        self
    }
}

const CLIPPY: Need = Need::Tool {
    name: "cargo-clippy",
    hint: "Run `rustup component add clippy`.",
};
const RUSTFMT: Need = Need::Tool {
    name: "cargo-fmt",
    hint: "Run `rustup component add rustfmt`.",
};
const GIT: Need = Need::Tool {
    name: "git",
    hint: "Install git.",
};
const XVFB: Need = Need::Tool {
    name: "xvfb-run",
    hint: "Install it (`apt install xvfb`), or run scripts/install-linux-packages.sh.",
};
const XWIN: Need = Need::Tool {
    name: "cargo-xwin",
    hint: "Install it (`cargo install --locked cargo-xwin`) and `rustup target add x86_64-pc-windows-msvc`.",
};
const CARGO_AUDIT: Need = Need::Tool {
    name: "cargo-audit",
    hint: "Install it (`cargo install --locked cargo-audit`).",
};

/// `--workspace` with exclusions, or `-p` for each package.
fn package_args(packages: &Packages, exclude: &[&str]) -> Vec<String> {
    match packages {
        Packages::Workspace => {
            let mut args = vec!["--workspace".to_owned()];
            for name in exclude {
                args.push("--exclude".to_owned());
                args.push((*name).to_owned());
            }
            args
        }
        Packages::Some(names) => names
            .iter()
            .filter(|name| !exclude.contains(&name.as_str()))
            .flat_map(|name| ["-p".to_owned(), name.clone()])
            .collect(),
    }
}

/// The jobs, each limited to the packages of the selection. A job with nothing to do is left out.
pub fn all(selection: &Selection, simulated: &BTreeSet<String>, target: &Path) -> Vec<Job> {
    let packages = &selection.packages;
    let mut jobs = vec![
        check_job(selection),
        fmt_job(selection),
        clippy_job(packages),
        test_job(packages),
        e2e_job(target),
        simulation_job(packages, simulated),
        docs_job(target),
        windows_job(packages),
        audit_job(),
    ];
    jobs.retain(|job| !job.steps.is_empty());
    jobs.retain(|job| selection.jobs.contains(job.name));
    jobs
}

fn check_job(selection: &Selection) -> Job {
    let mut steps = vec![
        check("no conflict markers", checks::conflict_markers).needing(GIT),
        check("dependency rules", checks::dependency_rules),
        check("only first-party actions", checks::actions),
        check("versions agree", checks::versions),
        check("packaging files", checks::packaging),
    ];
    if !selection.packages.is_empty() {
        let args = package_args(&selection.packages, &[]);
        steps.push(step(
            "cargo check",
            Command::cargo(&["check", "--locked", "--all-targets"]).with_args(args),
        ));
    }
    if selection.fuzz {
        steps.push(step(
            "cargo check of the fuzz crate",
            Command::cargo(&["check", "--manifest-path", "fuzz/Cargo.toml", "--bins"]),
        ));
    }
    Job {
        name: "check",
        steps,
    }
}

fn fmt_job(selection: &Selection) -> Job {
    let mut steps =
        vec![step("cargo fmt", Command::cargo(&["fmt", "--all", "--check"])).needing(RUSTFMT)];
    if selection.fuzz {
        steps.push(
            step(
                "cargo fmt of the fuzz crate",
                Command::cargo(&["fmt", "--manifest-path", "fuzz/Cargo.toml", "--check"]),
            )
            .needing(RUSTFMT),
        );
    }
    Job { name: "fmt", steps }
}

fn clippy_job(packages: &Packages) -> Job {
    let mut steps = vec![check("no allow attributes", checks::allow_attributes)];
    if !packages.is_empty() {
        let command = Command::cargo(&["clippy", "--locked", "--all-targets"])
            .with_args(package_args(packages, &[]))
            .with_args(vec!["--".into(), "-D".into(), "warnings".into()]);
        steps.push(step("cargo clippy", command).needing(CLIPPY));
    }
    Job {
        name: "clippy",
        steps,
    }
}

/// Every test but the app's, which run in `e2e`, so this job never builds the GUI.
fn test_job(packages: &Packages) -> Job {
    let args = package_args(packages, &[APP]);
    let mut steps = Vec::new();
    if !args.is_empty() {
        let command = if find_on_path("cargo-nextest").is_some() {
            Command::cargo(&["nextest", "run", "--locked", "--no-tests=pass"])
                .with_args(args.clone())
        } else {
            Command::cargo(&["test", "--locked"]).with_args(args.clone())
        };
        steps.push(step("tests", command));
    }
    Job {
        name: "test",
        steps,
    }
}

/// The tests of the app with the driver, in a real window: under Xvfb with Mesa's software
/// Vulkan on Linux, on the desktop of the runner on Windows. On Linux the screenshots of the main
/// screens go to `<target>/xtask-ci/shots`.
fn e2e_job(target: &Path) -> Job {
    let test = [
        "test",
        "--locked",
        "--no-fail-fast",
        "-p",
        APP,
        "--features",
        "driver",
    ];
    if cfg!(windows) {
        return Job {
            name: "e2e",
            steps: vec![step("app tests", Command::cargo(&test))],
        };
    }
    let shots = target.join("xtask-ci/shots").to_string_lossy().into_owned();
    let shots = [
        "test",
        "--locked",
        "-p",
        APP,
        "--test",
        "shots",
        "--",
        shots.as_str(),
    ];
    Job {
        name: "e2e",
        steps: vec![
            step("app tests under Xvfb", under_xvfb(&test)).needing(XVFB),
            step("screenshots under Xvfb", under_xvfb(&shots)).needing(XVFB),
        ],
    }
}

/// `cargo` with `args` in a virtual X display, on Mesa's software Vulkan when the machine has it.
fn under_xvfb(args: &[&str]) -> Command {
    let mut all = vec!["-a", "-s", SCREEN, "cargo"];
    all.extend(args);
    let mut command = Command::new("xvfb-run", &all);
    command.env_remove.push("WAYLAND_DISPLAY");
    if std::env::var_os("VK_ICD_FILENAMES").is_none() {
        if let Some(icd) = LAVAPIPE_ICDS
            .iter()
            .find(|path| PathBuf::from(path).is_file())
        {
            command = command.with_env("VK_ICD_FILENAMES", *icd);
        }
    }
    command
}

fn simulation_job(packages: &Packages, simulated: &BTreeSet<String>) -> Job {
    let names: BTreeSet<String> = simulated
        .iter()
        .filter(|name| packages.contains(name))
        .cloned()
        .collect();
    let mut steps = Vec::new();
    if !names.is_empty() {
        let command = Command::cargo(&["test", "--locked"])
            .with_args(package_args(&Packages::Some(names), &[]))
            .with_args(vec!["--test".into(), SIMULATION_TEST.into()])
            .with_env("OXS_SEEDS", SIMULATION_SEEDS);
        steps.push(step("seeded simulations", command));
    }
    Job {
        name: "simulation",
        steps,
    }
}

/// The guide's own checks, its tests, and an export of the pages for the docs site.
fn docs_job(target: &Path) -> Job {
    let export = target.join("xtask-ci/docs-export");
    let export = Command::cargo(&["run", "--locked", "--quiet", "-p", "oxabl_schema_docs"])
        .with_args(vec!["--example".into(), "export".into(), "--".into()])
        .with_args(vec![export.to_string_lossy().into_owned()]);
    Job {
        name: "docs",
        steps: vec![
            check("guide pages", checks::guide),
            step(
                "guide tests",
                Command::cargo(&["test", "--locked", "-p", "oxabl_schema_docs"]),
            ),
            step("guide export", export),
        ],
    }
}

/// On Windows a native check and the tests of every crate but the app, which run in `e2e`;
/// elsewhere `cargo xwin`, which brings the Windows SDK and runs nothing.
fn windows_job(packages: &Packages) -> Job {
    let mut steps = Vec::new();
    let args = package_args(packages, &["xtask"]);
    if !args.is_empty() {
        let target = ["--target", WINDOWS_TARGET];
        steps.push(if cfg!(windows) {
            step(
                "cargo check for Windows",
                Command::cargo(&["check", "--locked", "--all-targets"])
                    .with_args(target.map(str::to_owned).to_vec())
                    .with_args(args),
            )
            .needing(Need::RustTarget {
                name: WINDOWS_TARGET,
            })
        } else {
            step(
                "cargo xwin check for Windows",
                Command::cargo(&["xwin", "check", "--locked", "--all-targets"])
                    .with_args(target.map(str::to_owned).to_vec())
                    .with_args(args),
            )
            .needing(XWIN)
            .needing(Need::RustTarget {
                name: WINDOWS_TARGET,
            })
        });
    }
    let tested = package_args(packages, &["xtask", APP]);
    if cfg!(windows) && !tested.is_empty() {
        let command = Command::cargo(&["test", "--locked", "--no-fail-fast"])
            .with_args(vec!["--target".into(), WINDOWS_TARGET.into()])
            .with_args(tested);
        steps.push(step("tests on Windows", command));
    }
    Job {
        name: "windows",
        steps,
    }
}

fn audit_job() -> Job {
    Job {
        name: "audit",
        steps: vec![step("cargo audit", Command::cargo(&["audit"])).needing(CARGO_AUDIT)],
    }
}
