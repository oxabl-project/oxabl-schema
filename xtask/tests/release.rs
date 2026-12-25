//! `cargo xtask version` moves every version and writes the changelog from conventional commits;
//! a version of 1.0.0 or higher is refused.

mod common;

use common::{git, temporary, write, xtask};
use std::path::Path;

fn workspace() -> tempfile::TempDir {
    let directory = temporary();
    let root = directory.path();
    write(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"2\"\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    for name in ["one", "two"] {
        let manifest = format!(
            "[package]\nname = \"fixture_{name}\"\nversion.workspace = true\nedition.workspace = true\n"
        );
        write(root, &format!("crates/{name}/Cargo.toml"), &manifest);
        write(root, &format!("crates/{name}/src/lib.rs"), "");
    }
    let lock = std::process::Command::new("cargo")
        .args(["generate-lockfile", "--offline"])
        .current_dir(root)
        .output()
        .unwrap_or_else(|error| panic!("cargo: {error}"));
    assert!(lock.status.success(), "{lock:?}");
    git(root, &["init", "-q", "-b", "master"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "chore: start"]);
    for (file, message) in [
        ("a", "feat(one): keep tags"),
        ("b", "fix: open an empty file"),
        ("c", "docs: say more"),
        ("d", "feat!: a new file format"),
    ] {
        write(root, file, file);
        git(root, &["add", file]);
        git(root, &["commit", "-q", "-m", message]);
    }
    directory
}

fn read(root: &Path, file: &str) -> String {
    std::fs::read_to_string(root.join(file)).unwrap_or_else(|error| panic!("{file}: {error}"))
}

#[test]
fn a_version_moves_everywhere_with_its_changelog() {
    let directory = workspace();
    let root = directory.path();
    let fuzz = "[[package]]\nname = \"other\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"fixture_one\"\nversion = \"0.1.0\"\n";
    write(root, "fuzz/Cargo.lock", fuzz);
    let output = xtask(root, &["version", "0.2.0"]);
    assert!(output.status.success(), "{output:?}");
    assert!(read(root, "Cargo.toml").contains("version = \"0.2.0\""));
    let lock = read(root, "Cargo.lock");
    assert_eq!(lock.matches("version = \"0.2.0\"").count(), 2, "{lock}");
    assert!(!lock.contains("0.1.0"));
    let moved = "name = \"fixture_one\"\nversion = \"0.1.0\"";
    let wanted = fuzz.replace(moved, &moved.replace("0.1.0", "0.2.0"));
    assert_eq!(read(root, "fuzz/Cargo.lock"), wanted);
    let notes = xtask(root, &["changelog", "0.2.0"]);
    assert!(notes.status.success(), "{notes:?}");
    assert_eq!(
        String::from_utf8_lossy(&notes.stdout),
        "### Features\n\n- **Breaking:** a new file format\n- one: keep tags\n\n### Fixes\n\n- open an empty file\n"
    );
    let print = xtask(root, &["version", "--print"]);
    assert_eq!(String::from_utf8_lossy(&print.stdout), "0.2.0\n");
}

#[test]
fn version_one_is_refused() {
    let directory = workspace();
    let root = directory.path();
    let output = xtask(root, &["version", "1.0.0"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("below 1.0.0"));
    assert!(read(root, "Cargo.toml").contains("version = \"0.1.0\""));
    write(
        root,
        "Cargo.toml",
        &read(root, "Cargo.toml").replace("0.1.0", "1.2.0"),
    );
    assert!(!xtask(root, &["version", "--check"]).status.success());
}

#[test]
fn a_version_must_grow() {
    let directory = workspace();
    let output = xtask(directory.path(), &["version", "0.0.9"]);
    assert!(!output.status.success());
}
