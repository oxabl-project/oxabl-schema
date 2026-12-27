//! The bytes that the link sends and the answers that it makes of the replies, against a runtime
//! that follows a script: `tests/wire/script.txt` holds the replies, and `tests/wire/*.txt` what
//! a person read. `OXS_BLESS=1` writes the files again after a change that is meant.

mod common;

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::Must;
use oxabl_schema_api::{
    Access, Connection, FilterOp, PageDirection, RowFilter, RowQuery, SearchQuery,
};
use oxabl_schema_link::{AblDialer, Cancel, Dialer, Link, Suggestion, suggest, without_database};

/// The word after `--` that makes this program the scripted runtime.
const SCRIPTED: &str = "OXSWIRE";
/// How long a test lets a runtime stay silent: a link that waits for ever fails the test instead.
const DEADLINE: Duration = Duration::from_secs(10);

fn dialer() -> AblDialer {
    AblDialer::new().waiting_at_most(DEADLINE)
}
/// The shortest run of one character that a transcript counts instead of showing.
const RUN_MIN: usize = 12;
/// The most words that a transcript lists.
const WORDS_SHOWN_MAX: usize = 20;
/// The length of the random names of the link, in hexadecimal digits.
const RANDOM_HEX: usize = 16;

#[test]
fn scripted_runtime() {
    let words: Vec<String> = std::env::args().collect();
    let Some(at) = words
        .windows(2)
        .position(|pair| pair[0] == "--" && pair[1] == SCRIPTED)
    else {
        return;
    };
    let [script, log, rest @ ..] = &words[at + 2..] else {
        std::process::exit(2);
    };
    std::process::exit(serve(Path::new(script), Path::new(log), rest));
}

/// The line with tabs spelled out, and each long run of one character counted.
fn shown(line: &str) -> String {
    let line = line.replace('\t', "\\t").replace('\n', "\\n");
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while at < chars.len() {
        let run = chars[at..].iter().take_while(|c| **c == chars[at]).count();
        if run >= RUN_MIN {
            out.push_str(&format!("{}x{run}", chars[at]));
        } else {
            out.extend(&chars[at..at + run]);
        }
        at += run;
    }
    out
}

