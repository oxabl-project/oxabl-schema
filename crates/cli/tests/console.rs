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

const NOT_KEPT: &str = "Not kept: BUFFER-POOL on 1 index (Warehouse.warehousenum), 1 constraint (xxx). \
                        An export leaves them out.";

#[test]
fn a_file_says_on_stderr_what_it_does_not_keep_and_its_output_stays_the_same() {
    let summary = cli(&["summary", SPORTS]);
    assert_eq!(summary.status.code(), Some(0), "{summary:?}");
    assert_eq!(
        String::from_utf8_lossy(&summary.stderr).trim_end(),
        NOT_KEPT
    );
    assert!(String::from_utf8_lossy(&summary.stdout).starts_with("25 tables"));

    let diff = cli(&["diff", SPORTS, SPORTS, "--json"]);
    assert_eq!(diff.status.code(), Some(0), "{diff:?}");
    assert!(String::from_utf8_lossy(&diff.stderr).contains(NOT_KEPT));
    assert!(String::from_utf8_lossy(&diff.stdout).contains("\"objects\": []"));

    let plain = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("plain.df");
    let text = "ADD TABLE \"Alpha\"\n  AREA \"Schema Area\"\n\n\
                ADD FIELD \"Id\" OF \"Alpha\" AS integer\n  FORMAT \">>9\"\n  INITIAL \"0\"\n  \
                POSITION 2\n  MAX-WIDTH 4\n  ORDER 10\n\n";
    let write = |text: &str| {
        std::fs::write(&plain, text).unwrap_or_else(|error| panic!("{error}"));
    };
    write(&format!("{text}.\nPSC\ncpstream=UTF-8\n.\n0000000000\n"));
    let quiet = cli(&["summary", &plain.to_string_lossy()]);
    assert_eq!(quiet.status.code(), Some(0), "{quiet:?}");
    assert_eq!(String::from_utf8_lossy(&quiet.stderr), "");
    write(text);
    let cut = cli(&["summary", &plain.to_string_lossy()]);
    assert_eq!(cut.status.code(), Some(0), "{cut:?}");
    assert!(String::from_utf8_lossy(&cut.stderr).contains("has no trailer at its end"));
}
