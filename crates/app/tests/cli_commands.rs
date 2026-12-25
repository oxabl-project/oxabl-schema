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

/// A schema whose names, labels and descriptions are markup.
const HOSTILE: &str = r#"ADD TABLE "Thing<script>alert(1)</script>"
  AREA "Schema Area"
  LABEL "<img src=x onerror=alert(2)>"
  DESCRIPTION "</title><script>alert(3)</script>"
  DUMP-NAME "thing"

ADD FIELD "Code" OF "Thing<script>alert(1)</script>" AS character
  FORMAT "x(8)"
  INITIAL ?
  LABEL """><svg onload=alert(4)>"
  DESCRIPTION "&lt;b&gt; & <b>bold</b>"
  POSITION 2
  MANDATORY
  ORDER 10

ADD INDEX "Code" ON "Thing<script>alert(1)</script>"
  AREA "Schema Area"
  UNIQUE
  PRIMARY
  INDEX-FIELD "Code" ASCENDING

.
"#;

#[test]
fn a_report_is_one_safe_page_and_never_replaces_a_project() {
    let folder = folder("report");
    std::fs::write(folder.join("hostile.df"), HOSTILE).must("the hostile .df");
    let report = run(&folder, &["report", "hostile.df", "hostile.html"]);
    assert_eq!(
        report.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&report.stderr)
    );
    let page = std::fs::read_to_string(folder.join("hostile.html")).must("the report");
    for markup in ["<script", "<img", "<svg", "</title><", "<b>"] {
        let at = page.find(markup);
        assert!(at.is_none(), "{markup} is in the page at {at:?}");
    }
    assert!(page.contains("Thing&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(page.contains("&lt;img src=x onerror=alert(2)&gt;"));
    for network in ["<iframe", "http:", "https:", "<link", "@import", "url("] {
        assert!(!page.contains(network), "{network} is in the page");
    }

    let with = run(&folder, &["report", &sports(), "sports.html", "--findings"]);
    assert_eq!(with.status.code(), Some(0));
    let page = std::fs::read_to_string(folder.join("sports.html")).must("the report");
    assert!(page.contains("prefers-color-scheme:dark"));
    assert!(page.contains("@media print"));
    assert!(page.contains("id=\"findings\""));
    assert!(page.contains("Customer"));
    let plain = run(&folder, &["report", &sports(), "plain.html"]);
    assert_eq!(plain.status.code(), Some(0));
    let page = std::fs::read_to_string(folder.join("plain.html")).must("the report");
    assert!(
        !page.contains("id=\"findings\""),
        "findings only on request"
    );

    let import = run(&folder, &["import", "shop.oxs", &shop()]);
    assert_eq!(import.status.code(), Some(0));
    let before = std::fs::read(folder.join("shop.oxs")).must("the project");
    std::fs::copy(folder.join("shop.oxs"), folder.join("copy.bin")).must("a copy");
    for target in ["shop.oxs", "copy.bin"] {
        let refused = run(&folder, &["report", "shop.oxs", target]);
        assert_eq!(refused.status.code(), Some(2), "{target}");
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("is a project file"),
            "{}",
            String::from_utf8_lossy(&refused.stderr)
        );
    }
    assert_eq!(
        std::fs::read(folder.join("shop.oxs")).must("the project"),
        before
    );
    assert_eq!(
        std::fs::read(folder.join("copy.bin")).must("the copy"),
        before
    );
}

/// An import whose last save fails is an error, not a silent loss. The file
/// size limit makes every write to the project fail with "File too large".
#[cfg(unix)]
#[test]
fn an_import_whose_save_fails_at_the_end_exits_with_an_error() {
    let folder = folder("import-save");
    let first = run(&folder, &["import", "shop.oxs", &shop()]);
    assert_eq!(first.status.code(), Some(0));
    let before = std::fs::read(folder.join("shop.oxs")).must("the project");

    let limited = Command::new("sh")
        .args(["-c", "trap '' XFSZ; ulimit -f 1; exec \"$0\" \"$@\""])
        .arg(env!("CARGO_BIN_EXE_oxabl-schema"))
        .args(["import", "shop.oxs", &sports()])
        .env("XDG_CONFIG_HOME", folder.join("config"))
        .env("HOME", &folder)
        .current_dir(&folder)
        .output()
        .must("the program runs");
    assert_eq!(limited.status.code(), Some(2), "{limited:?}");
    let said = String::from_utf8_lossy(&limited.stderr);
    assert!(said.contains("could not be saved"), "{said}");
    assert_eq!(
        std::fs::read(folder.join("shop.oxs")).must("the project"),
        before
    );
}
