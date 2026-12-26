//! A stand-in for the ABL runtime and the program of `oxabl_schema_link`.
//!
//! It speaks the same protocol over a database in memory, read from a `.df`
//! file (`--df`) and rows in a text file (`--rows`: a table name and
//! `field=value` words, separated by tabs, values percent-encoded, a word
//! with no `=` for the unknown value). `-db NAME` names a database with no
//! tables; with neither, no database is connected and only a scratch one can
//! be made.
//!
//! `--line-delay MS` waits before each line, as a slow network does, and
//! `--fail-with LINE` prints the line (more than once for more lines) and
//! ends, as a runtime that cannot start.
//!
//! A test asks for faults with `--fault KIND@REQUEST`: `slow` waits a minute,
//! `crash` prints its arguments and ends the process, `garbage` sends a broken line, `half` sends half
//! a line and ends, `huge` sends a line that is too long. `REQUEST` is a
//! request kind such as `ROWS`, or `START`.
//!
//! `--state DIR` keeps the database there after each change, so a new run
//! sees it. A script for `RUN` knows `CREATE <table> field=value ...`, with or
//! without a period at the end, and fails when a line that is not indented
//! starts with `RETURN ERROR`.

mod data;
mod filter;
mod measure;
mod names;
mod requests;
mod storage;
mod wire;

use std::io::{BufRead, Read, Write};
use std::time::Duration;

use data::Database;
use wire::{LINE_BYTES_MAX, Out, Request, encode};

/// The most bytes of the text of one request.
const TEXT_BYTES_MAX: usize = 256 * 1024 * 1024;
const SLOW: Duration = Duration::from_secs(60);
const HUGE_BYTES: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FaultKind {
    Slow,
    Crash,
    Garbage,
    Half,
    Huge,
}

#[derive(Debug, Default)]
struct Options {
    df: Option<String>,
    rows: Option<String>,
    database: Option<String>,
    program: Option<String>,
    program_bytes: Option<usize>,
    version: Option<String>,
    table_range: Option<usize>,
    state: Option<String>,
    faults: Vec<(FaultKind, String)>,
    /// Whether `proutil` is missing, as on a machine with a client only.
    no_proutil: bool,
    /// Reads a page of filtered rows by the index of a filtered field.
    index_by_filter: bool,
    /// The wait before each line that the fake writes.
    line_delay: Duration,
    /// Lines that the fake prints at its start before it ends with code 2,
    /// as a runtime or a command that fails.
    fail_with: Vec<String>,
}

fn fault(text: &str) -> Option<(FaultKind, String)> {
    let (kind, at) = text.split_once('@')?;
    let kind = match kind {
        "slow" => FaultKind::Slow,
        "crash" => FaultKind::Crash,
        "garbage" => FaultKind::Garbage,
        "half" => FaultKind::Half,
        "huge" => FaultKind::Huge,
        _ => return None,
    };
    Some((kind, at.to_string()))
}

fn options(args: &[String]) -> Options {
    let mut options = Options::default();
    let mut words = args.iter();
    while let Some(word) = words.next() {
        let mut next = || words.next().cloned();
        match word.as_str() {
            "--df" => options.df = next(),
            "--rows" => options.rows = next(),
            "-db" => options.database = next(),
            "-p" => options.program = next(),
            "--program-bytes" => options.program_bytes = next().and_then(|n| n.parse().ok()),
            "--version" => options.version = next(),
            "--table-range" => options.table_range = next().and_then(|n| n.parse().ok()),
            "--state" => options.state = next(),
            "--fault" => options.faults.extend(next().as_deref().and_then(fault)),
            "--no-proutil" => options.no_proutil = true,
            "--index-by-filter" => options.index_by_filter = true,
            "--line-delay" => {
                let millis = next().and_then(|n| n.parse().ok()).unwrap_or(0);
                options.line_delay = Duration::from_millis(millis);
            }
            "--fail-with" => options.fail_with.extend(next()),
            _ => {}
        }
    }
    options
}

struct State {
    args: Vec<String>,
    /// The folder of the scratch database, kept on disk between two runs.
    scratch: Option<std::path::PathBuf>,
    options: Options,
    database: Option<Database>,
    read_only: bool,
}

fn saved(options: &Options, file: &str) -> Option<String> {
    let path = std::path::Path::new(options.state.as_deref()?).join(file);
    std::fs::read_to_string(path).ok()
}

