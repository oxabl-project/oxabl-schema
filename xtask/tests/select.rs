//! `cargo xtask ci --changed` picks its jobs and packages from the paths a branch changed. Each
//! case commits a change in a small workspace and reads the plan.

mod common;

use common::{git, temporary, write, xtask};

const CRATES: &[(&str, &str, &[&str])] = &[
    ("api", "fixture_api", &[]),
    ("store", "fixture_store", &["api"]),
    ("engine", "fixture_engine", &["store"]),
    ("app", "oxabl-schema", &["engine"]),
    ("docs", "oxabl_schema_docs", &[]),
    ("tool", "fixture_tool", &["api"]),
    ("image", "oxabl_schema_image", &[]),
];

fn workspace() -> tempfile::TempDir {
    let directory = temporary();
    let root = directory.path();
    write(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"2\"\n",
    );
    for (dir, name, deps) in CRATES {
        let mut manifest = format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n"
        );
        for dep in *deps {
            let dep_name = CRATES.iter().find(|c| c.0 == *dep).map_or("", |c| c.1);
            manifest.push_str(&format!("{dep_name} = {{ path = \"../{dep}\" }}\n"));
        }
        write(root, &format!("crates/{dir}/Cargo.toml"), &manifest);
        write(root, &format!("crates/{dir}/src/lib.rs"), "");
    }
    write(root, "crates/store/tests/simulation.rs", "");
    write(root, "README.md", "fixture\n");
    write(root, "docs/book/start.md", "---\ntitle: Start\n---\n");
    git(root, &["init", "-q", "-b", "master"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "start"]);
    git(root, &["branch", "base"]);
    directory
}

/// The plan after a commit that changes `paths`: each job and its step commands.
fn plan(paths: &[&str]) -> String {
    let directory = workspace();
    let root = directory.path();
    for path in paths {
        write(root, path, "changed\n");
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "change"]);
    let output = xtask(root, &["ci", "--changed", "--base", "base", "--plan"]);
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn jobs(plan: &str) -> Vec<&str> {
    plan.lines().filter(|line| !line.starts_with(' ')).collect()
}

/// The command of one step.
fn step<'a>(plan: &'a str, name: &str) -> &'a str {
    plan.lines()
        .find(|line| line.trim_start().starts_with(&format!("{name}:")))
        .unwrap_or_else(|| panic!("no step {name} in\n{plan}"))
}

#[test]
fn a_crate_selects_itself_and_its_dependents() {
    let plan = plan(&["crates/store/src/lib.rs"]);
    assert_eq!(
        jobs(&plan),
        [
            "check",
            "fmt",
            "clippy",
            "test",
            "e2e",
            "simulation",
            "windows"
        ]
    );
    let test = step(&plan, "tests");
    assert!(test.contains("-p fixture_store") && test.contains("-p fixture_engine"));
    assert!(!test.contains("fixture_api") && !test.contains("fixture_tool"));
    assert!(
        !test.contains("oxabl-schema"),
        "the GUI is tested in e2e only"
    );
}

#[test]
fn a_crate_outside_the_app_does_not_build_the_gui() {
    let plan = plan(&["crates/tool/src/lib.rs"]);
    assert_eq!(jobs(&plan), ["check", "fmt", "clippy", "test", "windows"]);
    assert!(!plan.contains("oxabl-schema"));
}

#[test]
fn the_app_alone_runs_e2e_and_no_other_test() {
    let plan = plan(&["crates/app/src/lib.rs"]);
    assert_eq!(jobs(&plan), ["check", "fmt", "clippy", "e2e", "windows"]);
}

#[test]
fn a_guide_page_tests_the_docs_crate_only() {
    let plan = plan(&["docs/book/start.md"]);
    assert_eq!(
        jobs(&plan),
        ["check", "fmt", "clippy", "test", "docs", "windows"]
    );
    assert!(step(&plan, "tests").ends_with("-p oxabl_schema_docs"));
}

#[test]
fn the_readme_selects_nothing() {
    assert_eq!(plan(&["README.md"]), "");
}

#[test]
fn the_lock_file_selects_everything_with_the_audit() {
    let plan = plan(&["Cargo.lock"]);
    assert_eq!(
        jobs(&plan),
        [
            "check",
            "fmt",
            "clippy",
            "test",
            "e2e",
            "simulation",
            "docs",
            "windows",
            "audit"
        ]
    );
    assert!(step(&plan, "tests").contains("--workspace --exclude oxabl-schema"));
}

#[test]
fn a_workflow_selects_everything_but_the_audit() {
    let plan = plan(&[".github/workflows/ci.yml"]);
    assert_eq!(
        jobs(&plan),
        [
            "check",
            "fmt",
            "clippy",
            "test",
            "e2e",
            "simulation",
            "docs",
            "windows"
        ]
    );
}

#[test]
fn a_fuzz_target_checks_the_fuzz_crate_and_replays_the_findings() {
    let plan = plan(&["fuzz/findings/df/new.df"]);
    assert_eq!(jobs(&plan), ["check", "fmt", "clippy", "test", "windows"]);
    assert!(step(&plan, "cargo check of the fuzz crate").contains("fuzz/Cargo.toml"));
    assert!(step(&plan, "tests").ends_with("-p oxabl_schema_image"));
}

#[test]
fn an_unknown_path_selects_everything() {
    let plan = plan(&["somewhere/new.txt"]);
    assert!(jobs(&plan).contains(&"e2e"));
    assert!(!jobs(&plan).contains(&"audit"));
}
