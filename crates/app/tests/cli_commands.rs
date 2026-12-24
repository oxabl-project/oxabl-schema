//! The one-shot commands of `oxabl-schema`, run as a person runs them.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

/// `expect` for the helpers of a test, where the lints refuse it.
trait Must<T> {
    fn must(self, what: &str) -> T;
}

impl<T, E: std::fmt::Debug> Must<T> for Result<T, E> {
    fn must(self, what: &str) -> T {
        match self {
            Ok(value) => value,
            Err(error) => panic!("{what}: {error:?}"),
        }
    }
}

impl<T> Must<T> for Option<T> {
    fn must(self, what: &str) -> T {
        match self {
            Some(value) => value,
            None => panic!("{what}"),
        }
    }
}

const BROKEN: &str = r#"ADD TABLE "Thing"
  AREA "Schema Area"
  DUMP-NAME "thing"

ADD FIELD "Code" OF "Thing" AS character
  FORMAT "x(8)"
  INITIAL ?
  POSITION 2
  MANDATORY
  ORDER 10

ADD INDEX "Code" ON "Thing"
  AREA "Schema Area"
  UNIQUE
  PRIMARY
  INDEX-FIELD "Code" ASCENDING

.
"#;

fn sports() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../image/tests/fixtures/sp2k.df");
    path.display().to_string()
}

fn shop() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../link/tests/fixtures/shop.df");
    path.display().to_string()
}

fn folder(test: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("cli")
        .join(test);
    if path.exists() {
        std::fs::remove_dir_all(&path).must("an old test folder");
    }
    std::fs::create_dir_all(&path).must("a test folder");
    path
}

fn run(folder: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxabl-schema"))
        .args(args)
        .env("XDG_CONFIG_HOME", folder.join("config"))
        .env("HOME", folder)
        .env("APPDATA", folder.join("config"))
        .current_dir(folder)
        .output()
        .must("the program runs")
}

fn text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).must("JSON output")
}

#[test]
fn summary_check_and_diff_of_df_files() {
    let folder = folder("files");
    let summary = run(&folder, &["summary", &sports()]);
    assert_eq!(summary.status.code(), Some(0));
    assert!(
        text(&summary).starts_with("25 tables, "),
        "{}",
        text(&summary)
    );
    let summary = run(&folder, &["summary", &sports(), "--json"]);
    assert_eq!(json(&summary)["tables"].as_array().must("tables").len(), 25);

    let check = run(&folder, &["check", &sports()]);
    assert_eq!(check.status.code(), Some(0), "warnings are not problems");
    assert!(text(&check).contains("IX004"));
    let broken = folder.join("broken.df");
    std::fs::write(&broken, BROKEN).must("the broken .df");
    let check = run(&folder, &["check", "broken.df", "--json"]);
    assert_eq!(check.status.code(), Some(1), "{}", text(&check));
    let codes: Vec<String> = json(&check)
        .as_array()
        .must("findings")
        .iter()
        .filter_map(|finding| finding["code"].as_str().map(str::to_string))
        .collect();
    assert!(codes.contains(&"FD003".to_string()), "{codes:?}");

    let diff = run(&folder, &["diff", &shop(), "broken.df"]);
    assert_eq!(diff.status.code(), Some(0));
    assert!(text(&diff).contains("+ table Thing"), "{}", text(&diff));
    assert!(text(&diff).contains("- table Item"));
    let same = run(&folder, &["diff", &shop(), &shop()]);
    assert_eq!(text(&same), "No changes.\n");

    let migrate = run(&folder, &["migrate", &shop(), "broken.df", "--out", "out"]);
    assert_eq!(
        migrate.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&migrate.stderr)
    );
    assert!(!text(&migrate).is_empty());
    for line in text(&migrate).lines().filter(|line| !line.starts_with('!')) {
        assert!(
            Path::new(line).exists() || folder.join(line).exists(),
            "{line}"
        );
    }
}

#[test]
fn a_project_from_the_command_line() {
    let folder = folder("project");
    let import = run(&folder, &["import", "shop.oxs", &shop()]);
    assert_eq!(
        import.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&import.stderr)
    );
    assert!(text(&import).contains("2 tables"));
    let log = run(&folder, &["log", "shop.oxs", "--json"]);
    assert_eq!(json(&log).as_array().must("versions").len(), 1);

    std::fs::write(folder.join("broken.df"), BROKEN).must("the broken .df");
    let import = run(&folder, &["import", "shop.oxs", "broken.df"]);
    assert!(text(&import).contains("changed objects"));
    let commit = run(
        &folder,
        &["commit", "shop.oxs", "-m", "Things", "--tag", "things"],
    );
    assert_eq!(
        commit.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&commit.stderr)
    );
    assert_eq!(text(&commit), "Committed version 2.\n");
    let log = run(&folder, &["log", "shop.oxs"]);
    assert!(
        text(&log)
            .lines()
            .next()
            .must("a line")
            .contains("Things [things]")
    );

    let diff = run(&folder, &["diff", "1", "things", "--project", "shop.oxs"]);
    assert!(text(&diff).contains("+ table Thing"), "{}", text(&diff));
    let export = run(&folder, &["export", "shop.oxs", "old.df", "--version", "1"]);
    assert_eq!(export.status.code(), Some(0));
    let old = std::fs::read_to_string(folder.join("old.df")).must("the export");
    assert!(old.contains("ADD TABLE \"Item\""));
}

#[test]
fn mistakes_exit_with_2_and_say_why() {
    let folder = folder("mistakes");
    let help = run(&folder, &["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(text(&help).contains("Exit codes"));
    for args in [
        &["summary"][..],
        &["summary", "a.df", "b.df"],
        &["summary", "missing.df"],
        &["diff", "a", "b"],
        &["migrate", "a.df", "b.df"],
        &["commit", "x.oxs"],
        &["serve", "--allow", "everything"],
        &["--bogus"],
        &["summary", "--bogus", "a.df"],
    ] {
        let output = run(&folder, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.starts_with("oxabl-schema: "), "{args:?}: {error}");
    }
}