/// Keeps the database in the `--state` folder, so that a new run sees a change.
fn save(options: &Options, database: &Database) {
    let Some(folder) = options.state.as_deref().map(std::path::Path::new) else {
        return;
    };
    std::fs::create_dir_all(folder).ok();
    std::fs::write(folder.join("fake.df"), database.dump()).ok();
    std::fs::write(folder.join("fake.rows"), database.rows_text()).ok();
}

fn open(options: &Options) -> Result<Option<Database>, String> {
    let name = options.database.as_deref().map_or("fake", |path| {
        std::path::Path::new(path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("fake")
    });
    if let (Some(schema), Some(rows)) = (saved(options, "fake.df"), saved(options, "fake.rows")) {
        let mut database = Database::from_df(name, &schema);
        database.insert_text(&rows)?;
        return Ok(Some(database));
    }
    let mut database = match (&options.df, &options.database) {
        (Some(path), _) => {
            let text =
                std::fs::read_to_string(path).map_err(|error| format!("** {path}: {error}"))?;
            Database::from_df(name, &text)
        }
        (None, Some(_)) => Database::new(name, oxabl_schema::Schema::empty()),
        (None, None) => return Ok(None),
    };
    if let Some(path) = &options.rows {
        let text = std::fs::read_to_string(path).map_err(|error| format!("** {path}: {error}"))?;
        database.insert_text(&text)?;
    }
    database.index_by_filter = options.index_by_filter;
    Ok(Some(database))
}

/// Runs the fake over `input` and `output` and gives its exit code.
pub fn serve(args: &[String], mut input: impl BufRead, output: impl Write) -> i32 {
    let options = options(args);
    let mut out = Out {
        writer: output,
        delay: options.line_delay,
    };
    if !options.fail_with.is_empty() {
        let text = options.fail_with.join("\n");
        return if out.raw(format!("{text}\n").as_bytes()).is_ok() {
            2
        } else {
            1
        };
    }
    if let Some(bytes) = options.program_bytes {
        let mut program = vec![0; bytes.min(TEXT_BYTES_MAX)];
        if input.read_exact(&mut program).is_err() {
            return 2;
        }
    } else if let Some(program) = &options.program {
        if !std::path::Path::new(program).is_file() {
            let shown = out.raw(format!("** \"{program}\" was not found. (293)\n").as_bytes());
            return if shown.is_ok() { 2 } else { 1 };
        }
    }
    let database = match open(&options) {
        Ok(database) => database,
        Err(text) => {
            return if out.raw(format!("{text}\n").as_bytes()).is_ok() {
                2
            } else {
                1
            };
        }
    };
    let mut state = State {
        args: args.to_vec(),
        scratch: None,
        options,
        database,
        read_only: true,
    };
    run(&mut state, &mut input, &mut out).unwrap_or(1)
}

fn read_line(input: &mut impl BufRead) -> Option<String> {
    let mut line = Vec::new();
    let read = input
        .by_ref()
        .take(LINE_BYTES_MAX as u64 + 1)
        .read_until(b'\n', &mut line);
    match read {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(
            String::from_utf8_lossy(&line)
                .trim_end_matches(['\n', '\r'])
                .to_string(),
        ),
    }
}

/// Applies a fault; `Some` is the exit code when the fake must end.
fn apply(state: &State, at: &str, out: &mut Out<impl Write>) -> Result<Option<i32>, ()> {
    let Some((kind, _)) = state.options.faults.iter().find(|(_, when)| when == at) else {
        return Ok(None);
    };
    match kind {
        FaultKind::Slow => std::thread::sleep(SLOW),
        FaultKind::Crash => {
            let words = state.args.join(" ");
            out.raw(format!("** The runtime ended. Its words: {words}\n").as_bytes())?;
            return Ok(Some(3));
        }
        FaultKind::Garbage => out.raw(b"OXS1\tok\t%zz\n")?,
        FaultKind::Half => {
            out.raw(b"OXS1\tFIELD\tha")?;
            return Ok(Some(0));
        }
        FaultKind::Huge => {
            let mut line = b"OXS1\tTEXT\t".to_vec();
            line.resize(HUGE_BYTES, b'x');
            line.push(b'\n');
            out.raw(&line)?;
        }
    }
    Ok(None)
}

fn run(state: &mut State, input: &mut impl BufRead, out: &mut Out<impl Write>) -> Result<i32, ()> {
    if let Some(code) = apply(state, "START", out)? {
        return Ok(code);
    }
    out.send("READY", &[])?;
    while let Some(line) = read_line(input) {
        let Some(request) = Request::parse(&line) else {
            out.send("ERROR", &["not a request"])?;
            return Ok(1);
        };
        if let Some(code) = apply(state, &request.kind, out)? {
            return Ok(code);
        }
        if request.kind == "QUIT" {
            end_scratch(state, request.field(0) == "keep");
            out.send("BYE", &[])?;
            return Ok(0);
        }
        if !answer(state, &request, input, out)? {
            return Ok(1);
        }
    }
    end_scratch(state, false);
    Ok(0)
}

/// Answers one request; false when the fake must end.
fn answer(
    state: &mut State,
    request: &Request,
    input: &mut impl BufRead,
    out: &mut Out<impl Write>,
) -> Result<bool, ()> {
    match request.kind.as_str() {
        "HELLO" => {
            state.read_only = request.field(1) != "develop";
            out.send("HELLO", &["1", &encode(request.field(0))])?;
        }
        "SCRATCH" => scratch(state, request, out)?,
        "ACTIVATE" | "MOVE" => storage_request(state, request, out)?,
        "LOAD" | "RUN" => {
            let Some(text) = read_text(input) else {
                out.send("ERROR", &["the text of the request is broken"])?;
                return Ok(false);
            };
            change(state, &request.kind, &text, out)?;
        }
        "FACTS" | "DUMP" | "ROWS" | "SEARCH" | "MEASURE" => {
            let table_range = state.options.table_range.unwrap_or(usize::MAX);
            let version = state
                .options
                .version
                .clone()
                .unwrap_or_else(|| "12.8.9".into());
            let Some(database) = state.database.as_mut() else {
                out.refuse("No database is connected.")?;
                return Ok(true);
            };
            match request.kind.as_str() {
                "FACTS" => facts(database, &version, table_range, out)?,
                "DUMP" => dump(database, out)?,
                "ROWS" => requests::rows(database, request, out)?,
                "SEARCH" => requests::search(database, request, out)?,
                _ => measure::measure(database, table_range, out)?,
            }
        }
        other => {
            out.send("ERROR", &[&encode(&format!("unknown request {other}"))])?;
            return Ok(false);
        }
    }
    Ok(true)
}

/// Builds an index or moves a table or index, or gives the `proutil` line
/// when the fake plays a machine with a client only.
fn storage_request(
    state: &mut State,
    request: &Request,
    out: &mut Out<impl Write>,
) -> Result<(), ()> {
    if state.read_only {
        return out.refuse("The connection is read-only.");
    }
    let no_proutil = state.options.no_proutil;
    let Some(database) = state.database.as_mut() else {
        return out.refuse("No database is connected.");
    };
    let (table, index, area) = (request.field(0), request.field(1), request.field(2));
    let words = match (request.kind.as_str(), index) {
        ("ACTIVATE", _) => format!("idxactivate {table}.{index}"),
        (_, "") => format!("tablemove {table} {area}"),
        _ => format!("idxmove {table}.{index} {area}"),
    };
    if no_proutil {
        let line = format!("proutil {} -C {words}", database.name);
        return out.send("OK", &["person", &encode(&line)]);
    }
    let done = if request.kind == "ACTIVATE" {
        database.activate(table, index)
    } else {
        database.move_to(table, (!index.is_empty()).then_some(index), area)
    };
    if done.is_ok() && state.scratch.is_none() {
        save(&state.options, database);
    }
    match done {
        Ok(()) => out.send("OK", &[]),
        Err(problem) => out.refuse(&problem),
    }
}

/// The temp-tables that a program defines. The fake keeps no rows of them.
fn temp_tables(text: &str) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    words
        .windows(3)
        .filter(|w| w[0].eq_ignore_ascii_case("DEFINE") && w[1].eq_ignore_ascii_case("TEMP-TABLE"))
        .map(|w| w[2].trim_end_matches('.').to_string())
        .collect()
}

