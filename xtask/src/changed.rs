//! The jobs and packages that the changed paths of a branch select.
//!
//! A path in a crate selects that crate and every crate that depends on it. A path that every
//! build reads (the lock file, the toolchain, a workflow, `xtask`) selects every job.

use crate::workspace::{APP, Workspace};
use std::collections::BTreeSet;
use std::path::Path;

const CHANGED_PATH_COUNT_MAX: usize = 100_000;
const DOCS_PACKAGE: &str = "oxabl_schema_docs";
/// The crate whose tests replay `fuzz/findings` with the rules of the fuzz targets.
const FINDINGS_PACKAGE: &str = "oxabl_schema_image";

/// Paths that every job reads.
const EVERYTHING: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "clippy.toml",
    ".cargo/",
    ".config/",
    ".github/",
    "xtask/",
    "scripts/",
];
/// Paths that no job reads.
const NOTHING: &[&str] = &[
    "README.md",
    "CHANGELOG.md",
    "AGENTS.md",
    "CLAUDE.md",
    "LICENSE",
    ".gitignore",
];

/// The packages a job works on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Packages {
    Workspace,
    Some(BTreeSet<String>),
}

impl Packages {
    pub fn is_empty(&self) -> bool {
        matches!(self, Packages::Some(names) if names.is_empty())
    }

    pub fn contains(&self, name: &str) -> bool {
        match self {
            Packages::Workspace => true,
            Packages::Some(names) => names.contains(name),
        }
    }
}

/// What a set of changed paths asks for.
#[derive(Clone, Debug)]
pub struct Selection {
    pub jobs: BTreeSet<&'static str>,
    pub packages: Packages,
    pub fuzz: bool,
}

impl Selection {
    pub fn everything(jobs: &[&'static str]) -> Selection {
        Selection {
            jobs: jobs.iter().copied().collect(),
            packages: Packages::Workspace,
            fuzz: true,
        }
    }
}

/// The paths that differ between the merge base of `base` and the working tree, with the files
/// that git does not track yet.
pub fn changed_paths(root: &Path, base: &str) -> Result<Vec<String>, String> {
    let merge_base = crate::output_of(root, "git", &["merge-base", base, "HEAD"])?;
    let merge_base = merge_base.trim();
    let changed = crate::output_of(root, "git", &["diff", "--name-only", merge_base])?;
    let untracked = crate::output_of(root, "git", &["ls-files", "--others", "--exclude-standard"])?;
    let paths: BTreeSet<String> = changed
        .lines()
        .chain(untracked.lines())
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    if paths.len() > CHANGED_PATH_COUNT_MAX {
        return Err(format!("more than {CHANGED_PATH_COUNT_MAX} changed paths"));
    }
    Ok(paths.into_iter().collect())
}

#[derive(Default)]
struct Effects {
    everything: bool,
    audit: bool,
    fuzz: bool,
    check: bool,
    docs: bool,
    crates: BTreeSet<String>,
    book: bool,
}

/// The selection of the changed paths. `all_jobs` is every job there is.
pub fn select(workspace: &Workspace, paths: &[String], all_jobs: &[&'static str]) -> Selection {
    let mut effects = Effects::default();
    for path in paths {
        classify(workspace, path, &mut effects);
    }
    if effects.everything {
        let mut selection = Selection::everything(all_jobs);
        if !effects.audit {
            selection.jobs.remove("audit");
        }
        return selection;
    }
    let mut packages = workspace.with_dependents(&effects.crates);
    if effects.book {
        packages.insert(DOCS_PACKAGE.to_owned());
    }
    let replays = workspace
        .packages
        .iter()
        .any(|p| p.name == FINDINGS_PACKAGE);
    if effects.fuzz && replays {
        packages.insert(FINDINGS_PACKAGE.to_owned());
    }
    let mut jobs = BTreeSet::new();
    let mut add = |name: &'static str| {
        if all_jobs.contains(&name) {
            jobs.insert(name);
        }
    };
    if !packages.is_empty() {
        for name in ["check", "fmt", "clippy", "windows"] {
            add(name);
        }
    }
    if packages.iter().any(|name| name != APP) {
        add("test");
    }
    if packages.contains(APP) {
        add("e2e");
    }
    if !workspace.simulated().is_disjoint(&packages) {
        add("simulation");
    }
    if effects.docs || packages.contains(DOCS_PACKAGE) {
        add("docs");
    }
    if effects.fuzz {
        add("check");
        add("fmt");
    }
    if effects.check {
        add("check");
    }
    if effects.audit {
        add("audit");
    }
    Selection {
        jobs,
        packages: Packages::Some(packages),
        fuzz: effects.fuzz,
    }
}

fn classify(workspace: &Workspace, path: &str, effects: &mut Effects) {
    if path == "Cargo.lock" || path.ends_with("/Cargo.toml") || path == "Cargo.toml" {
        effects.audit = true;
    }
    if NOTHING.contains(&path) {
        return;
    }
    if EVERYTHING
        .iter()
        .any(|prefix| path == *prefix || (prefix.ends_with('/') && path.starts_with(prefix)))
    {
        effects.everything = true;
    } else if path.starts_with("docs/book/") {
        effects.book = true;
        effects.docs = true;
    } else if path.starts_with("fuzz/") {
        effects.fuzz = true;
    } else if path.starts_with("packaging/") {
        effects.check = true;
    } else if let Some(package) = workspace.by_directory(path) {
        effects.crates.insert(package.name.clone());
    } else if path.starts_with("docs/") {
        effects.docs = true;
    } else {
        effects.everything = true;
    }
}
