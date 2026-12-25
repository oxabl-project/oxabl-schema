//! A connection that fails says what failed in one plain sentence, then what
//! the runtime printed. The fake plays the runtime, under the name of the
//! program that a person's command starts, such as `ssh` or `_progres`.

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::Must;
use oxabl_schema_api::{Access, Connection, RowQuery};
use oxabl_schema_link::{AblDialer, Cancel, Dialer, LinkError};

const FAKE: &str = "OXSFAKE=";
const SPACE: &str = "%20";

#[test]
fn fake_avm() {
    let Some(args) = std::env::args().find_map(|arg| arg.strip_prefix(FAKE).map(str::to_string))
    else {
        return;
    };
    let args: Vec<String> = args.split(' ').map(|arg| arg.replace(SPACE, " ")).collect();
    let code =
        oxabl_schema_fake_avm::serve(&args, std::io::stdin().lock(), std::io::stdout().lock());
    std::process::exit(code);
}

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    path.display().to_string()
}

fn folder(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("link-failures")
        .join(name)
}

/// This test program under another name, such as `bin/_progres`.
fn named(path: &str) -> String {
    let link = folder("programs").join(path);
    if !link.exists() {
        let exe = std::env::current_exe().must("the test program");
        std::fs::create_dir_all(link.parent().must("a folder")).must("a folder");
        if std::fs::hard_link(&exe, &link).is_err() {
            std::fs::copy(&exe, &link).must("a copy of the test program");
        }
    }
    link.display().to_string()
}

/// A command that starts `program` as the fake, with the words `before` it
/// that a test runner takes as names of tests, and the fake's `args`.
fn command(program: &str, before: &[&str], args: &[&str]) -> Connection {
    let mut words = vec![program.to_string()];
    words.extend(before.iter().map(|word| (*word).to_string()));
    let args: Vec<String> = args.iter().map(|arg| arg.replace(' ', SPACE)).collect();
    words.extend([
        "fake_avm".into(),
        "--exact".into(),
        "--nocapture".into(),
        format!("{FAKE}{} -p {{program}}", args.join(" ")),
    ]);
    Connection {
        name: "failing".into(),
        command: words,
        directory: Some(folder("work").display().to_string()),
        access: Access::ReadOnly,
        ..Connection::default()
    }
}

fn start_failure(connection: &Connection) -> String {
    match AblDialer::new().dial(connection, &Cancel::default()) {
        Err(LinkError::Start(text)) => text,
        Err(error) => panic!("{error:?}"),
        Ok(_) => panic!("the link started"),
    }
}

fn says(connection: &Connection, printed: &[&str], summary: &str) {
    let text = start_failure(connection);
    let (first, details) = text.split_once("\n\n").unwrap_or((&text, ""));
    assert!(first.contains(summary), "{summary:?} in {text:?}");
    assert!(!first.contains('\n'), "{text:?}");
    for line in printed {
        assert!(details.contains(line), "{line:?} in {text:?}");
    }
}

#[test]
fn a_missing_program_or_folder_is_named() {
    let runtime = folder("nowhere").join("dlc/bin/_progres");
    let missing = Connection {
        name: "missing".into(),
        command: vec![
            runtime.display().to_string(),
            "-p".into(),
            "{program}".into(),
        ],
        ..Connection::default()
    };
    let text = start_failure(&missing);
    let dlc = folder("nowhere").join("dlc").display().to_string();
    assert!(
        text.starts_with(&format!(
            "There is no OpenEdge folder {dlc} on this computer."
        )),
        "{text}"
    );
    let program = Connection {
        name: "missing".into(),
        command: vec!["oxs-no-such-program".into(), "{program}".into()],
        ..Connection::default()
    };
    assert_eq!(
        start_failure(&program),
        "The program oxs-no-such-program is not on this computer. Install it, or check the command."
    );
    let database = Connection {
        name: "missing".into(),
        command: vec![
            named("dlc/bin/_progres"),
            "-db".into(),
            "/oxs-nowhere/shop".into(),
        ],
        ..Connection::default()
    };
    let text = start_failure(&database);
    assert!(text.starts_with("There is no database "), "{text}");
    assert!(text.contains("shop.db"), "{text}");
}

