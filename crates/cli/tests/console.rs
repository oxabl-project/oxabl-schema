//! The console program runs the commands of the app and opens no window.

use std::process::{Command, Output};

const SPORTS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../image/tests/fixtures/sp2k.df"
);

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxabl-schema-cli"))
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("oxabl-schema-cli: {error}"))
}

#[test]
fn commands_run_and_a_file_does_not_open_a_window() {
    let summary = cli(&["summary", SPORTS]);
    assert_eq!(summary.status.code(), Some(0), "{summary:?}");
    let text = String::from_utf8_lossy(&summary.stdout);
    assert!(text.starts_with("25 tables, 211 fields"), "{text}");
    let window = cli(&[SPORTS]);
    assert_eq!(window.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&window.stderr).contains("has no window"));
    let usage = cli(&[]);
    assert!(String::from_utf8_lossy(&usage.stdout).contains("oxabl-schema-cli runs the commands"));
}
