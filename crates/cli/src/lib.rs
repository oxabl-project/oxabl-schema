//! The command line: the server with no window, the stdio bridge, and
//! commands that do one thing and print the answer.
//!
//! Exit codes: 0 when it worked, 1 when `check` finds a problem or `migrate`
//! a change that it cannot make, 2 when the command could not run.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use oxabl_schema_api::{
    ChangeKind, Command, Failure, FailureKind, FilterOp, Finding, FindingLevel, ImportMode,
    ObjectChange, ObjectKind, ObjectName, Reply, Risk, RowFilter, RowPage, RowQuery, SchemaChanges,
    SchemaSummary, VersionInfo, VersionRef,
};
use oxabl_schema_engine::{Client, MemoryShelf, Parts, RealWorld};
use oxabl_schema_link::AblDialer;
use oxabl_schema_mcp::bridge::{self, BridgeOptions};
use oxabl_schema_mcp::{
    DEFAULT_PORT, Develop, FOLDERS_MAX, Permissions, Server, ServerOptions, token,
};
use oxabl_schema_store::{FileShelf, Limits, ReadShelf};
use serde::Serialize;

/// What `main` does next.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Opens the window, with this file.
    Window(Option<PathBuf>),
    Exit(u8),
}

pub const EXIT_OK: u8 = 0;
pub const EXIT_PROBLEM: u8 = 1;
pub const EXIT_ERROR: u8 = 2;

/// The most arguments that the command line reads.
const ARGUMENTS_MAX: usize = 64;
/// The project in memory that a command on a `.df` file uses.
const MEMORY_PROJECT: &str = "schema.oxs";