#[test]
fn what_openedge_prints_says_what_failed() {
    let runtime = named("dlc/bin/_progres");
    let term = "TERM env variable is not set. Assuming an ANSI terminal. (4032)";
    for (words, printed, summary) in [
        (
            "-db sports -H db1 -S 20599",
            "** There is no server active for database sports on -H db1 -S 20599. (704)",
            "No database server answers at db1 port 20599.",
        ),
        (
            "-db sports -H db1 -S 20500",
            "** Could not connect to server for database sports, errno 101. (1432)",
            "The database server at db1 port 20500 cannot be reached.",
        ),
        (
            "-db /db/nope",
            "** Cannot find or open file /db/nope.db, errno = 2. (43)",
            "The database file is not there.",
        ),
        (
            "-db other -H db1 -S 20500",
            "Disconnected from server because database name was incorrect. (437)",
            "serves another database",
        ),
        (
            "-db sports -U ana",
            "** Userid/Password is incorrect. (710)",
            "The database refused the user or the password.",
        ),
        (
            "-db sports",
            "** The database /db/sports is in use in multi-user mode. (276)",
            "A database server holds the database.",
        ),
    ] {
        let mut args: Vec<&str> = words.split(' ').collect();
        args.extend(["--fail-with", term, "--fail-with", printed]);
        says(&command(&runtime, &[], &args), &[term, printed], summary);
    }
}

#[test]
fn what_ssh_and_docker_print_says_what_failed() {
    let ssh = named("ssh");
    for (printed, summary) in [
        (
            "Host key verification failed.",
            "The SSH key of db1 is not known yet.",
        ),
        (
            "ana@db1: Permission denied (publickey,password).",
            "db1 refused the SSH login.",
        ),
        (
            "ssh: Could not resolve hostname db1: Name or service not known",
            "The host db1 is not known.",
        ),
        (
            "ssh: connect to host db1 port 22: Connection refused",
            "SSH cannot reach db1.",
        ),
        (
            "Error response from daemon: No such container: oe-db",
            "There is no container oe-db.",
        ),
        (
            "Error response from daemon: Container 1f2e is not running",
            "The container oe-db is not running.",
        ),
        (
            "bash: line 1: docker: command not found",
            "Docker is not installed where the command runs.",
        ),
        (
            "sh: 1: /opt/oe/bin/_progres: not found",
            "OpenEdge is not at /opt/oe where the command runs.",
        ),
    ] {
        let mut args: Vec<&str> = "BatchMode=yes docker exec -i -e DLC=/opt/oe oe-db sh -c"
            .split(' ')
            .collect();
        args.extend(["--fail-with", printed]);
        says(&command(&ssh, &["ana@db1"], &args), &[printed], summary);
    }
}

#[test]
fn a_slow_line_is_no_failure_and_a_silent_database_starts_again() {
    let shop = fixture("shop.df");
    let dialer = AblDialer::new().waiting_at_most(Duration::from_millis(600));
    let slow = command(&named("slow"), &[], &["--df", &shop, "--line-delay", "120"]);
    let started = Instant::now();
    let mut link = dialer.dial(&slow, &Cancel::default()).must("a slow start");
    let dump = link.dump(&Cancel::default()).must("a slow dump");
    assert!(started.elapsed() > Duration::from_millis(600));
    assert!(dump.contains("ADD TABLE"));
    let silent = command(
        &named("silent"),
        &[],
        &["--df", &shop, "--fault", "slow@MEASURE"],
    );
    let mut link = dialer.dial(&silent, &Cancel::default()).must("a start");
    let measured = link.measure(&Cancel::default());
    assert!(matches!(measured, Err(LinkError::Slow(_))), "{measured:?}");
    let query = RowQuery {
        table: "Item".into(),
        limit: 5,
        ..RowQuery::default()
    };
    link.rows(&query, &Cancel::default()).must("a new runtime");
}