/// The line with each random name of the runs of a test as `T1`, `T2`, in the order of their
/// first appearance.
fn labelled(line: &str, names: &mut Vec<String>) -> String {
    let bytes = line.as_bytes();
    let mut out = String::new();
    let mut at = 0;
    while at < bytes.len() {
        let run = bytes[at..]
            .iter()
            .take_while(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            .count();
        if run == RANDOM_HEX {
            let name = line[at..at + run].to_string();
            let number = names
                .iter()
                .position(|seen| *seen == name)
                .unwrap_or_else(|| {
                    names.push(name);
                    names.len() - 1
                });
            out.push_str(&format!("T{}", number + 1));
            at += run;
        } else {
            let step = run.max(1);
            out.push_str(&line[at..at + step]);
            at += step;
        }
    }
    out
}

fn kind_of(line: &str) -> Option<&str> {
    line.strip_prefix("OXS1\\t")?.split("\\t").next()
}

/// The replies of the script by the kind of request, in order.
fn blocks(script: &str, kind: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut mine = false;
    for line in script.split_inclusive('\n') {
        if let Some(name) = line.strip_prefix("@ ") {
            mine = name.trim_end() == kind;
            if mine {
                found.push(String::new());
            }
        } else if mine {
            if let Some(last) = found.last_mut() {
                last.push_str(line);
            }
        }
    }
    found
}

/// What the runtime was started with: its words, its parameter file and its `DLC`.
/// A path that is whole on this system and leads nowhere, in place of `/nonexistent`.
const NOWHERE: &str = if cfg!(windows) {
    "C:/nonexistent"
} else {
    "/nonexistent"
};

/// `text` with the folder `work` and the paths of this system in one form for the golden files.
fn placed(text: &str, work: &str) -> String {
    text.replace(work, "<work>")
        .replace("<work>\\", "<work>/")
        .replace(NOWHERE, "/nonexistent")
}

fn started_with(rest: &[String], log: &Path) -> Vec<String> {
    let work = log.parent().map(|folder| folder.display().to_string());
    let hide = |text: String| match &work {
        Some(work) => placed(&text, work),
        None => text,
    };
    let mut lines = Vec::new();
    if rest.len() > WORDS_SHOWN_MAX {
        let last = rest.last().cloned().unwrap_or_default();
        lines.push(format!("# {} words, the last is {last}", rest.len()));
    } else if !rest.is_empty() {
        lines.push(format!("# words: {}", hide(rest.join(" | "))));
    }
    let program = rest.iter().find_map(|word| {
        word.strip_prefix("/runtime/")
            .filter(|name| name.ends_with(".p"))
    });
    if let (Some(name), Some(work)) = (program, log.parent()) {
        let present = work.join(name).exists();
        lines.push(format!(
            "# program file {}",
            if present { "present" } else { "absent" }
        ));
    }
    if let Some(at) = rest.iter().position(|word| word == "-pf") {
        let file = rest
            .get(at + 1)
            .and_then(|path| std::fs::read_to_string(path).ok());
        lines.push(format!(
            "# parameter file: {}",
            file.unwrap_or_default().trim_end()
        ));
    }
    if let Ok(dlc) = std::env::var("DLC") {
        lines.push(format!("# DLC={}", hide(dlc)));
    }
    lines
}

fn serve(script: &Path, log: &Path, rest: &[String]) -> i32 {
    let script = std::fs::read_to_string(script).must("the script");
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(log)
        .must("the log");
    writeln!(file, "# started").must("the log");
    for line in started_with(rest, log) {
        writeln!(file, "{}", shown(&line)).must("the log");
    }
    if let Some(code) = misbehave(rest, log) {
        return code;
    }
    let mut out = std::io::stdout().lock();
    let ready = blocks(&script, "READY");
    let ready = ready.first().map_or("OXS1\tREADY\n", String::as_str);
    out.write_all(ready.as_bytes()).must("the output");
    out.flush().must("the output");
    let mut token = String::new();
    let mut pending: Option<String> = None;
    for line in std::io::stdin().lock().lines() {
        let line = line.must("a line");
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.get(1) == Some(&"HELLO") {
            token = (*fields.get(2).must("the token")).to_string();
        }
        writeln!(file, "{}", shown(&line)).must("the log");
        let Some(kind) = fields.get(1).copied() else {
            continue;
        };
        let reply = match kind {
            "QUIT" => return 0,
            "TEXT" | "PART" => continue,
            "HELLO" => {
                let hello = blocks(&script, "HELLO");
                let hello = hello
                    .first()
                    .map_or("OXS1\tHELLO\t1\t{token}\n", String::as_str);
                hello.replace("{token}", &token)
            }
            "RUN" | "LOAD" => {
                pending = Some(kind.to_string());
                continue;
            }
            "END" => answer(&script, log, &pending.take().unwrap_or_default()),
            other => answer(&script, log, other),
        };
        out.write_all(reply.as_bytes()).must("the output");
        out.flush().must("the output");
    }
    0
}

/// The reply that the script has for the request that was just logged.
fn answer(script: &str, log: &Path, kind: &str) -> String {
    let logged = std::fs::read_to_string(log).must("the log");
    let seen = logged
        .lines()
        .filter(|line| kind_of(line) == Some(kind))
        .count();
    let replies = blocks(script, kind);
    match replies.get(seen.saturating_sub(1)).or(replies.last()) {
        Some(reply) => filled(reply),
        None => format!("OXS1\tREFUSED\tno reply for {kind}\n"),
    }
}

/// A reply with each `@fill KIND BYTES LINES` turned into that many lines of that many bytes.
fn filled(reply: &str) -> String {
    let mut out = String::new();
    for line in reply.split_inclusive('\n') {
        if let Some(milliseconds) = line.strip_prefix("@sleep ") {
            let milliseconds: u64 = milliseconds.trim().parse().must("a number");
            std::thread::sleep(Duration::from_millis(milliseconds));
            continue;
        }
        let Some(spec) = line.strip_prefix("@fill ") else {
            out.push_str(line);
            continue;
        };
        let words: Vec<&str> = spec.split_whitespace().collect();
        let [kind, bytes, lines] = words[..] else {
            panic!("@fill KIND BYTES LINES: {line}")
        };
        let bytes: usize = bytes.parse().must("a number");
        let lines: usize = lines.parse().must("a number");
        for _ in 0..lines {
            out.push_str(&format!("OXS1\t{kind}\t{}\n", "x".repeat(bytes)));
        }
    }
    out
}

/// A process of its own group that prints to the error output a little later.
#[cfg(unix)]
fn late_helper() -> std::process::Child {
    use std::os::unix::process::CommandExt;
    std::process::Command::new("sh")
        .args(["-c", "sleep 0.3; echo late words >&2"])
        .process_group(0)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .spawn()
        .must("a helper")
}

/// A process of the group of the runtime that lives for a minute.
#[cfg(unix)]
fn sleeper() -> std::process::Child {
    std::process::Command::new("sleep")
        .arg("60")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .must("a helper")
}

/// What a runtime does that is not the protocol: the first word after the log names it.
fn misbehave(rest: &[String], log: &Path) -> Option<i32> {
    match rest.first()?.as_str() {
        "stderr-late" => {
            #[cfg(unix)]
            drop(late_helper());
            Some(0)
        }
        "stderr-lines" => {
            let mut err = std::io::stderr().lock();
            for number in 1..=30 {
                writeln!(err, "line {number}").must("the error output");
            }
            writeln!(err, "{}", "y".repeat(1_000)).must("the error output");
            Some(0)
        }
        "stderr-flood" => {
            let mut err = std::io::stderr().lock();
            let line = format!("{}\n", "z".repeat(1_000));
            for _ in 0..1_500 {
                err.write_all(line.as_bytes()).must("the error output");
            }
            writeln!(err, "THE END").must("the error output");
            Some(0)
        }
        "half-frame" => {
            let mut out = std::io::stdout().lock();
            out.write_all(b"OXS1\tREADY").must("the output");
            out.flush().must("the output");
            Some(0)
        }
        "no-newline" => {
            let mut out = std::io::stdout().lock();
            out.write_all(b"last words without an end")
                .must("the output");
            out.flush().must("the output");
            Some(0)
        }
        "grandchild" => {
            #[cfg(unix)]
            {
                let pid = sleeper().id();
                std::fs::write(log.with_file_name("grandchild.pid"), pid.to_string())
                    .must("the pid");
            }
            None
        }
        _ => None,
    }
}

fn folder(test: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("link-wire")
        .join(test)
}

fn connection(test: &str, access: Access) -> (Connection, PathBuf) {
    connection_with(test, access, "script.txt", &[])
}

fn connection_with(
    test: &str,
    access: Access,
    script: &str,
    modes: &[&str],
) -> (Connection, PathBuf) {
    let work = folder(test);
    std::fs::remove_dir_all(&work).ok();
    std::fs::create_dir_all(&work).must("a folder");
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/wire")
        .join(script);
    let log = work.join("log.txt");
    let exe = std::env::current_exe().must("the test program");
    let words = [
        &exe.display().to_string(),
        "scripted_runtime",
        "--exact",
        "--nocapture",
        "--",
        SCRIPTED,
        &script.display().to_string(),
        &log.display().to_string(),
    ];
    let mut command: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
    command.extend(modes.iter().map(|word| (*word).to_string()));
    let connection = Connection {
        name: test.into(),
        command,
        directory: Some(work.display().to_string()),
        runtime_directory: Some("/runtime".into()),
        access,
        scratch_command: Vec::new(),
    };
    (connection, log)
}

/// What the link sent and what it answered, call by call.
struct Transcript {
    log: PathBuf,
    seen: usize,
    names: Vec<String>,
    text: String,
}

impl Transcript {
    fn new(log: PathBuf) -> Transcript {
        Transcript {
            log,
            seen: 0,
            names: Vec::new(),
            text: String::new(),
        }
    }

    fn step(&mut self, call: &str, result: &str) {
        self.text.push_str(&format!("## {call}\n"));
        let logged = std::fs::read_to_string(&self.log).unwrap_or_default();
        let lines: Vec<&str> = logged.lines().collect();
        for line in &lines[self.seen.min(lines.len())..] {
            let fixed = oxabl_schema_link::program_file_name();
            let line = labelled(
                &line.replace(&fixed, "<fixed program file>"),
                &mut self.names,
            );
            if let Some(sent) = line.strip_prefix("# ") {
                self.text.push_str(&format!("   ({sent})\n"));
            } else {
                self.text.push_str(&format!("   > {line}\n"));
            }
        }
        self.seen = lines.len();
        self.text.push_str(&format!("{result}\n\n"));
    }

    fn close(mut self, link: Box<dyn Link>) -> String {
        drop(link);
        self.step("drop", "");
        self.text
    }
}

fn check(name: &str, text: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/wire")
        .join(format!("{name}.txt"));
    if std::env::var_os("OXS_BLESS").is_some() {
        std::fs::write(&path, text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        return;
    }
    let wanted = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}; run with OXS_BLESS=1", path.display()));
    assert!(
        text == wanted,
        "{name} differs from {}:\n{text}",
        path.display()
    );
}

fn filter(field: &str, op: FilterOp, value: Option<&str>) -> RowFilter {
    RowFilter {
        field: field.into(),
        op,
        value: value.map(str::to_string),
    }
}

fn first_page() -> RowQuery {
    let long = "x".repeat(250);
    let mut filters = vec![
        filter("Name", FilterOp::Equals, Some("a\tb%c")),
        filter("Name", FilterOp::Begins, Some("An")),
        filter("Note", FilterOp::Contains, Some("red")),
        filter("Price", FilterOp::Greater, Some("10")),
        filter("Price", FilterOp::Less, Some("99")),
        filter("Note", FilterOp::Unknown, Some("ignored")),
        filter("Note", FilterOp::Equals, None),
        filter("Long", FilterOp::Equals, Some(&long)),
    ];
    filters.push(filter("Ninth", FilterOp::Equals, Some("dropped")));
    RowQuery {
        table: "Item".into(),
        fields: vec!["Name".into(), "Note".into()],
        index: Some("byName".into()),
        cursor: Some("c1".into()),
        direction: PageDirection::Previous,
        limit: 9_999,
        filters,
        start: Some("r0".into()),
    }
}

fn second_page() -> RowQuery {
    RowQuery {
        table: "Item".into(),
        limit: 0,
        ..RowQuery::default()
    }
}

/// A text with the lines that the link has to cut or change.
fn awkward() -> String {
    let long = format!("{}{}", "a".repeat(8_191), "\u{e9}".repeat(4));
    format!("first\r\nsecond \u{e9}\n{long}\n\nlast")
}

/// Lines of 8,192 and of 8,193 bytes, where a line goes in parts.
fn edges() -> String {
    format!("{}\n{}", "b".repeat(8_192), "c".repeat(8_193))
}

fn calls(link: &mut dyn Link, transcript: &mut Transcript) {
    let cancel = Cancel::default();
    transcript.step("facts", &format!("{:#?}", link.facts()));
    let page = link.rows(&first_page(), &cancel);
    transcript.step(
        "rows, every option",
        &format!("{:#?}", page.map(unclocked_page)),
    );
    let page = link.rows(&second_page(), &cancel);
    transcript.step(
        "rows, no option",
        &format!("{:#?}", page.map(unclocked_page)),
    );
    let search = |text: &str, limit| SearchQuery {
        text: text.into(),
        tables: vec!["Item".into(), "Visit".into()],
        limit,
    };
    let found = link.search(&search("red\tx", 5_000), &cancel);
    transcript.step(
        "search, a limit over the most",
        &format!("{:#?}", found.map(unclocked_search)),
    );
    let found = link.search(&search("red", 0), &cancel);
    transcript.step(
        "search, no limit",
        &format!("{:#?}", found.map(unclocked_search)),
    );
    let measured = link.measure(&cancel).map(|mut telemetry| {
        assert!(telemetry.taken_ms > 0);
        telemetry.taken_ms = 0;
        telemetry
    });
    transcript.step("measure", &format!("{measured:#?}"));
    transcript.step("dump", &format!("{:?}", link.dump(&cancel)));
    let stopped = Cancel::default();
    stopped.cancel();
    transcript.step("dump, cancelled", &format!("{:?}", link.dump(&stopped)));
    transcript.step("dump again", &format!("{:?}", link.dump(&cancel)));
}

fn unclocked_page(mut page: oxabl_schema_api::RowPage) -> oxabl_schema_api::RowPage {
    page.elapsed_ms = 0;
    page
}

fn unclocked_search(mut found: oxabl_schema_api::SearchResult) -> oxabl_schema_api::SearchResult {
    found.elapsed_ms = 0;
    found
}

fn changes(link: &mut dyn Link, transcript: &mut Transcript) {
    let cancel = Cancel::default();
    let latin1 = "ADD FIELD \"A\" OF \"T\"\n  LABEL \"caf\u{e9}\"\n\n.\nPSC\ncpstream=ISO8859-1\n.\n0000000000\n";
    let ibm850 = latin1.replace("ISO8859-1", "IBM850");
    let windows =
        "ADD FIELD \"A\" OF \"T\"\n  LABEL \"\u{20ac}\"\n\n.\nPSC\ncpstream=1252\n.\n0000000000\n";
    let unknown = latin1.replace("ISO8859-1", "no-such-page");
    let utf8 = latin1.replace("ISO8859-1", "UTF-8");
    let utf8_again = latin1.replace("ISO8859-1", "UNICODE-1-1-UTF-8");
    let big5 = latin1
        .replace("ISO8859-1", "big-5")
        .replace('\u{e9}', "\u{4e2d}");
    let loads = [
        ("load, with long lines", awkward()),
        ("load, latin1 refused by the database", latin1.to_string()),
        ("load, ibm850", ibm850),
        ("load, windows 1252", windows.to_string()),
        ("load, utf-8", utf8),
        ("load, utf-8 by another name", utf8_again),
        ("load, big5", big5),
        ("load, lines at the cut", edges()),
        ("load, a code page that is not known", unknown),
        ("load, nothing", "  \n".to_string()),
    ];
    for (name, text) in loads {
        let result = link.load(&text, &cancel);
        transcript.step(name, &format!("{result:?}"));
    }
    for (name, text) in [
        ("run, long lines", awkward()),
        ("run, lines at the cut", edges()),
        ("run, fails", "x".into()),
    ] {
        let run = link.run(&text, &cancel).map(|mut run| {
            run.elapsed_ms = 0;
            run
        });
        transcript.step(name, &format!("{run:?}"));
    }
    let result = link.activate_index("Item", "Pk", &cancel);
    transcript.step("activate, for a person", &format!("{result:?}"));
    let result = link.activate_index("Item", "Pk", &cancel);
    transcript.step("activate", &format!("{result:?}"));
    let result = link.move_to_area("Item", None, "Area 7", &cancel);
    transcript.step("move a table", &format!("{result:?}"));
    let result = link.move_to_area("Item", Some("Pk"), "Idx", &cancel);
    transcript.step("move an index", &format!("{result:?}"));
    for (table, index, area) in [
        ("1Item", Some("Pk"), "Idx"),
        ("Item", Some("P k"), "Idx"),
        ("Item_with_a_name_that_is_far_too_long", None, "Idx"),
        ("Item", Some("A#$%&-_9"), "Idx"),
    ] {
        let result = link.move_to_area(table, index, area, &cancel);
        transcript.step(&format!("move {table} {index:?}"), &format!("{result:?}"));
    }
}

#[test]
fn a_develop_link_sends_and_reads_each_kind_of_line() {
    let (connection, log) = connection("develop", Access::Develop);
    let mut link = dialer()
        .dial(&connection, &Cancel::default())
        .must("the link starts");
    let mut transcript = Transcript::new(log);
    transcript.step("dial", "");
    calls(link.as_mut(), &mut transcript);
    changes(link.as_mut(), &mut transcript);
    check("develop", &transcript.close(link));
}

#[test]
fn a_read_only_link_sends_no_change_and_a_scratch_link_may() {
    let (readonly, log) = connection("read-only", Access::ReadOnly);
    let mut link = dialer()
        .dial(&readonly, &Cancel::default())
        .must("the link starts");
    let mut transcript = Transcript::new(log);
    let cancel = Cancel::default();
    transcript.step("dial", "");
    transcript.step(
        "load",
        &format!("{:?}", link.load("ADD TABLE \"T\"\n", &cancel)),
    );
    transcript.step("run", &format!("{:?}", link.run("x", &cancel)));
    transcript.step(
        "activate",
        &format!("{:?}", link.activate_index("Item", "Pk", &cancel)),
    );
    transcript.step(
        "move",
        &format!("{:?}", link.move_to_area("Item", None, "Idx", &cancel)),
    );
    let text = transcript.close(link);
    let (for_scratch, log) = connection("scratch", Access::ReadOnly);
    let mut link = dialer()
        .dial_scratch(&for_scratch, &Cancel::default())
        .must("the link starts");
    let mut transcript = Transcript::new(log);
    transcript.step("dial a scratch database", "");
    let loaded = link.load("ADD TABLE \"T\"\n", &cancel);
    transcript.step("load", &format!("{loaded:?}"));
    let scratch = transcript.close(link);
    check("read-only", &format!("{text}{scratch}"));
}

/// The program of a connection under another name, such as `dlc/bin/_progres`, in the folder of
/// the test: a link to this test program, as the program of a person's command would be.
fn named(work: &Path, path: &str) -> String {
    let link = work.join(path);
    let exe = std::env::current_exe().must("the test program");
    std::fs::create_dir_all(link.parent().must("a folder")).must("a folder");
    if std::fs::hard_link(&exe, &link).is_err() {
        std::fs::copy(&exe, &link).must("a copy of the test program");
    }
    link.display().to_string()
}

fn started_log(log: &Path) -> String {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let lines: Vec<&str> = text.lines().filter(|line| line.starts_with("# ")).collect();
    lines.join("\n   ")
}

/// Starts the runtime `program` with `extra` words, and says what it was started with. A word
/// `<work>/NAME` is in the folder of the case, and where NAME is `present`, the database
/// `present.db` is there.
fn start_case(case: &str, program: &str, extra: &[&str], scratch: bool, out: &mut String) {
    start_case_in(case, program, extra, (scratch, true), out);
}

fn start_case_in(
    case: &str,
    program: &str,
    extra: &[&str],
    (scratch, own_directory): (bool, bool),
    out: &mut String,
) {
    let (mut connection, log) = connection(case, Access::ReadOnly);
    let work = log.parent().must("the folder").to_path_buf();
    if !own_directory {
        connection.directory = None;
    }
    std::fs::write(work.join("present.db"), "").must("a database");
    connection.command[0] = named(&work, program);
    for word in extra {
        let word = word
            .replace("<work>", &work.display().to_string())
            .replace("/nonexistent", NOWHERE);
        connection.command.push(word);
    }
    let dialer = AblDialer::with_variables(|name| (name == "WORD").then(|| "hello".to_string()))
        .waiting_at_most(DEADLINE);
    let result = if scratch {
        dialer.dial_scratch(&connection, &Cancel::default())
    } else {
        dialer.dial(&connection, &Cancel::default())
    };
    out.push_str(&format!("## {case}\n"));
    match result {
        Ok(link) => drop(link),
        Err(error) => {
            let text = placed(&error.to_string(), &work.display().to_string());
            out.push_str(&format!("   refused: {text}\n"));
        }
    }
    let fixed = oxabl_schema_link::program_file_name();
    let started = started_log(&log).replace(&fixed, "<fixed program file>");
    let started = labelled(&started, &mut Vec::new());
    if !started.is_empty() {
        out.push_str(&format!("   {started}\n"));
    }
    out.push('\n');
}

const RUNTIME: &str = "dlc/bin/_progres";

fn placeholder_cases(out: &mut String) {
    let words = [
        "{directory}",
        "{program}",
        "{env:WORD}",
        "{env:bad name}",
        "{unknown}",
        "{",
        "a{b",
        "}{program}{",
        "{program}{directory}",
    ];
    start_case("placeholders", RUNTIME, &words, false, out);
    start_case("variable not set", RUNTIME, &["{env:NOPE}"], false, out);
}

fn password_cases(out: &mut String) {
    for (case, password) in [
        ("password", "plain"),
        ("password with quotes", "a~b\"c"),
        ("password on two lines", "two\nlines"),
    ] {
        let words = ["-U", "ana", "-P", password, "-S", "20"];
        start_case(case, RUNTIME, &words, false, out);
    }
    start_case("password without a value", RUNTIME, &["-P"], false, out);
    for (case, program) in [
        ("password, runtime not local", "bin/kubectl"),
        ("password, a start script", "bin/mpro"),
    ] {
        start_case(case, program, &["-P", "x"], false, out);
    }
}

fn database_cases(out: &mut String) {
    for (case, program, words) in [
        (
            "database missing",
            RUNTIME,
            &["-db", "/nonexistent/shop"][..],
        ),
        (
            "database missing with its extension",
            RUNTIME,
            &["-db", "/nonexistent/shop.db"][..],
        ),
        (
            "database missing in capitals",
            RUNTIME,
            &["-db", "/nonexistent/shop.DB"][..],
        ),
        (
            "database that is there",
            RUNTIME,
            &["-db", "<work>/present"][..],
        ),
        ("database that is relative", RUNTIME, &["-db", "shop"][..]),
        (
            "database of a host",
            RUNTIME,
            &["-db", "/nonexistent/shop", "-H", "h"][..],
        ),
        (
            "database of a port",
            RUNTIME,
            &["-db", "/nonexistent/shop", "-S", "1"][..],
        ),
        ("database with no name", RUNTIME, &["-db"][..]),
        (
            "database of another program",
            "bin/tool",
            &["-db", "/nonexistent/shop"][..],
        ),
    ] {
        start_case(case, program, words, false, out);
    }
    start_case_in(
        "program file that is there",
        RUNTIME,
        &[],
        (false, false),
        out,
    );
}

fn environment_cases(out: &mut String) {
    for program in [
        "dlc/bin/prowin",
        "dlc/BIN/_PROGRES",
        "dlc/bin/PROWIN32.exe",
        "dlc/other/_progres",
        "dlc/bin/tool",
    ] {
        start_case(
            &format!("environment of {program}"),
            program,
            &[],
            false,
            out,
        );
    }
}

fn limit_cases(out: &mut String) {
    let many: Vec<String> = (0..248).map(|n| format!("w{n}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    start_case("256 words", RUNTIME, &refs, false, out);
    start_case(
        "257 words",
        RUNTIME,
        &[&refs[..], &["one"]].concat(),
        false,
        out,
    );
    let database = [
        "-db",
        "shop",
        "-ld",
        "l",
        "-H",
        "h",
        "-S",
        "1",
        "-N",
        "TCP",
        "-U",
        "u",
        "-P",
        "p",
        "-pf",
        "f",
        "-dt",
        "d",
        "-ct",
        "c",
        "-1",
        "-RO",
        "-b",
        "-p",
        "{program}",
    ];
    start_case("a scratch database", RUNTIME, &database, true, out);
}

#[test]
fn a_command_becomes_the_words_that_start_the_runtime() {
    let mut out = String::new();
    placeholder_cases(&mut out);
    password_cases(&mut out);
    database_cases(&mut out);
    environment_cases(&mut out);
    limit_cases(&mut out);
    check("commands", &out);
}

/// OpenEdge on Windows reads a backslash in a parameter file in a way of its own, so there the
/// password is refused.
#[test]
fn a_password_with_a_backslash_is_quoted_or_refused() {
    let mut out = String::new();
    let words = ["-P", "c\\d"];
    start_case("backslash", RUNTIME, &words, false, &mut out);
    let wanted = if cfg!(windows) {
        "refused: A password with a backslash cannot be sent to OpenEdge on Windows."
    } else {
        "# parameter file: -P \"c~\\d\""
    };
    assert!(out.contains(wanted), "{out}");
}

#[test]
fn the_words_without_a_database_are_the_others() {
    let words = |text: &str| -> Vec<String> { text.split(' ').map(str::to_string).collect() };
    let mut out = String::new();
    for text in [
        "_progres -b -db shop -H host -S 20 -p {program}",
        "-db",
        "-1 -RO -b",
        "-ld l -N TCP -U u -P p -pf f -dt d -ct c",
        "ssh host docker exec -i c sh -c 'x -db y'",
    ] {
        let kept = without_database(&words(text));
        out.push_str(&format!("{text:?} -> {kept:?}\n"));
    }
    check("without-database", &out);
}

#[cfg(unix)]
#[test]
fn ssh_never_waits_for_a_password_that_nobody_can_type() {
    let mut out = String::new();
    for (case, program, extra) in [
        ("ssh", "bin/ssh", &["ana@db1"][..]),
        ("ssh-capital", "bin/Ssh", &["ana@db1"][..]),
        ("ssh-told", "bin/ssh", &["BatchMode=no", "ana@db1"][..]),
        ("not-ssh", "bin/tool", &["ana@db1"][..]),
    ] {
        let (mut connection, log) = connection(case, Access::ReadOnly);
        let work = log.parent().must("the folder").to_path_buf();
        let exe = named(&work, "real/exe");
        let options = work.join("options");
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = -o ]; then echo \"$1 $2\" > '{}'; shift 2; fi\nexec '{exe}' \"$@\"\n",
            options.display()
        );
        let wrapper = work.join(program);
        std::fs::create_dir_all(wrapper.parent().must("a folder")).must("a folder");
        std::fs::write(&wrapper, script).must("a script");
        let mut permissions = std::fs::metadata(&wrapper).must("the script").permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
        std::fs::set_permissions(&wrapper, permissions).must("the script");
        connection.command[0] = wrapper.display().to_string();
        connection
            .command
            .extend(extra.iter().map(|word| (*word).to_string()));
        let started = dialer().dial(&connection, &Cancel::default());
        assert!(started.is_ok(), "{case}: {:?}", started.map(|_| ()));
        let given = std::fs::read_to_string(&options).unwrap_or_default();
        let given = if given.trim().is_empty() {
            "(none)"
        } else {
            given.trim()
        };
        out.push_str(&format!("{case}: {given}\n"));
    }
    check("ssh", &out);
}

fn suggestions() -> Vec<(&'static str, Suggestion)> {
    let base = Suggestion {
        name: "shop".into(),
        dlc: "/opt/dlc/".into(),
        database: "/db/shop".into(),
        ..Suggestion::default()
    };
    let secret = Some("SHOP_PASSWORD".to_string());
    vec![
        ("local", base.clone()),
        (
            "windows",
            Suggestion {
                dlc: "C:\\dlc\\".into(),
                database: "C:\\db\\shop".into(),
                windows: true,
                ..base.clone()
            },
        ),
        (
            "a server with host and port",
            Suggestion {
                database: "shop".into(),
                host: Some("db1".into()),
                port: Some("20000".into()),
                user: Some("ana".into()),
                password_variable: secret.clone(),
                ..base.clone()
            },
        ),
        (
            "a server with a port only",
            Suggestion {
                database: "shop".into(),
                port: Some("20000".into()),
                ..base.clone()
            },
        ),
        (
            "a host without a port",
            Suggestion {
                host: Some("db1".into()),
                ..base.clone()
            },
        ),
        (
            "a container",
            Suggestion {
                container: Some("oe db".into()),
                database: "it's".into(),
                user: Some("ana".into()),
                password_variable: secret,
                ..base.clone()
            },
        ),
        (
            "a container without a password",
            Suggestion {
                container: Some("oe".into()),
                ..base
            },
        ),
    ]
}

#[test]
fn a_suggestion_becomes_a_command_that_a_person_can_check() {
    let mut out = String::new();
    for (name, suggestion) in suggestions() {
        out.push_str(&format!("## {name}\n{:#?}\n\n", suggest(&suggestion)));
    }
    let base = Suggestion {
        name: "shop".into(),
        dlc: "/opt/dlc".into(),
        database: "shop".into(),
        ..Suggestion::default()
    };
    let longest = "A".repeat(128);
    let too_long = "A".repeat(129);
    for variable in [
        "", "1BAD", "bad name", "bad-name", "_OK1", &longest, &too_long,
    ] {
        let suggestion = Suggestion {
            password_variable: Some(variable.to_string()),
            ..base.clone()
        };
        let command = suggest(&suggestion).command;
        let shown = if variable.len() > 20 {
            format!("{} characters", variable.len())
        } else {
            variable.to_string()
        };
        out.push_str(&format!("variable {shown:?}: {}\n", command.join(" ")));
    }
    check("suggest", &out);
}

/// The error of a start that fails, without the line that the test program itself prints.
fn dial_error(connection: &Connection) -> String {
    match dialer().dial(connection, &Cancel::default()) {
        Err(error) => error.to_string(),
        Ok(link) => panic!("the link started: {:?}", link.facts()),
    }
}

fn dial_text(connection: &Connection) -> String {
    without_header(&dial_error(connection))
}

/// The text without the line that the test program, which stands in for the runtime, prints first.
fn without_header(text: &str) -> String {
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| *line != "running 1 test")
        .collect();
    kept.join("\n").trim_end_matches('\n').to_string()
}