fn read_text(input: &mut impl BufRead) -> Option<String> {
    let mut text = String::new();
    loop {
        let request = Request::parse(&read_line(input)?)?;
        match request.kind.as_str() {
            "END" => return Some(text),
            "TEXT" => {
                text.push_str(request.field(0));
                text.push('\n');
            }
            "PART" => text.push_str(request.field(0)),
            _ => return None,
        }
        if text.len() > TEXT_BYTES_MAX {
            return None;
        }
    }
}

fn scratch(state: &mut State, request: &Request, out: &mut Out<impl Write>) -> Result<(), ()> {
    if state.database.is_some() {
        return out.refuse("A scratch database needs a session with no database.");
    }
    let root = match request.field(0) {
        "" => std::env::temp_dir(),
        root => std::path::PathBuf::from(root),
    };
    let folder = root.join(request.field(1));
    let schema = std::fs::read_to_string(folder.join("scratch.df")).unwrap_or_default();
    let mut database = Database::from_df("scratch", &schema);
    let rows = std::fs::read_to_string(folder.join("scratch.rows")).unwrap_or_default();
    if let Err(problem) = database.insert_text(&rows) {
        return out.refuse(&problem);
    }
    if std::fs::create_dir_all(&folder).is_err() {
        return out.refuse("The scratch folder cannot be made.");
    }
    state.database = Some(database);
    state.scratch = Some(folder);
    out.send("OK", &[])
}