pub const USAGE: &str = "\
Usage:
  oxabl-schema [FILE]                 Open the window. FILE is a project (.oxs) or a .df file.
  oxabl-schema serve [FILE] [--port N] [--allow edit,database,rows,programs] [--allow-folder DIR]...
                    [--connection NAME]... [--force] [--add | --replace]
                                      Run the MCP server with no window.
  oxabl-schema mcp-stdio [--url URL]  Connect an MCP client that speaks stdio to the app.
  oxabl-schema summary FILE           Count the tables, fields and indexes.
  oxabl-schema diff A B               Show the changes from A to B.
  oxabl-schema migrate A B --out DIR  Write the migration from A to B.
                                      Exit 1 on a change that it cannot make.
  oxabl-schema check FILE             List the findings. Exit 1 on a problem.
  oxabl-schema import PROJECT DF [--force] [--add | --replace]
                                      Put a .df file in the working copy of a project.
  oxabl-schema export PROJECT OUT.df [--version V]
  oxabl-schema report FILE OUT.html [--version V] [--findings]
                                      Write the schema as one web page.
  oxabl-schema log PROJECT            List the versions.
  oxabl-schema commit PROJECT -m MESSAGE [--tag TAG]
  oxabl-schema rows CONNECTION TABLE [--where \"FIELD OP VALUE\"]... [--fields A,B] [--index I] [--limit N]
                                      Read rows of a saved database connection.

A and B are .df files, or with --project P: draft, head, empty, a version number or a tag.
OP is =, begins, contains, > or <, or unknown with no value. Give --where up to 8 times.
--force replaces a working copy that has changes. --json prints JSON.
--add puts the objects of a .df file in the working copy and removes nothing. --replace makes it
equal to the file. One of them is needed when the file would remove a table, a field or an index.
Exit codes: 0 done, 1 check found a problem or migrate cannot make a change, 2 error.
On Windows, oxabl-schema opens the window and oxabl-schema-cli runs the commands.";

struct Arguments {
    positional: Vec<String>,
    options: Vec<(String, String)>,
    json: bool,
    force: bool,
    mode: ImportMode,
}

/// Reads the arguments after the program name and runs a command.
#[must_use]
pub fn run(arguments: &[OsString]) -> Outcome {
    let Some(first) = arguments.first() else {
        return Outcome::Window(None);
    };
    let command = first.to_string_lossy();
    let rest = &arguments[1..];
    let result = match command.as_ref() {
        "-h" | "--help" | "help" => print_text(&format!("{USAGE}\n")).map(|()| EXIT_OK),
        "-V" | "--version" => {
            let version = env!("CARGO_PKG_VERSION");
            print_text(&format!("oxabl-schema {version}\n")).map(|()| EXIT_OK)
        }
        "serve" => parse("serve", rest).and_then(|args| serve(&args)),
        "mcp-stdio" => parse("mcp-stdio", rest).and_then(|args| stdio(&args)),
        "summary" | "diff" | "migrate" | "check" | "import" | "export" | "report" | "log"
        | "commit" | "rows" => parse(&command, rest).and_then(|args| one_shot(&command, &args)),
        other if other.starts_with('-') => Err(format!("{other} is not an option.")),
        _ if rest.is_empty() => return Outcome::Window(Some(PathBuf::from(first))),
        _ => Err("Give one file to open. See oxabl-schema --help.".into()),
    };
    match result {
        Ok(code) => Outcome::Exit(code),
        Err(message) => {
            say(&format!("oxabl-schema: {message}"));
            Outcome::Exit(EXIT_ERROR)
        }
    }
}

fn one_shot(command: &str, args: &Arguments) -> Result<u8, String> {
    match command {
        "summary" => summary(args),
        "diff" => diff(args),
        "migrate" => migrate(args),
        "check" => check(args),
        "import" => import(args),
        "export" => export(args),
        "report" => report(args),
        "log" => log(args),
        "rows" => rows(args),
        _ => commit(args),
    }
}

/// The options that a command takes: those with a value, and those without one.
fn options_of(command: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match command {
        "serve" => (
            &["--port", "--allow", "--allow-folder", "--connection"],
            &["--force", "--add", "--replace"],
        ),
        "mcp-stdio" => (&["--url"], &[]),
        "diff" => (&["--project"], &["--json"]),
        "migrate" => (&["--project", "--out"], &["--json"]),
        "import" => (&[], &["--json", "--force", "--add", "--replace"]),
        "export" => (&["--version"], &["--json"]),
        "report" => (&["--version"], &["--json", "--findings"]),
        "commit" => (&["-m", "--tag"], &["--json"]),
        "rows" => (&["--where", "--fields", "--index", "--limit"], &["--json"]),
        _ => (&[], &["--json"]),
    }
}

/// Every option of every command, to tell a wrong place from a wrong word.
const OPTIONS: [&str; 20] = [
    "--add",
    "--allow",
    "--allow-folder",
    "--connection",
    "--fields",
    "--findings",
    "--force",
    "--index",
    "--json",
    "--limit",
    "--message",
    "--out",
    "--port",
    "--project",
    "--replace",
    "--tag",
    "--url",
    "--version",
    "--where",
    "-m",
];

fn parse(command: &str, raw: &[OsString]) -> Result<Arguments, String> {
    if raw.len() > ARGUMENTS_MAX {
        return Err("There are too many arguments.".into());
    }
    let (valued, plain) = options_of(command);
    let mut args = Arguments {
        positional: Vec::new(),
        options: Vec::new(),
        json: false,
        force: false,
        mode: ImportMode::Ask,
    };
    let mut words = raw.iter().map(|word| word.to_string_lossy().into_owned());
    while let Some(word) = words.next() {
        let name = if word == "--message" { "-m" } else { &word };
        if valued.contains(&name) {
            let value = words
                .next()
                .ok_or_else(|| format!("{word} needs a value."))?;
            args.options.push((name.to_string(), value));
        } else if plain.contains(&name) {
            match name {
                "--json" => args.json = true,
                "--force" => args.force = true,
                "--add" | "--replace" if args.mode != ImportMode::Ask => {
                    return Err("Give --add or --replace, not both.".into());
                }
                "--add" => args.mode = ImportMode::Add,
                "--replace" => args.mode = ImportMode::Replace,
                _ => args.options.push((word, String::new())),
            }
        } else if OPTIONS.contains(&name) {
            return Err(format!(
                "{command} does not take {word}. See oxabl-schema --help."
            ));
        } else if word.starts_with('-') && word.len() > 1 {
            return Err(format!("{word} is not an option. See oxabl-schema --help."));
        } else {
            args.positional.push(word);
        }
    }
    Ok(args)
}

impl Arguments {
    fn option(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn all(&self, name: &str) -> impl Iterator<Item = &str> {
        let name = name.to_string();
        self.options
            .iter()
            .filter(move |(key, _)| *key == name)
            .map(|(_, value)| value.as_str())
    }

    fn files(&self, count: usize, usage: &str) -> Result<&[String], String> {
        if self.positional.len() == count {
            Ok(&self.positional)
        } else {
            Err(format!("Usage: oxabl-schema {usage}"))
        }
    }
}

/// Where a command keeps its projects.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Projects {
    /// In memory, for a command on `.df` files.
    Memory,
    /// In files that the command opens and never changes.
    Read,
    /// In files that the command may repair and write.
    Write,
}

fn real_client(projects: Projects) -> Client {
    let limits = Limits::default();
    let shelf: Box<dyn oxabl_schema_store::Shelf> = match projects {
        Projects::Memory => Box::new(MemoryShelf::new()),
        Projects::Read => Box::new(ReadShelf { limits }),
        Projects::Write => Box::new(FileShelf { limits }),
    };
    Client::start(Parts {
        world: Box::new(RealWorld::new()),
        shelf,
        dialer: Box::new(AblDialer::new()),
    })
}

fn call(client: &Client, command: Command) -> Result<Reply, String> {
    client
        .call(command)
        .map_err(|failure: Failure| failure.message)
}

/// [`call`] that tells what to add to the command when an import would remove objects.
fn call_import(client: &Client, command: Command) -> Result<Reply, String> {
    client.call(command).map_err(|failure: Failure| {
        if failure.kind == FailureKind::Removes {
            format!("{} Use --add or --replace.", failure.message)
        } else {
            failure.message
        }
    })
}

/// Tells on the error stream what a load did not keep, so that no output of a command changes.
fn say_not_kept(reply: &Reply) {
    let notes = match reply {
        Reply::Project(Some(project)) => [project.not_kept.as_deref(), None],
        Reply::Changes(changes) => [changes.not_kept.as_deref(), changes.not_stored.as_deref()],
        _ => [None, None],
    };
    for note in notes.into_iter().flatten() {
        say(note);
    }
}

fn is_df(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("df"))
}