#[test]
fn a_runtime_that_breaks_the_protocol_loses_the_link() {
    let call = |link: &mut dyn Link, which: &str| match which {
        "rows" => format!("{:?}", link.rows(&second_page(), &Cancel::default())),
        "search" => format!(
            "{:?}",
            link.search(&SearchQuery::default(), &Cancel::default())
        ),
        "measure" => format!("{:?}", link.measure(&Cancel::default())),
        _ => format!("{:?}", link.run("x", &Cancel::default())),
    };
    let mut out = String::new();
    for (name, which) in [
        ("an error of the program", "rows"),
        ("a line that is not a frame", "search"),
        ("a line that is too long", "measure"),
        ("an answer that is too large", "run"),
    ] {
        let (connection, _) = connection_with(name, Access::Develop, "script-breaks.txt", &[]);
        let mut link = dialer()
            .dial(&connection, &Cancel::default())
            .must("the link starts");
        assert_eq!(link.facts().logical_name, "");
        let first = call(link.as_mut(), which);
        let second = call(link.as_mut(), which);
        out.push_str(&format!("## {name}\n{first}\n{second}\n\n"));
    }
    check("breaks", &out.replace("\\n\\nrunning 1 test", ""));
}

#[test]
fn a_runtime_that_starts_wrongly_is_no_start() {
    let said =
        "OpenEdge ended before it answered. Check the command; the details show what it printed.";
    for script in [
        "script-wrong-ready.txt",
        "script-wrong-hello.txt",
        "script-wrong-version.txt",
    ] {
        let (connection, _) = connection_with(script, Access::ReadOnly, script, &[]);
        assert_eq!(dial_text(&connection), said, "{script}");
    }
}

