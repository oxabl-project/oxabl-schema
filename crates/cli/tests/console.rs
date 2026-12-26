//! The console program runs the commands of the app and opens no window.

use std::process::{Command, Output};

const SPORTS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../image/tests/fixtures/sp2k.df"
);

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxabl-schema-cli"))
        .args(args)
        .env("HOME", env!("CARGO_TARGET_TMPDIR"))
        .env("XDG_CONFIG_HOME", env!("CARGO_TARGET_TMPDIR"))
        .env("APPDATA", env!("CARGO_TARGET_TMPDIR"))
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

fn folder(test: &str) -> std::path::PathBuf {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).unwrap_or_else(|error| panic!("{error}"));
    path
}

fn write(folder: &std::path::Path, name: &str, text: &str) -> String {
    let path = folder.join(name);
    std::fs::write(&path, text).unwrap_or_else(|error| panic!("{error}"));
    path.to_string_lossy().into_owned()
}

#[test]
fn an_option_that_the_command_does_not_take_is_refused() {
    let folder = folder("options");
    let out = folder.join("out").to_string_lossy().into_owned();
    let project = folder.join("p.oxs").to_string_lossy().into_owned();
    let refused: [(&[&str], &str); 12] = [
        (&["check", SPORTS, "--version", "1"], "--version"),
        (&["check", SPORTS, "--force"], "--force"),
        (&["summary", SPORTS, "--findings"], "--findings"),
        (&["summary", SPORTS, "--project", "p.oxs"], "--project"),
        (&["diff", SPORTS, SPORTS, "--out", &out], "--out"),
        (
            &["migrate", SPORTS, SPORTS, "--out", &out, "--limit", "1"],
            "--limit",
        ),
        (&["import", &project, SPORTS, "--tag", "a"], "--tag"),
        (&["export", SPORTS, &out, "--findings"], "--findings"),
        (&["report", SPORTS, &out, "--force"], "--force"),
        (&["log", SPORTS, "--message", "a"], "--message"),
        (&["mcp-stdio", "--port", "1"], "--port"),
        (&["serve", SPORTS, "--json"], "--json"),
    ];
    for (args, option) in refused {
        let output = cli(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr).trim_end(),
            format!(
                "oxabl-schema: {} does not take {option}. See oxabl-schema --help.",
                args[0]
            )
        );
        assert!(output.stdout.is_empty(), "{args:?}");
    }
    let window = cli(&[SPORTS, "--json"]);
    assert_eq!(window.status.code(), Some(2));
    let said = String::from_utf8_lossy(&window.stderr).into_owned();
    assert!(said.contains("Give one file"), "{said}");
    assert!(!folder.join("out").exists());
    assert!(!folder.join("p.oxs").exists());
}

/// A schema of one table with these lines. No `.df` line takes `FROZEN` away again.
fn table(extra: &str) -> String {
    format!(
        "ADD TABLE \"Alpha\"\n  AREA \"Schema Area\"\n{extra}\n\
         ADD FIELD \"Id\" OF \"Alpha\" AS integer\n  FORMAT \">>9\"\n  INITIAL \"0\"\n  \
         POSITION 2\n  MAX-WIDTH 4\n  ORDER 10\n\n"
    )
}

#[test]
fn a_migration_with_a_change_that_it_cannot_make_exits_with_1() {
    let folder = folder("blocked");
    let from = write(&folder, "from.df", &table("  FROZEN\n"));
    let to = write(&folder, "to.df", &table(""));
    let out = folder.join("out").to_string_lossy().into_owned();
    let text = cli(&["migrate", &from, &to, "--out", &out]);
    assert_eq!(text.status.code(), Some(1), "{text:?}");
    let said = String::from_utf8_lossy(&text.stderr).into_owned();
    assert!(said.starts_with("! "), "{said}");
    let files = String::from_utf8_lossy(&text.stdout).into_owned();
    assert!(
        files
            .lines()
            .all(|line| std::path::Path::new(line).exists())
    );

    let json = cli(&["migrate", &from, &to, "--out", &out, "--json"]);
    assert_eq!(json.status.code(), Some(1), "{json:?}");
    assert_eq!(json.stderr, text.stderr);
    let printed = String::from_utf8_lossy(&json.stdout).into_owned();
    for key in ["\"files\": [", "\"blockers\": [\n", "\"risks\": ["] {
        assert!(printed.contains(key), "{key} in {printed}");
    }

    let more = write(&folder, "more.df", &table("  FROZEN\n  LABEL \"A\"\n"));
    let clean = cli(&["migrate", &from, &more, "--out", &out, "--json"]);
    assert_eq!(clean.status.code(), Some(0), "{clean:?}");
    assert!(String::from_utf8_lossy(&clean.stdout).contains("\"blockers\": []"));
}