/// Tells on the error stream what the open of a project repaired in its file.
fn say_repaired(reply: &Reply) {
    if let Reply::Project(Some(project)) = reply
        && let Some(repaired) = &project.repaired
    {
        say(repaired);
    }
}

/// Opens the project file of `path`, and says what that repaired.
fn open_project(client: &Client, path: &str) -> Result<Reply, String> {
    let reply = call(
        client,
        Command::OpenProject {
            path: path.to_string(),
        },
    )?;
    say_repaired(&reply);
    Ok(reply)
}

/// A client with `file` open: a project, or a `.df` file in a project in memory. A command that
/// saves nothing, `writes` false, never changes the file: a damaged one fails the command.
fn open(file: &str, writes: bool) -> Result<Client, String> {
    if is_df(file) {
        let client = real_client(Projects::Memory);
        let command = Command::CreateProject {
            path: MEMORY_PROJECT.into(),
            df: Some(file.to_string()),
        };
        say_not_kept(&call(&client, command)?);
        return Ok(client);
    }
    let client = real_client(if writes {
        Projects::Write
    } else {
        Projects::Read
    });
    say_not_kept(&open_project(&client, file)?);
    Ok(client)
}

fn print_json(value: &impl Serialize) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    print_text(&format!("{text}\n"))
}

/// Writes the answer of a command. A reader that went away wants no more of it.
fn print_text(text: &str) -> Result<(), String> {
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => {
            Err(format!("The output cannot be written: {error}"))
        }
        _ => Ok(()),
    }
}

/// Adds one line to `text`. Names and messages come from files, so a control
/// character in them, which a terminal would obey, becomes a space.
fn add_line(text: &mut String, line: &str) {
    text.extend(line.chars().map(|c| if c.is_control() { ' ' } else { c }));
    text.push('\n');
}

