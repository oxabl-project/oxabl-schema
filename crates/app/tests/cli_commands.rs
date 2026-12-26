//! The one-shot commands of `oxabl-schema`, run as a person runs them.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use oxabl_schema_api::{Access, Connection};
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
    for line in text(&migrate).lines() {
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
    let import = run(&folder, &["import", "shop.oxs", "broken.df", "--replace"]);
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

const FAKE: &str = "OXSFAKE=";
const SEPARATOR: char = '\u{1f}';

#[test]
fn fake_avm() {
    let Some(args) = std::env::args().find_map(|arg| arg.strip_prefix(FAKE).map(str::to_string))
    else {
        return;
    };
    let args: Vec<String> = args.split(SEPARATOR).map(str::to_string).collect();
    let code =
        oxabl_schema_fake_avm::serve(&args, std::io::stdin().lock(), std::io::stdout().lock());
    std::process::exit(code);
}

fn fake(args: &[String]) -> Vec<String> {
    let exe = std::env::current_exe().must("the test program");
    let joined = args.join(&SEPARATOR.to_string());
    vec![
        exe.display().to_string(),
        "fake_avm".into(),
        "--exact".into(),
        "--nocapture".into(),
        format!("{FAKE}{joined}"),
    ]
}

fn save_connection(folder: &Path) {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../link/tests/fixtures");
    let command: Vec<String> = vec![
        "--df".into(),
        fixtures.join("shop.df").display().to_string(),
        "--rows".into(),
        fixtures.join("shop.rows").display().to_string(),
        "-p".into(),
        "{program}".into(),
    ];
    let runtime = folder.join("runtime");
    std::fs::create_dir_all(&runtime).must("the runtime folder");
    let connection = Connection {
        name: "shop".into(),
        command: fake(&command),
        directory: Some(runtime.display().to_string()),
        runtime_directory: None,
        access: Access::ReadOnly,
        scratch_command: fake(&["-p".into(), "{program}".into()]),
    };
    let text = serde_json::to_vec_pretty(&[connection]).must("the connection as JSON");
    std::fs::create_dir_all(folder.join("config/oxabl-schema")).must("the config folder");
    std::fs::write(folder.join("config/oxabl-schema/connections.json"), text)
        .must("the connections file");
}

fn names_of(output: &Output) -> Vec<String> {
    text(output)
        .lines()
        .skip(1)
        .take_while(|line| !line.ends_with(" rows") && !line.is_empty())
        .filter_map(|line| line.split_whitespace().nth(1).map(str::to_string))
        .collect()
}

#[test]
fn rows_of_a_saved_connection_with_conditions() {
    let folder = folder("rows");
    save_connection(&folder);
    let all = run(&folder, &["rows", "shop", "Item", "--limit", "3"]);
    assert_eq!(
        all.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&all.stderr)
    );
    assert_eq!(
        text(&all),
        "ItemNum  Name    Note                  Price\n\
         1        Anvil   plain                 1.50\n\
         2        Bucket  plain                 2.50\n\
         3        Chisel  long text with a tab  3.50\n\
         3 rows\n\
         More rows follow. Raise --limit to read more.\n"
    );
    let rows = |args: &[&str]| {
        let mut all = vec!["rows", "shop", "Item"];
        all.extend_from_slice(args);
        run(&folder, &all)
    };
    assert_eq!(
        names_of(&rows(&["--where", "Price > 11"])),
        ["Knife", "Ladder"]
    );
    assert_eq!(
        names_of(&rows(&["--where", "Price < 2"])),
        ["Anvil", "Mallet"]
    );
    assert_eq!(names_of(&rows(&["--where", "Name begins H"])), ["Hammer"]);
    assert_eq!(names_of(&rows(&["--where", "Name = Drill"])), ["Drill"]);
    assert_eq!(
        names_of(&rows(&["--where", "Note contains paint"])),
        ["Drill", "Hammer", "Ladder"]
    );
    assert_eq!(
        names_of(&rows(&["--where", "Price > 5", "--where", "Name begins H"])),
        ["Hammer"]
    );
    let unknown = rows(&["--where", "Note unknown"]);
    assert_eq!(names_of(&unknown), ["Mallet"]);
    assert!(text(&unknown).contains("Mallet  ?"), "{}", text(&unknown));
    assert!(
        text(&unknown).contains("read one by one"),
        "{}",
        text(&unknown)
    );
    let narrow = rows(&["--fields", "Name,Price", "--index", "Name", "--limit", "2"]);
    assert_eq!(text(&narrow).lines().next(), Some("Name    Price"));
    assert_eq!(names_of(&narrow).len(), 2);

    let json = json(&rows(&["--where", "Name begins H", "--json"]));
    assert_eq!(json["rows"][0]["values"][1], "Hammer");
    assert_eq!(json["fields"][1], "Name");
}