#[test]
fn the_text_of_a_file_cannot_write_control_characters_to_the_terminal() {
    let folder = folder("control");
    let hostile = write(
        &folder,
        "hostile.df",
        &table("  LABEL \"a\u{1b}]0;x\u{7}\"\n").replace("Alpha", "Al\u{1b}[2Jpha"),
    );
    let plain = write(&folder, "plain.df", &table(""));
    let project = folder.join("p.oxs").to_string_lossy().into_owned();
    let made = cli(&["import", &project, &plain]);
    assert_eq!(made.status.code(), Some(0), "{made:?}");
    let changed = cli(&["import", &project, &hostile, "--replace"]);
    assert_eq!(changed.status.code(), Some(0), "{changed:?}");
    let message = "one\u{1b}[31m\n   9  2020-01-01 00:00  forged";
    let commit = cli(&["commit", &project, "-m", message]);
    assert_eq!(commit.status.code(), Some(0), "{commit:?}");
    for args in [
        &["log", project.as_str()][..],
        &["summary", &hostile],
        &["check", &hostile],
        &["diff", &plain, &hostile],
    ] {
        let output = cli(args);
        assert!(!output.stdout.is_empty(), "{output:?}");
        let bad = |byte: &u8| byte.is_ascii_control() && *byte != b'\n';
        assert!(!output.stdout.iter().any(bad), "{args:?}: {output:?}");
        assert!(!output.stderr.iter().any(bad), "{args:?}: {output:?}");
    }
    let log = cli(&["log", &project]);
    assert_eq!(String::from_utf8_lossy(&log.stdout).lines().count(), 2);
}

#[test]
fn a_reader_that_goes_away_is_no_crash() {
    for args in [&["summary", SPORTS][..], &["--help"], &["check", SPORTS]] {
        let (reader, writer) = std::io::pipe().unwrap_or_else(|error| panic!("{error}"));
        drop(reader);
        let output = Command::new(env!("CARGO_BIN_EXE_oxabl-schema-cli"))
            .args(args)
            .stdout(writer)
            .output()
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(output.status.code(), Some(0), "{args:?}: {output:?}");
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(!said.contains("panicked"), "{said}");
    }
}

#[test]
fn an_import_that_would_remove_objects_needs_add_or_replace() {
    let folder = folder("import-mode");
    let first = write(&folder, "first.df", &table(""));
    let other = write(&folder, "other.df", &table("").replace("Alpha", "Beta"));
    let project = folder.join("p.oxs").to_string_lossy().into_owned();
    let made = cli(&["import", &project, &first]);
    assert_eq!(made.status.code(), Some(0), "{made:?}");

    let asked = cli(&["import", &project, &other]);
    assert_eq!(asked.status.code(), Some(2), "{asked:?}");
    let message = String::from_utf8_lossy(&asked.stderr);
    assert!(message.contains("remove 1 table"), "{message}");
    assert!(message.contains("Alpha"), "{message}");
    assert!(message.contains("--add or --replace"), "{message}");
    let both = cli(&["import", &project, &other, "--add", "--replace"]);
    assert_eq!(both.status.code(), Some(2), "{both:?}");
    let wrong = cli(&["summary", &other, "--add"]);
    assert_eq!(wrong.status.code(), Some(2), "{wrong:?}");

    let added = cli(&["import", &project, &other, "--add"]);
    assert_eq!(added.status.code(), Some(0), "{added:?}");
    assert!(
        String::from_utf8_lossy(&added.stdout).contains("2 tables"),
        "{added:?}"
    );
    let replaced = cli(&["import", &project, &other, "--replace", "--force"]);
    assert_eq!(replaced.status.code(), Some(0), "{replaced:?}");
    assert!(
        String::from_utf8_lossy(&replaced.stdout).contains("1 table"),
        "{replaced:?}"
    );
}