fn serve(args: &Arguments) -> Result<u8, String> {
    if args.positional.len() > 1 {
        return Err(
            "Usage: oxabl-schema serve [FILE] [--port N] [--allow LIST] [--allow-folder DIR] \
             [--connection NAME]"
                .into(),
        );
    }
    let port = match args.option("--port") {
        Some(port) => port
            .parse::<u16>()
            .map_err(|_| format!("{port} is not a port."))?,
        None => DEFAULT_PORT,
    };
    let permissions = Permissions::parse(args.option("--allow").unwrap_or(""))?;
    let folders = allowed_folders(args)?;
    let client = real_client(Projects::Write);
    if let Some(file) = args.positional.first() {
        open_for_serve(&client, file, args.force, args.mode)?;
    }
    let token_path = token::default_path().ok_or("The configuration directory is not known.")?;
    let secret = token::load_or_create(&token_path)
        .map_err(|error| format!("{}: {error}", token_path.display()))?;
    let options = ServerOptions {
        port,
        token: secret,
        permissions,
    };
    let mut server = Server::start(client, options)
        .map_err(|error| format!("The server did not start on port {port}: {error}"))?;
    let address = token::address_path(&token_path);
    server
        .publish_address(address.clone())
        .map_err(|error| format!("{}: {error}", address.display()))?;
    server.set_folders(folders.clone());
    let develop: Vec<String> = args.all("--connection").map(str::to_string).collect();
    server.set_develop(Develop::new(&develop));
    let mut out = std::io::stdout();
    let mut notice = format!(
        "MCP server: {}\nToken file: {}\nAllowed: {permissions}\n",
        server.url(),
        token_path.display()
    );
    for folder in &folders {
        notice.push_str(&format!("Folder: {}\n", folder.display()));
    }
    for name in &develop {
        notice.push_str(&format!("Develop connection: {name}\n"));
    }
    out.write_all(notice.as_bytes())
        .and_then(|()| out.flush())
        .ok();
    wait_for_stop(&server)?;
    drop(server);
    Ok(EXIT_OK)
}

/// Writes to the error stream, also when nobody reads it.
fn say(message: &str) {
    let mut text = String::new();
    for line in message.lines() {
        add_line(&mut text, line);
    }
    std::io::stderr().write_all(text.as_bytes()).ok();
}

/// How often serve looks for Ctrl+C.
const STOP_POLL: std::time::Duration = std::time::Duration::from_millis(100);

/// Waits for Ctrl+C. When an assistant changes a database then, waits for that to end, and a
/// second Ctrl+C stops it.
fn wait_for_stop(server: &Server) -> Result<(), String> {
    let asked = Arc::new(AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        signal_hook::flag::register(signal, Arc::clone(&asked))
            .map_err(|error| format!("Ctrl+C cannot be caught: {error}"))?;
    }
    let mut waiting = false;
    // The loop ends at Ctrl+C, or when what an assistant runs ends after one.
    loop {
        std::thread::sleep(STOP_POLL);
        if !asked.swap(false, Ordering::AcqRel) {
            if waiting && server.running().is_empty() {
                return Ok(());
            }
            continue;
        }
        if waiting {
            server.stop_running();
            say("Stopped what the assistant ran.");
            return Ok(());
        }
        let running = server.running();
        if running.is_empty() {
            return Ok(());
        }
        say(&format!(
            "Waiting for {} to end. Press Ctrl+C again to stop it now.",
            running.join(", ")
        ));
        waiting = true;
    }
}

/// Stops before a `.df` file replaces a working copy whose changes no version holds.
fn refuse_unless_forced(client: &Client, force: bool) -> Result<(), String> {
    let Reply::Project(Some(project)) = call(client, Command::Project)? else {
        return Ok(());
    };
    if project.changed_objects == 0 || force {
        return Ok(());
    }
    Err(format!(
        "The working copy of {} has {} changed objects that no version holds. Keep them with \
         commit, or add --force to replace them.",
        project.name, project.changed_objects
    ))
}

/// The folders of `--allow-folder`, each one a folder that is there.
fn allowed_folders(args: &Arguments) -> Result<Vec<PathBuf>, String> {
    let mut folders = Vec::new();
    for given in args.all("--allow-folder") {
        let folder = oxabl_schema_mcp::real_path(Path::new(given))
            .ok()
            .filter(|folder| folder.is_dir())
            .ok_or_else(|| format!("{given} is not a folder."))?;
        folders.push(folder);
    }
    if folders.len() > FOLDERS_MAX {
        return Err(format!(
            "Give at most {FOLDERS_MAX} folders with --allow-folder."
        ));
    }
    Ok(folders)
}

