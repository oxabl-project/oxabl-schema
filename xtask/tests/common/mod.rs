//! Helpers of the tests that drive xtask in a temporary git repository.

use std::path::Path;
use std::process::{Command, Output};

pub fn git(root: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(root)
        .output()
        .unwrap_or_else(|error| panic!("git: {error}"));
    assert!(status.status.success(), "git {args:?}: {status:?}");
}

pub fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap_or_else(|error| panic!("mkdir: {error}"));
    }
    std::fs::write(path, text).unwrap_or_else(|error| panic!("write: {error}"));
}

pub fn temporary() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("xtask-")
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap_or_else(|error| panic!("a temporary directory: {error}"))
}

/// Run xtask on the checkout at `root`.
pub fn xtask(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(args)
        .env("OXS_XTASK_ROOT", root)
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .unwrap_or_else(|error| panic!("xtask: {error}"))
}