#[test]
fn an_answer_of_millions_of_bytes_is_read() {
    let (connection, _) = connection_with("large", Access::ReadOnly, "script-large.txt", &[]);
    let mut link = dialer()
        .dial(&connection, &Cancel::default())
        .must("the link starts");
    let dump = link.dump(&Cancel::default()).must("a large dump");
    assert_eq!(dump.len(), 40 * (60_000 + 1));
    let page = link
        .rows(&second_page(), &Cancel::default())
        .must("a large page");
    assert_eq!(page.rows.len(), 1);
}

#[test]
fn what_a_runtime_printed_before_it_ended_is_in_the_error() {
    let raw = |mode: &str| {
        let (connection, _) = connection_with(mode, Access::ReadOnly, "script.txt", &[mode]);
        dial_error(&connection)
    };
    let text = |mode: &str| without_header(&raw(mode));
    let details = |text: &str| text.split_once("\n\n").map(|(_, rest)| rest.to_string());
    // The header comes on the other output, so it takes the place of line 20 when it comes late.
    let lines = details(&raw("stderr-lines")).must("the details");
    let wanted: Vec<String> = (21..=30)
        .map(|number| format!("line {number}"))
        .chain(["y".repeat(400)])
        .collect();
    assert_eq!(lines.lines().count(), 12, "{lines}");
    assert!(
        without_header(&lines).ends_with(&wanted.join("\n")),
        "{lines}"
    );
    let flood = details(&raw("stderr-flood")).must("the details");
    assert_eq!(flood.lines().count(), 12);
    assert!(flood.lines().all(|line| line.len() <= 400));
    let flood = without_header(&flood);
    assert!(flood.ends_with("THE END"), "{}", flood.len());
    let last = details(&text("no-newline")).must("the details");
    assert_eq!(last, "last words without an end");
    let said =
        "OpenEdge ended before it answered. Check the command; the details show what it printed.";
    assert_eq!(text("half-frame"), said);
}