fn open_for_serve(
    client: &Client,
    file: &str,
    force: bool,
    mode: ImportMode,
) -> Result<(), String> {
    if !is_df(file) {
        say_not_kept(&open_project(client, file)?);
        return Ok(());
    }
    let project = Path::new(file).with_extension("oxs");
    let project_path = project.to_string_lossy();
    let command = if project.exists() {
        open_project(client, &project_path)?;
        refuse_unless_forced(client, force)?;
        Command::ImportDf {
            path: file.to_string(),
            mode,
        }
    } else {
        Command::CreateProject {
            path: project_path.into_owned(),
            df: Some(file.to_string()),
        }
    };
    say_not_kept(&call_import(client, command)?);
    Ok(())
}

fn stdio(args: &Arguments) -> Result<u8, String> {
    if !args.positional.is_empty() {
        return Err("Usage: oxabl-schema mcp-stdio [--url URL]".into());
    }
    let token_path = token::default_path().ok_or("The configuration directory is not known.")?;
    let url = args
        .option("--url")
        .map(str::to_string)
        .or_else(|| token::read_address(&token::address_path(&token_path)))
        .unwrap_or_else(|| format!("http://127.0.0.1:{DEFAULT_PORT}/mcp"));
    let secret = token::load_or_create(&token_path)
        .map_err(|error| format!("{}: {error}", token_path.display()))?;
    let options = BridgeOptions { url, token: secret };
    let input = std::io::stdin().lock();
    bridge::run(&options, input, Box::new(std::io::stdout())).map_err(|error| error.to_string())?;
    Ok(EXIT_OK)
}

fn summary(args: &Arguments) -> Result<u8, String> {
    let file = &args.files(1, "summary FILE")?[0];
    let client = open(file, false)?;
    let Reply::Summary(summary) = call(
        &client,
        Command::Summary {
            version: VersionRef::Draft,
        },
    )?
    else {
        return Err("The app gave no summary.".into());
    };
    if args.json {
        print_json(&summary)?;
    } else {
        print_text(&summary_text(&summary))?;
    }
    Ok(EXIT_OK)
}

fn summary_text(summary: &SchemaSummary) -> String {
    let mut text = format!(
        "{} tables, {} fields, {} indexes, {} sequences\n",
        summary.tables.len(),
        summary.field_count,
        summary.index_count,
        summary.sequences.len()
    );
    let width = summary
        .tables
        .iter()
        .map(|table| table.name.len())
        .max()
        .unwrap_or(0);
    for table in &summary.tables {
        let area = table.area.as_deref().unwrap_or("");
        let line = format!(
            "  {:width$}  {:>4} fields  {:>3} indexes  {area}",
            table.name, table.field_count, table.index_count
        );
        add_line(&mut text, &line);
    }
    text
}

/// The client and the two versions of `diff` and `migrate`.
fn pair(args: &Arguments, usage: &str) -> Result<(Client, VersionRef, VersionRef), String> {
    let files = args.files(2, usage)?;
    let project = args.option("--project");
    let to_ref = |text: &str| {
        if project.is_none() && !is_df(text) {
            return Err(format!(
                "{text} is not a .df file. Name a project with --project."
            ));
        }
        Ok(oxabl_schema_mcp::version_ref(text))
    };
    let from = to_ref(&files[0])?;
    let to = to_ref(&files[1])?;
    let client = match project {
        Some(project) => open(project, false)?,
        None => real_client(Projects::Memory),
    };
    Ok((client, from, to))
}

fn diff(args: &Arguments) -> Result<u8, String> {
    let (client, from, to) = pair(args, "diff A B [--project P]")?;
    let reply = call(
        &client,
        Command::Compare {
            from,
            to,
            renames: Vec::new(),
        },
    )?;
    say_not_kept(&reply);
    let Reply::Changes(changes) = reply else {
        return Err("The app gave no changes.".into());
    };
    if args.json {
        print_json(&changes)?;
    } else {
        print_text(&changes_text(&changes))?;
    }
    Ok(EXIT_OK)
}