/// Keeps the scratch database for the next run, or removes it.
fn end_scratch(state: &mut State, keep: bool) {
    let (Some(folder), Some(database)) = (state.scratch.take(), &state.database) else {
        return;
    };
    if keep {
        std::fs::write(folder.join("scratch.df"), database.dump()).ok();
        std::fs::write(folder.join("scratch.rows"), database.rows_text()).ok();
    } else {
        std::fs::remove_dir_all(&folder).ok();
    }
}

fn facts(
    database: &Database,
    version: &str,
    range: usize,
    out: &mut Out<impl Write>,
) -> Result<(), ()> {
    let range = if range == usize::MAX {
        "?".to_string()
    } else {
        format!("={range}")
    };
    out.send(
        "FACT",
        &["logical_name", &format!("={}", encode(&database.name))],
    )?;
    out.send(
        "FACT",
        &["openedge_version", &format!("={}", encode(version))],
    )?;
    out.send("FACT", &["block_bytes", "=8192"])?;
    out.send("FACT", &["codepage", "=UTF-8"])?;
    out.send("FACT", &["collation", "=BASIC"])?;
    out.send("FACT", &["table_range", &range])?;
    out.send("FACT", &["index_range", &range])?;
    out.send("OK", &[])
}

fn dump(database: &Database, out: &mut Out<impl Write>) -> Result<(), ()> {
    for line in database.dump().lines() {
        out.send("TEXT", &[&encode(line)])?;
    }
    out.send("OK", &[])
}

fn change(state: &mut State, kind: &str, text: &str, out: &mut Out<impl Write>) -> Result<(), ()> {
    if state.read_only {
        return out.refuse("The connection is read-only.");
    }
    let Some(database) = state.database.as_mut() else {
        return out.refuse("No database is connected.");
    };
    if kind == "LOAD" {
        let loaded = database.load(text);
        if state.scratch.is_none() {
            save(&state.options, database);
        }
        return match loaded {
            Ok(()) => out.send("OK", &[]),
            Err(problems) => out.refuse(&problems),
        };
    }
    if let Some(problem) = names::unknown_name(database, text) {
        out.send("TEXT", &[&encode(&format!("** {problem}"))])?;
        return out.send("OK", &["no"]);
    }
    let temp_tables = temp_tables(text);
    let mut created = 0usize;
    for line in text.lines() {
        if line.to_uppercase().starts_with("RETURN ERROR") {
            out.send("TEXT", &[&encode("** The program returned an error.")])?;
            return out.send("OK", &["no"]);
        }
        let mut words = line.split_whitespace();
        if words
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("CREATE"))
        {
            let table = words.next().unwrap_or_default().trim_end_matches('.');
            if temp_tables
                .iter()
                .any(|temp| temp.eq_ignore_ascii_case(table))
            {
                continue;
            }
            let words: Vec<&str> = words
                .map(|word| word.trim_end_matches('.'))
                .filter(|word| !word.is_empty())
                .collect();
            if let Err(problem) = database.insert(table, &words) {
                out.send("TEXT", &[&encode(&problem)])?;
                return out.send("OK", &["no"]);
            }
            created += 1;
        }
    }
    database.commits += 1;
    if state.scratch.is_none() {
        save(&state.options, database);
    }
    out.send("TEXT", &[&encode(&format!("{created} rows created"))])?;
    out.send("OK", &["yes"])
}