#[cfg(unix)]
#[test]
fn what_a_runtime_prints_late_is_still_in_the_error() {
    let (connection, _) = connection_with("late", Access::ReadOnly, "script.txt", &["stderr-late"]);
    let text = dial_text(&connection);
    assert!(text.ends_with("\n\nlate words"), "{text}");
}

#[cfg(target_os = "linux")]
#[test]
fn the_runtime_and_what_it_started_end_with_the_link() {
    let alive = |pid: &str| {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit(')')
                    .next()
                    .map(|rest| rest.trim_start().to_string())
            })
            .is_some_and(|rest| !rest.starts_with('Z'))
    };
    let (connection, log) = connection_with(
        "grandchild",
        Access::ReadOnly,
        "script.txt",
        &["grandchild"],
    );
    let link = dialer()
        .dial(&connection, &Cancel::default())
        .must("the link starts");
    let pid = std::fs::read_to_string(log.with_file_name("grandchild.pid")).must("the pid");
    assert!(alive(&pid), "the helper runs while the link lives");
    drop(link);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while alive(&pid) && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!alive(&pid), "the helper ends with the link");
}

#[test]
fn a_page_a_search_and_a_run_say_how_long_they_took() {
    let (connection, _) = connection_with("slow", Access::Develop, "script-slow.txt", &[]);
    let mut link = dialer()
        .dial(&connection, &Cancel::default())
        .must("the link starts");
    let cancel = Cancel::default();
    let spent = |milliseconds: u64| (250..8_000).contains(&milliseconds);
    assert!(spent(
        link.rows(&second_page(), &cancel).must("a page").elapsed_ms
    ));
    let query = SearchQuery::default();
    assert!(spent(
        link.search(&query, &cancel).must("a search").elapsed_ms
    ));
    assert!(spent(link.run("x", &cancel).must("a run").elapsed_ms));
    let before = std::time::SystemTime::now();
    let taken = link.measure(&cancel).must("a measure").taken_ms;
    let now = before
        .duration_since(std::time::UNIX_EPOCH)
        .must("the clock")
        .as_millis();
    assert!(i128::from(taken) >= i128::try_from(now).must("a time"));
    assert!(i128::from(taken) < i128::try_from(now).must("a time") + 60_000);
}