fn changes_text(changes: &SchemaChanges) -> String {
    let mut text = String::new();
    if changes.objects.is_empty() {
        text.push_str("No changes.\n");
    }
    for object in &changes.objects {
        change_lines(&mut text, object, 0);
    }
    for problem in &changes.problems {
        add_line(&mut text, &format!("! {problem}"));
    }
    text
}

fn change_lines(text: &mut String, change: &ObjectChange, depth: usize) {
    let mark = match change.kind {
        Some(ChangeKind::Added) => "+",
        Some(ChangeKind::Removed) => "-",
        Some(ChangeKind::Renamed) => ">",
        Some(ChangeKind::Changed) | None => "~",
    };
    let indent = "  ".repeat(depth);
    let renamed = change
        .old_name
        .as_ref()
        .map(|old| format!(" (was {old})"))
        .unwrap_or_default();
    let line = format!(
        "{indent}{mark} {} {}{renamed}",
        kind_word(change.object.kind),
        change.object.name
    );
    add_line(text, &line);
    for attribute in &change.attributes {
        let old = attribute.old.as_deref().unwrap_or("-");
        let new = attribute.new.as_deref().unwrap_or("-");
        let line = format!("{indent}    {}: {old} -> {new}", attribute.keyword);
        add_line(text, &line);
    }
    if depth == 0 {
        for member in &change.members {
            change_lines(text, member, 1);
        }
    }
}

fn kind_word(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Sequence => "sequence",
        ObjectKind::Table => "table",
        ObjectKind::Field => "field",
        ObjectKind::Index => "index",
    }
}

/// What `migrate --json` prints.
#[derive(Serialize)]
struct Migrated<'m> {
    files: &'m [String],
    blockers: &'m [String],
    risks: &'m [Risk],
}

fn migrate(args: &Arguments) -> Result<u8, String> {
    let out = args
        .option("--out")
        .ok_or("Name the directory with --out DIR.")?
        .to_string();
    let (client, from, to) = pair(args, "migrate A B --out DIR [--project P]")?;
    let planned = Command::PlanMigration {
        from: from.clone(),
        to: to.clone(),
        renames: Vec::new(),
    };
    let Reply::Migration(migration) = call(&client, planned)? else {
        return Err("The app gave no migration.".into());
    };
    let export = Command::ExportPlan {
        from,
        to,
        renames: Vec::new(),
        directory: out,
    };
    let Reply::Files(written) = call(&client, export)? else {
        return Err("The app wrote no files.".into());
    };
    if args.json {
        print_json(&Migrated {
            files: &written,
            blockers: &migration.blockers,
            risks: &migration.risks,
        })?;
    } else {
        print_text(&format!("{}\n", written.join("\n")))?;
    }
    for blocker in &migration.blockers {
        say(&format!("! {blocker}"));
    }
    Ok(if migration.blockers.is_empty() {
        EXIT_OK
    } else {
        EXIT_PROBLEM
    })
}

fn check(args: &Arguments) -> Result<u8, String> {
    let file = &args.files(1, "check FILE")?[0];
    let client = open(file, false)?;
    let Reply::Findings(findings) = call(&client, Command::Findings)? else {
        return Err("The app gave no findings.".into());
    };
    if args.json {
        print_json(&findings)?;
    } else {
        print_text(&findings_text(&findings))?;
    }
    let problem = findings
        .iter()
        .any(|finding| finding.level == FindingLevel::Problem);
    Ok(if problem { EXIT_PROBLEM } else { EXIT_OK })
}

fn findings_text(findings: &[Finding]) -> String {
    if findings.is_empty() {
        return "No findings.\n".into();
    }
    let mut text = String::new();
    for finding in findings {
        let level = match finding.level {
            FindingLevel::Hint => "hint",
            FindingLevel::Warning => "warning",
            FindingLevel::Problem => "problem",
        };
        let object = finding.object.as_ref().map(object_text).unwrap_or_default();
        let line = format!("{level:<8} {} {object}: {}", finding.code, finding.title);
        add_line(&mut text, &line);
    }
    text
}

fn object_text(object: &ObjectName) -> String {
    match &object.table {
        Some(table) => format!("{table}.{}", object.name),
        None => object.name.clone(),
    }
}