#[test]
fn rows_say_what_to_fix_when_the_request_is_wrong() {
    let folder = folder("rows-mistakes");
    save_connection(&folder);
    for (args, message) in [
        (
            vec!["rows", "shop"],
            "Usage: oxabl-schema rows CONNECTION TABLE",
        ),
        (
            vec!["rows", "nothing", "Item"],
            "There is no connection nothing.",
        ),
        (vec!["rows", "shop", "Nothing"], "Nothing"),
        (
            vec!["rows", "shop", "Item", "--where", "Price"],
            "is not a condition",
        ),
        (
            vec!["rows", "shop", "Item", "--where", "Price like 1"],
            "is not a condition",
        ),
        (
            vec!["rows", "shop", "Item", "--where", "Price >"],
            "has no value",
        ),
        (
            vec!["rows", "shop", "Item", "--where", "Note unknown x"],
            "unknown takes no value",
        ),
        (
            vec!["rows", "shop", "Item", "--where", "Nope = 1"],
            "There is no field Nope.",
        ),
        (
            vec!["rows", "shop", "Item", "--limit", "many"],
            "many is not a number of rows.",
        ),
        (vec!["rows", "shop", "Item", "--limit", "0"], "Ask for 1 to"),
        (
            vec!["rows", "shop", "Item", "--where"],
            "--where needs a value.",
        ),
    ] {
        let output = run(&folder, &args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.starts_with("oxabl-schema: "), "{args:?}: {error}");
        assert!(error.contains(message), "{args:?}: {error}");
    }
}

#[test]
fn a_working_copy_with_changes_is_not_replaced_without_force() {
    let folder = folder("force");
    std::fs::write(folder.join("broken.df"), BROKEN).must("the broken .df");
    let first = run(&folder, &["import", "shop.oxs", &shop()]);
    assert_eq!(first.status.code(), Some(0));
    let changed = run(&folder, &["import", "shop.oxs", "broken.df", "--replace"]);
    assert_eq!(
        changed.status.code(),
        Some(0),
        "no changes yet, so it replaces"
    );
    assert!(text(&changed).contains("changed objects"));

    let refused = run(&folder, &["import", "shop.oxs", &shop()]);
    assert_eq!(refused.status.code(), Some(2));
    let error = String::from_utf8_lossy(&refused.stderr).into_owned();
    assert!(error.contains("working copy of shop"), "{error}");
    assert!(error.contains("--force"), "{error}");
    let log = run(&folder, &["export", "shop.oxs", "kept.df"]);
    assert_eq!(log.status.code(), Some(0));
    let kept = std::fs::read_to_string(folder.join("kept.df")).must("the export");
    assert!(
        kept.contains("ADD TABLE \"Thing\""),
        "the changes are still there"
    );

    std::fs::copy(shop(), folder.join("shop.df")).must("the .df file");
    let serve = run(&folder, &["serve", "shop.df", "--port", "0"]);
    assert_eq!(serve.status.code(), Some(2));
    let error = String::from_utf8_lossy(&serve.stderr).into_owned();
    assert!(
        error.contains("working copy of shop") && error.contains("--force"),
        "{error}"
    );
    let forced = run(
        &folder,
        &["import", "shop.oxs", &shop(), "--force", "--replace"],
    );
    assert_eq!(
        forced.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&forced.stderr)
    );
    let after = run(&folder, &["export", "shop.oxs", "after.df"]);
    assert_eq!(after.status.code(), Some(0));
    let text = std::fs::read_to_string(folder.join("after.df")).must("the export");
    assert!(text.contains("ADD TABLE \"Item\"") && !text.contains("ADD TABLE \"Thing\""));
}