#[test]
fn a_long_text_in_another_code_page_is_read_from_a_whole_character() {
    let trailer = "\n.\nPSC\ncpstream=ISO8859-1\n.\n0000000000\n";
    for pad in 0..2 {
        let text = format!("{}{}{trailer}", "a".repeat(pad), "\u{e9}".repeat(700));
        let (mut connection, log) = connection_with("cut", Access::Develop, "script.txt", &[]);
        connection.access = Access::Develop;
        let mut link = dialer()
            .dial(&connection, &Cancel::default())
            .must("the link starts");
        link.load(&text, &Cancel::default()).ok();
        let logged = std::fs::read_to_string(&log).must("the log");
        assert!(logged.contains(&"%E9".repeat(700)), "pad {pad}");
    }
}

const OWN: &str = "OXSOWN";

/// Runs as the child of the test of the folder of the person: only then, with the words.
#[test]
fn own_folder_child() {
    let words: Vec<String> = std::env::args().collect();
    if !words
        .windows(2)
        .any(|pair| pair[0] == "--" && pair[1] == OWN)
    {
        return;
    }
    let (mut connection, _) = connection_with("own-child", Access::ReadOnly, "script.txt", &[]);
    connection.directory = None;
    connection.runtime_directory = None;
    let started = dialer().dial(&connection, &Cancel::default());
    std::process::exit(if started.is_ok() { 0 } else { 3 });
}