fn import(args: &Arguments) -> Result<u8, String> {
    let files = args.files(2, "import PROJECT DF [--force]")?;
    let (project, df) = (&files[0], &files[1]);
    let client = real_client(Projects::Write);
    if Path::new(project).exists() {
        open_project(&client, project)?;
        refuse_unless_forced(&client, args.force)?;
        let import = Command::ImportDf {
            path: df.clone(),
            mode: args.mode,
        };
        call_import(&client, import)?;
    } else {
        call(
            &client,
            Command::CreateProject {
                path: project.clone(),
                df: Some(df.clone()),
            },
        )?;
    }
    let code = report_project(&client, args.json)?;
    call(&client, Command::CloseProject)?;
    Ok(code)
}

fn report_project(client: &Client, json: bool) -> Result<u8, String> {
    let reply = call(client, Command::Project)?;
    say_not_kept(&reply);
    let Reply::Project(Some(project)) = reply else {
        return Err("No project is open.".into());
    };
    if json {
        print_json(&project)?;
    } else {
        let mut text = String::new();
        let line = format!(
            "{}: {} tables, {} changed objects in the working copy",
            project.name, project.table_count, project.changed_objects
        );
        add_line(&mut text, &line);
        print_text(&text)?;
    }
    Ok(EXIT_OK)
}

fn export(args: &Arguments) -> Result<u8, String> {
    let files = args.files(2, "export PROJECT OUT.df [--version V]")?;
    let client = open(&files[0], false)?;
    let version = args
        .option("--version")
        .map_or(VersionRef::Draft, oxabl_schema_mcp::version_ref);
    call(
        &client,
        Command::ExportDf {
            version,
            path: files[1].clone(),
        },
    )?;
    if args.json {
        print_json(&[&files[1]])?;
    } else {
        print_text(&format!("{}\n", files[1]))?;
    }
    Ok(EXIT_OK)
}

fn report(args: &Arguments) -> Result<u8, String> {
    let files = args.files(2, "report FILE OUT.html [--version V] [--findings]")?;
    let client = open(&files[0], false)?;
    let version = args
        .option("--version")
        .map_or(VersionRef::Draft, oxabl_schema_mcp::version_ref);
    call(
        &client,
        Command::ExportReport {
            version,
            path: files[1].clone(),
            findings: args.option("--findings").is_some(),
        },
    )?;
    if args.json {
        print_json(&[&files[1]])?;
    } else {
        print_text(&format!("{}\n", files[1]))?;
    }
    Ok(EXIT_OK)
}

fn log(args: &Arguments) -> Result<u8, String> {
    let file = &args.files(1, "log PROJECT")?[0];
    let client = open(file, false)?;
    let Reply::Versions(versions) = call(&client, Command::Versions)? else {
        return Err("The app gave no versions.".into());
    };
    if args.json {
        print_json(&versions)?;
    } else {
        print_text(&versions_text(&versions))?;
    }
    Ok(EXIT_OK)
}

fn versions_text(versions: &[VersionInfo]) -> String {
    if versions.is_empty() {
        return "No versions.\n".into();
    }
    let mut text = String::new();
    for version in versions.iter().rev() {
        let tags = if version.tags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", version.tags.join(", "))
        };
        let line = format!(
            "{:>4}  {}  {}  +{} ~{} -{}  {}{tags}",
            version.id.0,
            date_text(version.created_ms),
            version.author,
            version.added,
            version.changed,
            version.removed,
            version.message
        );
        add_line(&mut text, &line);
    }
    text
}

/// `YYYY-MM-DD hh:mm` in UTC.
fn date_text(milliseconds: i64) -> String {
    let seconds = milliseconds.div_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let minutes = seconds.rem_euclid(86_400) / 60;
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        minutes / 60,
        minutes % 60
    )
}

fn commit(args: &Arguments) -> Result<u8, String> {
    let file = &args.files(1, "commit PROJECT -m MESSAGE [--tag TAG]")?[0];
    let message = args.option("-m").ok_or("Give a message with -m.")?;
    let client = open(file, true)?;
    let reply = call(
        &client,
        Command::Commit {
            message: message.to_string(),
            tag: args.option("--tag").map(str::to_string),
        },
    )?;
    let Reply::Committed(version) = reply else {
        return Err("The app made no version.".into());
    };
    if args.json {
        print_json(&version)?;
    } else {
        print_text(&format!("Committed version {}.\n", version.0))?;
    }
    Ok(EXIT_OK)
}