#[test]
fn serve_with_force_replaces_the_changes_and_names_the_allowed_folders() {
    let folder = folder("serve-force");
    std::fs::write(folder.join("broken.df"), BROKEN).must("the broken .df");
    std::fs::copy(shop(), folder.join("shop.df")).must("the .df file");
    run(&folder, &["import", "shop.oxs", "shop.df"]);
    run(&folder, &["import", "shop.oxs", "broken.df", "--replace"]);
    std::fs::create_dir_all(folder.join("more")).must("a folder");
    let mut child = Command::new(env!("CARGO_BIN_EXE_oxabl-schema"))
        .args([
            "serve",
            "shop.df",
            "--port",
            "0",
            "--force",
            "--replace",
            "--allow-folder",
            "more",
        ])
        .env("XDG_CONFIG_HOME", folder.join("config"))
        .env("HOME", &folder)
        .env("APPDATA", folder.join("config"))
        .current_dir(&folder)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .must("the server starts");
    let stdout = child.stdout.take().must("the output");
    let mut reader = std::io::BufReader::new(stdout);
    let mut lines = Vec::new();
    for _ in 0..4 {
        let mut line = String::new();
        std::io::BufRead::read_line(&mut reader, &mut line).must("a line");
        lines.push(line);
    }
    child.kill().ok();
    child.wait().ok();
    assert!(
        lines[0].starts_with("MCP server: http://127.0.0.1:"),
        "{lines:?}"
    );
    assert_eq!(lines[2], "Allowed: read\n");
    let more = oxabl_schema_mcp::real_path(&folder.join("more")).must("the folder");
    assert_eq!(lines[3], format!("Folder: {}\n", more.display()));
    let missing = run(&folder, &["serve", "--allow-folder", "nowhere"]);
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("nowhere is not a folder."));
}

/// A project of three versions in `folder`, as `three.oxs`.
fn three_versions(folder: &Path) -> PathBuf {
    std::fs::write(folder.join("broken.df"), BROKEN).must("the broken .df");
    let project = folder.join("three.oxs");
    let steps: [&[&str]; 4] = [
        &["import", "three.oxs", &shop()],
        &["import", "three.oxs", "broken.df", "--replace"],
        &["commit", "three.oxs", "-m", "Things"],
        &["import", "three.oxs", &shop(), "--replace"],
    ];
    for step in steps {
        let done = run(folder, step);
        assert_eq!(done.status.code(), Some(0), "{step:?}");
    }
    let done = run(folder, &["commit", "three.oxs", "-m", "Back"]);
    assert_eq!(done.status.code(), Some(0));
    project
}

fn flip_in_the_middle(project: &Path) {
    let mut bytes = std::fs::read(project).must("the project");
    let middle = bytes.len() * 3 / 5;
    bytes[middle] ^= 0xff;
    std::fs::write(project, bytes).must("a damaged project");
}

fn cut_the_last_write(project: &Path) {
    let mut bytes = std::fs::read(project).must("the project");
    let len = bytes.len();
    bytes[len - 40..].fill(0);
    std::fs::write(project, bytes).must("a torn project");
}

fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .must("the folder")
        .map(|entry| {
            entry
                .must("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn a_command_that_only_reads_leaves_a_damaged_project_as_it_is() {
    for (test, damage) in [
        ("damaged-middle", flip_in_the_middle as fn(&Path)),
        ("damaged-tail", cut_the_last_write as fn(&Path)),
    ] {
        let folder = folder(test);
        let project = three_versions(&folder);
        let reads: [&[&str]; 7] = [
            &["log", "three.oxs"],
            &["summary", "three.oxs"],
            &["check", "three.oxs"],
            &["diff", "1", "head", "--project", "three.oxs"],
            &[
                "migrate",
                "1",
                "head",
                "--project",
                "three.oxs",
                "--out",
                "out",
            ],
            &["export", "three.oxs", "out.df"],
            &["report", "three.oxs", "out.html"],
        ];
        let whole = std::fs::read(&project).must("the project");
        for read in reads {
            run(&folder, read);
            assert_eq!(
                std::fs::read(&project).must("the project"),
                whole,
                "{read:?}"
            );
        }
        damage(&project);
        let before = std::fs::read(&project).must("the damaged project");
        let names = names_in(&folder);
        for read in reads {
            let done = run(&folder, read);
            let error = String::from_utf8_lossy(&done.stderr).into_owned();
            assert_eq!(done.status.code(), Some(2), "{test} {read:?}: {error}");
            assert!(text(&done).is_empty(), "{test} {read:?}: {}", text(&done));
            for word in [
                "damaged",
                "whole version",
                "app",
                "import",
                "commit",
                "serve",
                "copy",
            ] {
                assert!(error.contains(word), "{test} {read:?}: {error}");
            }
            assert_eq!(
                std::fs::read(&project).must("the project"),
                before,
                "{test} {read:?}"
            );
            assert_eq!(names_in(&folder), names, "{test} {read:?}");
        }
    }
}

#[test]
fn a_command_that_writes_repairs_a_damaged_project_and_says_so() {
    let folder = folder("repaired");
    let project = three_versions(&folder);
    flip_in_the_middle(&project);
    let done = run(&folder, &["import", "three.oxs", &shop(), "--replace"]);
    let error = String::from_utf8_lossy(&done.stderr).into_owned();
    assert_eq!(done.status.code(), Some(0), "{error}");
    assert!(error.contains("damaged"), "{error}");
    assert!(
        error.contains("whole version") && error.contains(".cut-at-"),
        "{error}"
    );
    let log = run(&folder, &["log", "three.oxs"]);
    assert_eq!(log.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&log.stderr).is_empty());

    cut_the_last_write(&project);
    let done = run(&folder, &["commit", "three.oxs", "-m", "Again"]);
    let error = String::from_utf8_lossy(&done.stderr).into_owned();
    assert!(
        error.contains("damaged") && error.contains(".cut-at-"),
        "{error}"
    );
}

#[test]
fn serve_says_what_it_repaired_before_it_starts() {
    let folder = folder("serve-repaired");
    let project = three_versions(&folder);
    flip_in_the_middle(&project);
    let mut child = Command::new(env!("CARGO_BIN_EXE_oxabl-schema"))
        .args(["serve", "three.oxs", "--port", "0"])
        .env("XDG_CONFIG_HOME", folder.join("config"))
        .env("HOME", &folder)
        .env("APPDATA", folder.join("config"))
        .current_dir(&folder)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .must("the server starts");
    let stdout = child.stdout.take().must("the output");
    let mut started = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut started)
        .must("the first line");
    child.kill().ok();
    child.wait().ok();
    let mut said = String::new();
    let mut stderr = child.stderr.take().must("the error stream");
    std::io::Read::read_to_string(&mut stderr, &mut said).must("the error stream");
    assert!(started.starts_with("MCP server: "), "{started}");
    assert!(
        said.contains("damaged") && said.contains(".cut-at-"),
        "{said}"
    );
}