#[cfg(unix)]
#[test]
fn the_folder_of_the_person_is_made_and_kept_private() {
    use std::os::unix::fs::PermissionsExt;
    let base = folder("own");
    std::fs::remove_dir_all(&base).ok();
    std::fs::create_dir_all(&base).must("a folder");
    let ours = base.join("oxabl-schema");
    let mode = |path: &Path| {
        std::fs::metadata(path)
            .must("the folder")
            .permissions()
            .mode()
            & 0o777
    };
    let start = || {
        std::process::Command::new(std::env::current_exe().must("the test program"))
            .args(["own_folder_child", "--exact", "--nocapture", "--", OWN])
            .env("XDG_RUNTIME_DIR", &base)
            .status()
            .must("the child")
            .success()
    };
    std::fs::create_dir_all(&ours).must("a folder");
    std::fs::set_permissions(&ours, std::fs::Permissions::from_mode(0o755)).must("a mode");
    assert!(start(), "a folder that others may read");
    assert_eq!(mode(&ours), 0o700);
    std::fs::remove_dir_all(&ours).must("the folder");
    assert!(start(), "a folder that is not there");
    assert_eq!(mode(&ours), 0o700);
}

#[cfg(unix)]
#[test]
fn a_folder_that_others_can_write_in_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let (connection, _) = connection_with("open-folder", Access::ReadOnly, "script.txt", &[]);
    let work = folder("open-folder");
    std::fs::set_permissions(&work, std::fs::Permissions::from_mode(0o777)).must("a mode");
    let text = dial_text(&connection);
    assert!(text.contains("other users can write in it"), "{text}");
    std::fs::set_permissions(&work, std::fs::Permissions::from_mode(0o755)).must("a mode");
    assert!(dialer().dial(&connection, &Cancel::default()).is_ok());
}
