//! A connection that fails says what failed in one plain sentence, then what
//! the runtime printed. The fake plays the runtime, under the name of the
//! program that a person's command starts, such as `ssh` or `_progres`.

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::Must;
use oxabl_schema_api::{Access, Connection, RowQuery};
use oxabl_schema_link::{AblDialer, Cancel, Dialer, LinkError};

/// The word after `--` that makes this program the fake. The test runner
/// takes the words after `--` as names of tests, and runs only `fake_avm`.
const FAKE: &str = "OXSFAKE";
/// How long a test lets a runtime stay silent: a link that waits for ever fails the test instead.
const DEADLINE: Duration = Duration::from_secs(10);

fn dialer() -> AblDialer {
    AblDialer::new().waiting_at_most(DEADLINE)
}

#[test]
fn fake_avm() {
    let words: Vec<String> = std::env::args().collect();
    let Some(at) = words
        .windows(2)
        .position(|pair| pair[0] == "--" && pair[1] == FAKE)
    else {
        return;
    };
    let args = &words[at + 2..];
    let code =
        oxabl_schema_fake_avm::serve(args, std::io::stdin().lock(), std::io::stdout().lock());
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

/// This test program under another name, such as `bin/_progres`, in a folder of this test alone:
/// the tests run at the same time, in one process or in many.
fn named(path: &str) -> String {
    thread_local!(static FRESH: std::cell::Cell<bool> = const { std::cell::Cell::new(true) });
    let thread = std::thread::current();
    let programs = folder("programs").join(thread.name().must("the name of the test"));
    if FRESH.replace(false) {
        std::fs::remove_dir_all(&programs).ok();
    }
    let link = programs.join(path);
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
    words.extend(["fake_avm", "--exact", "--nocapture", "--", FAKE].map(String::from));
    words.extend(args.iter().map(|arg| (*arg).to_string()));
    words.extend(["-p".into(), "{program}".into()]);
    Connection {
        name: "failing".into(),
        command: words,
        directory: Some(folder("work").display().to_string()),
        access: Access::ReadOnly,
        ..Connection::default()
    }
}

fn start_failure(connection: &Connection) -> String {
    match dialer().dial(connection, &Cancel::default()) {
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
    let shop = folder("nowhere").join("shop").display().to_string();
    let database = Connection {
        name: "missing".into(),
        command: vec![named("dlc/bin/_progres"), "-db".into(), shop],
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
            "-db nope",
            "** Cannot find or open file nope.db, errno = 2. (43)",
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

#[test]
fn a_password_goes_in_a_file_that_only_this_user_reads() {
    let secret = "s3cret Pa55";
    let mut connection = command(
        &named("dlc/bin/_progres"),
        &[],
        &[
            "-U",
            "ana",
            "-P",
            "{env:OXS_TEST_PASSWORD}",
            "--fault",
            "crash@START",
        ],
    );
    connection.name = "password".into();
    let dialer = AblDialer::with_variables(move |name| {
        (name == "OXS_TEST_PASSWORD").then(|| secret.to_string())
    })
    .waiting_at_most(DEADLINE);
    let text = match dialer.dial(&connection, &Cancel::default()) {
        Err(LinkError::Start(text)) => text,
        other => panic!("{:?}", other.map(|_| ())),
    };
    let words = text
        .lines()
        .find_map(|line| line.split_once("Its words: "))
        .map(|(_, words)| words.to_string())
        .unwrap_or_else(|| panic!("{text}"));
    assert!(words.contains("-U ana -pf "), "{words}");
    assert!(!words.contains("-P") && !words.contains("Pa55"), "{words}");
    let left: Vec<_> = std::fs::read_dir(folder("work"))
        .must("the folder")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".pf"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// The words that the runtime was started with, when it ends at its start, with
/// the variables `OXS_TEST_ONE` and `OXS_TEST_TWO` set to `values`. The text of the
/// start failure when it has no such line.
fn started_with(program: &str, args: &[&str], values: [&str; 2]) -> String {
    let mut connection = command(program, &[], args);
    connection.name = "passwords".into();
    let thread = std::thread::current();
    let work = folder("passwords").join(thread.name().must("the name of the test"));
    std::fs::create_dir_all(&work).must("a folder");
    connection.directory = Some(work.display().to_string());
    let values = values.map(str::to_string);
    let dialer = AblDialer::with_variables(move |name| match name {
        "OXS_TEST_ONE" => Some(values[0].clone()),
        "OXS_TEST_TWO" => Some(values[1].clone()),
        _ => None,
    })
    .waiting_at_most(DEADLINE);
    match dialer.dial(&connection, &Cancel::default()) {
        Err(LinkError::Start(text)) => {
            let words = text.lines().find_map(|line| line.split_once("Its words: "));
            words.map_or(text.clone(), |(_, words)| words.to_string())
        }
        other => panic!("{:?}", other.map(|_| ())),
    }
}

/// A program of this name that writes its words in a file and ends, in a folder of its own.
#[cfg(unix)]
fn recorder(name: &str) -> (String, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let folder = folder("recorders").join(name);
    std::fs::create_dir_all(&folder).must("a folder");
    let program = folder.join(name);
    let words = folder.join("words");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nexit 1\n",
        words.display()
    );
    std::fs::write(&program, script).must("a program");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).must("a mode");
    (program.display().to_string(), words)
}

fn two_databases(last: &[&'static str]) -> Vec<&'static str> {
    let mut args = vec!["-db", "a", "-P", "{env:OXS_TEST_ONE}", "-db", "b", "-P"];
    args.extend(["{env:OXS_TEST_TWO}"]);
    args.extend(last);
    args
}

/// A command that connects two databases has a password for each, and no list of processes shows one.
#[test]
fn every_password_of_a_command_stays_out_of_the_list_of_processes() {
    let args = two_databases(&["--fault", "crash@START"]);
    let words = started_with(
        &named("dlc/bin/_progres"),
        &args,
        ["first-Secret", "second-Secret"],
    );
    assert!(
        !words.contains("-P ") && !words.contains("Secret"),
        "{words}"
    );
    let at = |text: &str| {
        words
            .find(text)
            .unwrap_or_else(|| panic!("{text}: {words}"))
    };
    assert_eq!(words.matches("-pf ").count(), 2, "{words}");
    assert!(at("-db a -pf ") < at("-db b -pf "), "{words}");
    let work =
        folder("passwords").join("every_password_of_a_command_stays_out_of_the_list_of_processes");
    let left = std::fs::read_dir(work).must("the folder").count();
    assert_eq!(left, 0, "the files of the passwords are removed");
}

/// A script that starts the runtime takes `-P` like the runtime does; a command that starts a
/// runtime on another computer has no file of this one to read.
#[cfg(unix)]
#[test]
fn a_script_that_starts_the_runtime_hides_the_password_and_a_remote_command_does_not() {
    let args = two_databases(&[]);
    let words_of = |name: &str| {
        let (program, words) = recorder(name);
        started_with(&program, &args, ["one-Secret", "two-Secret"]);
        std::fs::read_to_string(words).must("the words of the program")
    };
    let local = words_of("mpro");
    assert!(
        !local.contains("-P") && !local.contains("Secret"),
        "{local}"
    );
    assert_eq!(local.matches("-pf").count(), 2, "{local}");
    for remote in ["ssh", "docker"] {
        let words = words_of(remote);
        assert!(
            words.contains("-P") && words.contains("one-Secret"),
            "{words}"
        );
    }
    let mut wrapped = vec!["docker", "exec", "-i", "shop"];
    wrapped.extend(&args);
    let (sudo, words) = recorder("sudo");
    started_with(&sudo, &wrapped, ["one-Secret", "two-Secret"]);
    let words = std::fs::read_to_string(words).must("the words of the program");
    assert!(
        !words.contains("-pf"),
        "the container has no such file: {words}"
    );
}

#[test]
fn a_password_with_a_line_break_is_refused_with_a_reason() {
    let args = [
        "-db",
        "a",
        "-P",
        "{env:OXS_TEST_ONE}",
        "--fault",
        "crash@START",
    ];
    let text = started_with(&named("dlc/bin/_progres"), &args, ["two\nlines", "x"]);
    assert!(text.contains("line break"), "{text}");
}

#[cfg(windows)]
#[test]
fn a_password_with_a_backslash_is_refused_on_windows() {
    let connection = command(
        &named("dlc/bin/_progres"),
        &[],
        &["-U", "ana", "-P", "{env:OXS_TEST_PASSWORD}"],
    );
    let dialer = AblDialer::with_variables(|name| {
        (name == "OXS_TEST_PASSWORD").then(|| "pa\\ss".to_string())
    });
    match dialer.dial(&connection, &Cancel::default()) {
        Err(LinkError::Start(text)) => assert!(text.contains("backslash"), "{text}"),
        other => panic!("{:?}", other.map(|_| ())),
    }
}

#[test]
fn more_of_what_openedge_prints_says_what_failed() {
    let runtime = named("dlc/bin/_progres");
    for (words, printed, summary) in [
        (
            "-db sports -S 20599",
            "** There is no server active for database sports on -S 20599. (1423)",
            "No database server answers at port 20599. Start the database",
        ),
        (
            "-db sports",
            "** Could not connect to server for database sports. (5486)",
            "The database server at the host and port cannot be reached.",
        ),
        (
            "-db other -H db1 -S 20500",
            "** Database name is incorrect. (700)",
            "The server at db1 port 20500 serves another database.",
        ),
        (
            "-db sports -U ana",
            "** Userid/Password is incorrect. (711)",
            "The database refused the user or the password.",
        ),
        (
            "-db sports -U ana",
            "** Database takes no users. (16395)",
            "This database takes no user and password. Leave them empty.",
        ),
        (
            "-db sports",
            "** The database is in use in single-user mode. (263)",
            "Another program holds the database alone.",
        ),
        (
            "-db sports",
            "** Cannot read the program. (293)",
            "OpenEdge cannot read the program of the app.",
        ),
        (
            "-db sports",
            "** Something that nobody planned for. (9999)",
            "OpenEdge said: Something that nobody planned for. (9999)",
        ),
        (
            "-db sports",
            "no number at all",
            "OpenEdge ended before it answered.",
        ),
    ] {
        let mut args: Vec<&str> = words.split(' ').collect();
        args.extend(["--fail-with", printed]);
        says(&command(&runtime, &[], &args), &[printed], summary);
    }
}

#[test]
fn more_of_what_ssh_docker_and_the_shell_print_says_what_failed() {
    let ssh = named("ssh");
    for (printed, summary) in [
        (
            "WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!",
            "The SSH key of db1 has changed.",
        ),
        (
            "Received disconnect: Too many authentication failures",
            "db1 refused the SSH login.",
        ),
        (
            "This account is currently not available.",
            "db1 does not let this user log in.",
        ),
        (
            "ssh: connect to host db1 port 22: Connection timed out",
            "SSH cannot reach db1.",
        ),
        (
            "ssh: connect to host db1 port 22: No route to host",
            "SSH cannot reach db1.",
        ),
        (
            "Cannot connect to the Docker daemon at unix:///var/run/docker.sock.",
            "Docker does not run, or this user may not use it.",
        ),
        (
            "bash: line 1: podman: command not found",
            "Docker is not installed where the command runs.",
        ),
        (
            "sh: 1: tool: not found",
            "A program of the command is missing: sh: 1: tool: not found",
        ),
        (
            "bash: /usr/dlc/bin/prowin: No such file or directory",
            "OpenEdge is not at /usr/dlc where the command runs.",
        ),
    ] {
        let args = ["BatchMode=yes", "--fail-with", printed];
        says(&command(&ssh, &["ana@db1"], &args), &[printed], summary);
    }
}

/// A program of the name `program` that drops its first `drop` words and then runs the fake:
/// libtest takes no option words, which a command of a person has before its host or container.
#[cfg(unix)]
fn wrapper(program: &str, drop: usize) -> String {
    let exe = std::env::current_exe().must("the test program");
    let thread = std::thread::current();
    let path = folder("wrappers")
        .join(thread.name().must("the name of the test"))
        .join(program);
    std::fs::create_dir_all(path.parent().must("a folder")).must("a folder");
    let script = format!("#!/bin/sh\nshift {drop}\nexec '{}' \"$@\"\n", exe.display());
    std::fs::write(&path, script).must("a script");
    let mut permissions = std::fs::metadata(&path).must("the script").permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
    std::fs::set_permissions(&path, permissions).must("the script");
    path.display().to_string()
}

#[cfg(unix)]
#[test]
fn the_options_before_a_host_or_a_container_are_skipped() {
    let printed = "Host key verification failed.";
    let mut connection = command(&wrapper("ssh", 8), &[], &["--fail-with", printed]);
    let options = [
        "-x",
        "-p",
        "22",
        "-l",
        "ana",
        "-o",
        "ConnectTimeout=5",
        "ana@db1",
    ];
    connection.command.splice(1..1, options.map(String::from));
    says(
        &connection,
        &[printed],
        "The SSH key of db1 is not known yet.",
    );
    let printed = "Error response from daemon: No such container: oe-db";
    let options = ["exec", "-i", "-e", "DLC=/opt/oe", "-u", "root", "oe-db"];
    for program in ["docker", "podman"] {
        let mut connection = command(&wrapper(program, 7), &[], &["--fail-with", printed]);
        connection.command.splice(1..1, options.map(String::from));
        says(&connection, &[printed], "There is no container oe-db.");
    }
}

#[test]
fn a_command_that_names_a_container_is_read_for_the_message() {
    let printed = "Error response from daemon: No such container: oe-db";
    for program in ["docker", "podman"] {
        let connection = command(
            &named(program),
            &["exec", "oe-db"],
            &["--fail-with", printed],
        );
        says(&connection, &[printed], "There is no container oe-db.");
    }
}

#[test]
fn a_runtime_that_never_answers_ends_within_the_wait_and_says_so() {
    let shop = fixture("shop.df");
    let wait = Duration::from_secs(1);
    let dialer = AblDialer::new().waiting_at_most(wait);
    let silent = command(
        &named("dlc/bin/_progres"),
        &[],
        &["--df", &shop, "--fault", "slow@START"],
    );
    let started = Instant::now();
    let text = match dialer.dial(&silent, &Cancel::default()) {
        Err(LinkError::Start(text)) => text,
        other => panic!("{:?}", other.map(|_| ())),
    };
    assert!(started.elapsed() >= wait, "{:?}", started.elapsed());
    assert!(started.elapsed() < wait * 8, "{:?}", started.elapsed());
    let first = text.split("\n\n").next().unwrap_or_default();
    assert_eq!(
        first,
        "OpenEdge did not answer in 1 seconds. Check that the database is up, and the host and the port."
    );
    let remote = command(
        &named("ssh"),
        &["ana@db1"],
        &["BatchMode=yes", "--df", &shop, "--fault", "slow@START"],
    );
    let text = start_failure_with(&dialer, &remote);
    assert!(
        text.starts_with("OpenEdge did not answer in 1 seconds. If SSH asks"),
        "{text}"
    );
    let facts = command(
        &named("slow-facts"),
        &[],
        &["--df", &shop, "--fault", "slow@FACTS"],
    );
    let text = start_failure_with(&dialer, &facts);
    assert!(
        text.starts_with("The database took too long to answer."),
        "{text}"
    );
}

fn start_failure_with(dialer: &AblDialer, connection: &Connection) -> String {
    match dialer.dial(connection, &Cancel::default()) {
        Err(LinkError::Start(text)) => text,
        other => panic!("{:?}", other.map(|_| ())),
    }
}

#[test]
fn what_is_printed_is_not_read_for_more_than_it_says() {
    let runtime = named("dlc/bin/_progres");
    let said =
        "OpenEdge ended before it answered. Check the command; the details show what it printed.";
    for (printed, summary) in [
        ("connect: Connection refused", said),
        ("the server is not running", said),
        ("bash: /opt/oe/bin/_progres: Permission denied", said),
        ("docker: something else happened", said),
        (
            "tool: not found",
            "A program of the command is missing: tool: not found",
        ),
        (
            "dial unix /var/run/docker.sock: connect: permission denied",
            "Docker does not run, or this user may not use it.",
        ),
        (
            "Error: container x is not running",
            "The container of the command is not running. Start it.",
        ),
    ] {
        let args = [
            "-db",
            "sports",
            "-H",
            "db1",
            "-S",
            "1",
            "--fail-with",
            printed,
        ];
        let connection = command(&runtime, &[], &args);
        let text = start_failure(&connection);
        assert!(text.starts_with(summary), "{printed:?}: {text}");
        let first = text.split("\n\n").next().unwrap_or_default();
        assert!(!first.contains('\n'), "{text}");
    }
}

#[test]
fn only_a_docker_exec_names_a_container() {
    let printed = "Error response from daemon: No such container: foo";
    let other = "There is no container of the command. Check its name.";
    let tool = command(&named("tool"), &["exec", "foo"], &["--fail-with", printed]);
    says(&tool, &[printed], other);
    let run = command(&named("docker"), &["run", "foo"], &["--fail-with", printed]);
    says(&run, &[printed], other);
}

#[test]
fn a_folder_without_the_runtime_is_told_from_one_that_is_not_there() {
    let dlc = folder("present").join("dlc");
    std::fs::create_dir_all(dlc.join("bin")).must("a folder");
    let runtime = dlc.join("bin/_progres");
    let missing = Connection {
        name: "missing".into(),
        command: vec![
            runtime.display().to_string(),
            "-p".into(),
            "{program}".into(),
        ],
        ..Connection::default()
    };
    assert_eq!(
        start_failure(&missing),
        format!(
            "The folder {} has no OpenEdge runtime ({} is missing). Check the OpenEdge folder.",
            dlc.display(),
            runtime.display()
        )
    );
}