/// The rows of a page when `--limit` is not given.
const ROWS_DEFAULT: u32 = 50;

fn rows(args: &Arguments) -> Result<u8, String> {
    let usage = "rows CONNECTION TABLE [--where \"FIELD OP VALUE\"] [--fields A,B] [--index I] \
                 [--limit N]";
    let words = args.files(2, usage)?;
    let limit = match args.option("--limit") {
        Some(text) => text
            .parse::<u32>()
            .map_err(|_| format!("{text} is not a number of rows."))?,
        None => ROWS_DEFAULT,
    };
    let filters = args
        .all("--where")
        .map(filter)
        .collect::<Result<Vec<_>, _>>()?;
    let fields = args
        .option("--fields")
        .map(|list| {
            list.split(',')
                .map(|name| name.trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    let client = real_client(Projects::Memory);
    call(
        &client,
        Command::Connect {
            name: words[0].clone(),
        },
    )?;
    let query = RowQuery {
        table: words[1].clone(),
        fields,
        index: args.option("--index").map(str::to_string),
        limit,
        filters,
        ..RowQuery::default()
    };
    let Reply::Rows(page) = call(&client, Command::Rows { query })? else {
        return Err("The app gave no rows.".into());
    };
    if args.json {
        print_json(&page)?;
    } else {
        print_text(&rows_text(&page))?;
    }
    Ok(EXIT_OK)
}

/// Reads `FIELD OP VALUE`.
fn filter(text: &str) -> Result<RowFilter, String> {
    let wrong = || {
        format!(
            "{text} is not a condition. Write FIELD OP VALUE, with OP one of =, begins, \
             contains, > or <, or FIELD unknown."
        )
    };
    let (field, rest) = text.trim_start().split_once(' ').ok_or_else(wrong)?;
    let (word, value) = match rest.trim_start().split_once(' ') {
        Some((word, value)) => (word, Some(value.to_string())),
        None => (rest.trim(), None),
    };
    let op = match word {
        "=" => FilterOp::Equals,
        "begins" => FilterOp::Begins,
        "contains" => FilterOp::Contains,
        ">" => FilterOp::Greater,
        "<" => FilterOp::Less,
        "unknown" => FilterOp::Unknown,
        _ => return Err(wrong()),
    };
    if (op == FilterOp::Unknown) != value.is_none() {
        return Err(if op == FilterOp::Unknown {
            format!("unknown takes no value: {text}")
        } else {
            format!("The condition {text} has no value.")
        });
    }
    Ok(RowFilter {
        field: field.to_string(),
        op,
        value,
    })
}

fn rows_text(page: &RowPage) -> String {
    let cells: Vec<Vec<String>> = page
        .rows
        .iter()
        .map(|row| {
            row.values
                .iter()
                .map(|value| match value {
                    Some(text) => text.replace(char::is_control, " "),
                    None => "?".to_string(),
                })
                .collect()
        })
        .collect();
    let widths: Vec<usize> = page
        .fields
        .iter()
        .enumerate()
        .map(|(at, field)| {
            let longest = cells
                .iter()
                .filter_map(|row| row.get(at))
                .map(|text| text.chars().count());
            longest.chain([field.chars().count()]).max().unwrap_or(0)
        })
        .collect();
    let line = |words: &[String]| {
        let padded: Vec<String> = words
            .iter()
            .zip(&widths)
            .map(|(word, width)| format!("{word:width$}"))
            .collect();
        padded.join("  ").trim_end().to_string()
    };
    let mut text = String::new();
    add_line(&mut text, &line(&page.fields));
    for row in &cells {
        add_line(&mut text, &line(row));
    }
    text.push_str(&format!("{} rows\n", page.rows.len()));
    if page.next.is_some() {
        text.push_str("More rows follow. Raise --limit to read more.\n");
    }
    if page.scan {
        text.push_str("No index answered the conditions, so the rows were read one by one.\n");
    }
    text
}
