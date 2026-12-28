//! Migrations that must not hurt a database: hostile names, a version that
//! goes back, a script that may have run, a step for a person, scripts of a
//! stranger, and the folder of the program. The fake runtime plays the
//! database through the real link; the tests marked `ignore` need the
//! OpenEdge runtime of `tests/openedge.rs` and run with
//! `cargo test -p oxabl_schema_engine --test hostile -- --ignored`.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::{Arc, Mutex};

use common::Must;
use oxabl_schema_api::{
    Access, AttributeEdit, Command, Connection, ConnectionState, DatabaseFacts, Edit, Failure,
    FailureKind, MigrationScript, ObjectKind, ObjectName, PageDirection, RenameHint, Reply,
    RowPage, RowQuery, ScriptPhase, ScriptRun, SearchQuery, SearchResult, Simulation, Telemetry,
    VersionId, VersionRef,
};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts, PathKind, World};
use oxabl_schema_image::Image;
use oxabl_schema_link::{AblDialer, Cancel, Dialer, Link, LinkError, Storage};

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
    let exe = std::env::current_exe().must().display().to_string();
    let joined = args.join(&SEPARATOR.to_string());
    vec![
        exe,
        "fake_avm".into(),
        "--exact".into(),
        "--nocapture".into(),
        format!("{FAKE}{joined}"),
    ]
}

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../link/tests/fixtures")
        .join(name);
    path.display().to_string()
}

fn case(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../migrate/tests/cases")
        .join(name);
    path.display().to_string()
}

/// An empty folder for one test.
fn folder(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    if path.exists() {
        std::fs::remove_dir_all(&path).must();
    }
    std::fs::create_dir_all(&path).must();
    path.display().to_string()
}

fn call(client: &Client, command: Command) -> Reply {
    match client.call(command.clone()) {
        Ok(reply) => reply,
        Err(failure) => panic!("{command:?} failed: {failure}"),
    }
}

fn refused(client: &Client, command: Command) -> Failure {
    match client.call(command.clone()) {
        Ok(reply) => panic!("{command:?} ran: {reply:?}"),
        Err(failure) => failure,
    }
}

/// Saves the connection `dev` to the fake over `df`, which keeps its
/// database in `directory`, and connects.
fn connect(client: &Client, directory: &str, df: &str, fault: Option<&str>) {
    let mut words: Vec<String> = vec![
        "--df".into(),
        df.into(),
        "--rows".into(),
        fixture("shop.rows"),
        "--state".into(),
        "{directory}/state".into(),
    ];
    if df != fixture("shop.df") {
        words.drain(2..4);
    }
    if let Some(fault) = fault {
        words.extend(["--fault".into(), fault.into()]);
    }
    words.extend(["-p".into(), "{program}".into()]);
    let connection = Connection {
        name: "dev".into(),
        command: fake(&words),
        directory: Some(directory.into()),
        runtime_directory: None,
        access: Access::Develop,
        scratch_command: fake(&["-p".into(), "{program}".into()]),
    };
    call(client, Command::SaveConnection { connection });
    let Reply::ConnectionState(ConnectionState::Connected { .. }) =
        call(client, Command::Connect { name: "dev".into() })
    else {
        panic!("not connected")
    };
}

/// A project of `df`, whose first version the database of the fake has.
fn start(df: &str) -> Client {
    start_with(df, None)
}

/// A project of `df`, and `next` as the file `next.df` to import.
fn start_with(df: &str, next: Option<&str>) -> Client {
    let world = MemoryWorld::new();
    world.put("first.df", &std::fs::read(df).must());
    if let Some(next) = next {
        world.put("next.df", &std::fs::read(next).must());
    }
    let client = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    });
    let create = Command::CreateProject {
        path: "project.oxs".into(),
        df: Some("first.df".into()),
    };
    call(&client, create);
    client
}

fn commit(client: &Client, message: &str) -> VersionId {
    let commit = Command::Commit {
        message: message.into(),
        tag: None,
    };
    let Reply::Committed(version) = call(client, commit) else {
        panic!("a version")
    };
    version
}

/// Adds a field to Item and commits it, with an after script of a person.
fn version_with(client: &Client, field: &str, script: Option<&str>) -> VersionId {
    let df = format!(
        "ADD FIELD \"{field}\" OF \"Item\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"M\"\n  POSITION 9\n  ORDER 90\n\n"
    );
    call(
        client,
        Command::Edit {
            edits: vec![Edit::Add { df }],
        },
    );
    let version = commit(client, &format!("Add {field}"));
    if let Some(abl) = script {
        let scripts = vec![MigrationScript {
            name: format!("fill-{field}"),
            phase: ScriptPhase::After,
            abl: abl.into(),
            generated: false,
        }];
        let save = Command::SaveMigration {
            version,
            scripts: Some(scripts),
            renames: Some(Vec::new()),
        };
        call(client, save);
    }
    version
}

fn apply(version: VersionId, script_ran: Option<bool>) -> Command {
    Command::ApplyMigration {
        version,
        confirm: "dev".into(),
        script_ran,
        plan: None,
    }
}

fn applied(client: &Client, version: VersionId, script_ran: Option<bool>) -> Simulation {
    let Reply::Simulation(simulation) = call(client, agreed(client, version, script_ran)) else {
        panic!("a simulation")
    };
    simulation
}

/// A version that renames Price to Cost, the hint, and the plan with the hint.
fn renamed_price(client: &Client) -> (VersionId, Vec<RenameHint>, String) {
    let price = ObjectName {
        kind: ObjectKind::Field,
        table: Some("Item".into()),
        name: "Price".into(),
    };
    let rename = Edit::Rename {
        object: price.clone(),
        new_name: "Cost".into(),
    };
    call(
        client,
        Command::Edit {
            edits: vec![rename],
        },
    );
    let commit = Command::Commit {
        message: "Price is Cost".into(),
        tag: None,
    };
    let Reply::Committed(version) = call(client, commit) else {
        panic!("a version")
    };
    let renames = vec![RenameHint {
        object: price,
        new_name: "Cost".into(),
    }];
    let shown = Command::PlanMigration {
        from: VersionRef::Version(VersionId(1)),
        to: VersionRef::Version(version),
        renames: renames.clone(),
    };
    let Reply::Migration(shown) = call(client, shown) else {
        panic!("a plan")
    };
    (version, renames, shown.digest)
}

#[test]
fn a_plan_that_nobody_saw_does_not_lose_data() {
    let directory = folder("hostile-unseen");
    let df = fixture("shop.df");
    let client = start(&df);
    connect(&client, &directory, &df, None);
    let (version, renames, shown) = renamed_price(&client);
    let apply = |plan: Option<&str>| Command::ApplyMigration {
        version,
        confirm: "dev".into(),
        script_ran: None,
        plan: plan.map(str::to_string),
    };
    let simulate = Command::SimulateMigration {
        version,
        run_scripts: false,
        scripts: None,
        plan: Some(shown.clone()),
    };
    assert!(
        refused(&client, apply(None))
            .message
            .contains("may lose data: Price")
    );
    assert!(
        refused(&client, apply(Some(&shown)))
            .message
            .contains("not the plan that you saw")
    );
    assert!(
        refused(&client, simulate.clone())
            .message
            .contains("not the plan that you saw")
    );
    assert_eq!(call(&client, Command::Applied), Reply::Applied(Vec::new()));

    let save = |scripts: Vec<MigrationScript>, renames: Vec<RenameHint>| Command::SaveMigration {
        version,
        scripts: Some(scripts),
        renames: Some(renames),
    };
    call(&client, save(Vec::new(), Vec::new()));
    assert!(
        refused(&client, apply(None))
            .message
            .contains("may lose data: Price")
    );
    call(&client, save(Vec::new(), renames));
    let Reply::Simulation(passed) = call(&client, simulate) else {
        panic!("a simulation")
    };
    assert!(passed.passed, "{passed:?}");
    let Reply::Simulation(done) = call(&client, apply(Some(&shown))) else {
        panic!("an apply")
    };
    assert!(done.passed, "{done:?}");
}

/// Applies the plan that `version` has now, as a person who read it.
fn agreed(client: &Client, version: VersionId, ran: Option<bool>) -> Command {
    let Reply::Migration(plan) = call(client, Command::Migration { version }) else {
        panic!("a migration")
    };
    Command::ApplyMigration {
        version,
        confirm: "dev".into(),
        script_ran: ran,
        plan: Some(plan.digest),
    }
}

fn simulate(version: VersionId, run_scripts: bool) -> Command {
    Command::SimulateMigration {
        version,
        run_scripts,
        scripts: None,
        plan: None,
    }
}

fn names(client: &Client) -> Vec<String> {
    let query = RowQuery {
        table: "Item".into(),
        fields: vec!["Name".into()],
        direction: PageDirection::Next,
        limit: 100,
        ..RowQuery::default()
    };
    let Reply::Rows(page) = call(client, Command::Rows { query }) else {
        panic!("rows")
    };
    page.rows
        .iter()
        .map(|row| row.values[0].clone().unwrap_or_default())
        .collect()
}

fn last_message(simulation: &Simulation) -> String {
    let step = simulation.steps.last().must();
    step.message.clone().unwrap_or_default()
}

#[test]
fn a_version_before_the_one_of_the_database_is_refused() {
    let directory = folder("hostile-back");
    let client = start(&fixture("shop.df"));
    connect(&client, &directory, &fixture("shop.df"), None);
    let second = version_with(&client, "Color", None);
    let third = version_with(&client, "Size", None);
    assert!(applied(&client, second, None).passed);
    assert!(applied(&client, third, None).passed);

    let back = refused(&client, apply(second, None));
    assert_eq!(back.kind, FailureKind::Refused);
    assert!(back.message.contains("does not follow version 3"), "{back}");
    let Reply::Simulation(simulated) = call(&client, simulate(second, false)) else {
        panic!("a simulation")
    };
    assert!(simulated.passed, "{simulated:?}");
    let versions: Vec<_> = simulated.steps.iter().filter_map(|s| s.version).collect();
    assert!(versions.iter().all(|v| *v == second), "{simulated:?}");
    let state = std::fs::read_to_string(Path::new(&directory).join("state/fake.df")).must();
    assert!(state.contains("\"Size\""), "the field stays");
}

#[test]
fn a_script_that_started_runs_again_only_when_a_person_says_so() {
    let directory = folder("hostile-started");
    let client = start(&fixture("shop.df"));
    let ran = version_with(&client, "Color", Some("CREATE Item ItemNum=99 Name=Zed"));
    connect(&client, &directory, &fixture("shop.df"), Some("crash@RUN"));
    let stopped = applied(&client, ran, None);
    assert!(!stopped.passed);
    assert!(
        last_message(&stopped).starts_with("It started"),
        "{stopped:?}"
    );

    connect(&client, &directory, &fixture("shop.df"), None);
    let asked = refused(&client, apply(ran, None));
    assert!(asked.message.contains("say whether it ran"), "{asked}");
    let finished = applied(&client, ran, Some(true));
    assert!(finished.passed, "{finished:?}");
    assert!(!names(&client).contains(&"Zed".to_string()));

    let again = version_with(&client, "Size", Some("CREATE Item ItemNum=98 Name=Yak"));
    connect(&client, &directory, &fixture("shop.df"), Some("crash@RUN"));
    assert!(!applied(&client, again, None).passed);
    connect(&client, &directory, &fixture("shop.df"), None);
    let finished = applied(&client, again, Some(false));
    assert!(finished.passed, "{finished:?}");
    assert!(names(&client).contains(&"Yak".to_string()));
}

#[test]
fn simulate_with_no_connection_asks_to_connect_before_it_asks_about_scripts() {
    let client = start(&fixture("shop.df"));
    let scripted = version_with(&client, "Size", Some("CREATE Item ItemNum=97 Name=Owl"));
    let asked = refused(&client, simulate(scripted, false));
    assert_eq!(asked.kind, FailureKind::NotConnected);
    assert_eq!(asked.message, "Connect to a database first.");
}

#[test]
fn simulate_asks_before_it_runs_the_scripts_of_a_stranger() {
    let directory = folder("hostile-scripts");
    let client = start(&fixture("shop.df"));
    connect(&client, &directory, &fixture("shop.df"), None);
    let plain = version_with(&client, "Color", None);
    let Reply::Simulation(simulation) = call(&client, simulate(plain, false)) else {
        panic!("a simulation")
    };
    assert!(simulation.passed, "{simulation:?}");

    let scripted = version_with(&client, "Size", Some("CREATE Item ItemNum=97 Name=Owl"));
    let asked = refused(&client, simulate(scripted, false));
    assert_eq!(asked.kind, FailureKind::Refused);
    assert!(asked.message.contains("fill-Size"), "{asked}");
    let agreed = Command::SimulateMigration {
        version: scripted,
        run_scripts: true,
        scripts: asked.consent,
        plan: None,
    };
    let Reply::Simulation(simulation) = call(&client, agreed) else {
        panic!("a simulation")
    };
    assert!(simulation.passed, "{simulation:?}");
}

#[test]
fn a_step_for_a_person_counts_only_when_the_schema_shows_it() {
    let directory = folder("hostile-person");
    let from = case("lob-area.from.df");
    let client = start_with(&from, Some(&case("lob-area.df")));
    let import = Command::ImportDf {
        path: "next.df".into(),
        mode: oxabl_schema_api::ImportMode::Ask,
    };
    call(&client, import);
    let moved = commit(&client, "Photo in Notes");
    connect(&client, &directory, &from, None);

    let first = applied(&client, moved, None);
    assert!(!first.passed);
    let todo = first.steps.last().must();
    assert!(todo.todo.is_some(), "{first:?}");
    let again = applied(&client, moved, None);
    assert!(!again.passed, "{again:?}");
    assert_eq!(again.steps.last().must().name, todo.name);

    let state = Path::new(&directory).join("state");
    let text = std::fs::read_to_string(state.join("fake.df"))
        .unwrap_or_else(|_| std::fs::read_to_string(&from).must());
    assert!(text.contains("LOB-AREA \"Data\""), "{text}");
    std::fs::create_dir_all(&state).must();
    let by_hand = text.replace("LOB-AREA \"Data\"", "LOB-AREA \"Notes\"");
    std::fs::write(state.join("fake.df"), by_hand).must();
    if !state.join("fake.rows").exists() {
        std::fs::write(state.join("fake.rows"), "").must();
    }
    connect(&client, &directory, &from, None);
    let done = applied(&client, moved, None);
    assert!(done.passed, "{done:?}");
}

#[test]
fn a_name_that_openedge_does_not_allow_reaches_no_step() {
    let directory = folder("hostile-name");
    let client = start(&fixture("shop.df"));
    connect(&client, &directory, &fixture("shop.df"), None);
    let df = "ADD TABLE \"t;touch oxspwn\"\n  DUMP-NAME \"t\"\n\nADD FIELD \"f\" OF \"t;touch oxspwn\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  POSITION 2\n  ORDER 10\n\n";
    call(
        &client,
        Command::Edit {
            edits: vec![Edit::Add { df: df.into() }],
        },
    );
    let bad = commit(&client, "A bad name");
    let Reply::Simulation(simulation) = call(&client, simulate(bad, false)) else {
        panic!("a simulation")
    };
    assert!(!simulation.passed);
    assert_eq!(simulation.steps.len(), 1, "{simulation:?}");
    assert!(
        last_message(&simulation).contains("does not allow"),
        "{simulation:?}"
    );
    let refusal = refused(&client, apply(bad, None));
    assert!(refusal.message.contains("Nothing ran"), "{refusal}");
}

/// A database that answers every load with OK and keeps its schema, as
/// when the loader writes its errors where nobody reads them.
struct Deaf {
    schema: String,
    facts: DatabaseFacts,
}

struct DeafDialer(String);

impl Dialer for DeafDialer {
    fn dial(&self, _: &Connection, _: &Cancel) -> Result<Box<dyn Link>, LinkError> {
        Ok(Box::new(Deaf {
            schema: self.0.clone(),
            facts: DatabaseFacts::default(),
        }))
    }

    fn dial_scratch(&self, c: &Connection, cancel: &Cancel) -> Result<Box<dyn Link>, LinkError> {
        self.dial(c, cancel)
    }
}

impl Link for Deaf {
    fn facts(&self) -> &DatabaseFacts {
        &self.facts
    }
    fn dump(&mut self, _: &Cancel) -> Result<String, LinkError> {
        Ok(self.schema.clone())
    }
    fn rows(&mut self, _: &RowQuery, _: &Cancel) -> Result<RowPage, LinkError> {
        Ok(RowPage::default())
    }
    fn search(&mut self, _: &SearchQuery, _: &Cancel) -> Result<SearchResult, LinkError> {
        Ok(SearchResult::default())
    }
    fn measure(&mut self, _: &Cancel) -> Result<Telemetry, LinkError> {
        Ok(Telemetry::default())
    }
    fn load(&mut self, _: &str, _: &Cancel) -> Result<(), LinkError> {
        Ok(())
    }
    fn run(&mut self, _: &str, _: &Cancel) -> Result<ScriptRun, LinkError> {
        Ok(ScriptRun {
            passed: true,
            output: String::new(),
            elapsed_ms: 0,
        })
    }
    fn activate_index(&mut self, _: &str, _: &str, _: &Cancel) -> Result<Storage, LinkError> {
        Ok(Storage::Done)
    }
    fn move_to_area(
        &mut self,
        _: &str,
        _: Option<&str>,
        _: &str,
        _: &Cancel,
    ) -> Result<Storage, LinkError> {
        Ok(Storage::Done)
    }
}

#[test]
fn a_run_is_done_only_when_the_database_has_the_version() {
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    let world = MemoryWorld::new();
    world.put("first.df", shop.as_bytes());
    let client = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(DeafDialer(shop)),
    });
    let create = Command::CreateProject {
        path: "project.oxs".into(),
        df: Some("first.df".into()),
    };
    call(&client, create);
    let connection = Connection {
        name: "dev".into(),
        command: vec!["deaf".into()],
        directory: None,
        runtime_directory: None,
        access: Access::Develop,
        scratch_command: Vec::new(),
    };
    call(&client, Command::SaveConnection { connection });
    call(&client, Command::Connect { name: "dev".into() });
    let second = version_with(&client, "Color", None);
    let run = applied(&client, second, None);
    assert!(!run.passed, "{run:?}");
    assert!(last_message(&run).contains("not at version 2"), "{run:?}");
    let Reply::Applied(records) = call(&client, Command::Applied) else {
        panic!("the records")
    };
    assert!(!records[0].done, "{records:?}");
}

/// The program path in the words that the fake prints when it ends.
fn program_of(failure: &Failure) -> PathBuf {
    let words: Vec<&str> = failure.message.split_whitespace().collect();
    let at = words.iter().position(|word| *word == "-p").must();
    PathBuf::from(words[at + 1])
}

fn crashed_start(client: &Client) -> PathBuf {
    let connection = Connection {
        name: "own".into(),
        command: fake(&[
            "--fault".into(),
            "crash@START".into(),
            "-p".into(),
            "{program}".into(),
        ]),
        directory: None,
        runtime_directory: None,
        access: Access::ReadOnly,
        scratch_command: Vec::new(),
    };
    call(client, Command::SaveConnection { connection });
    let failure = refused(client, Command::Connect { name: "own".into() });
    program_of(&failure)
}

#[cfg(unix)]
#[test]
fn the_program_is_written_in_a_folder_of_the_person_and_goes_after_the_start() {
    use std::os::unix::fs::MetadataExt;

    let client = start(&fixture("shop.df"));
    let first = crashed_start(&client);
    let second = crashed_start(&client);
    assert_ne!(first, second);
    let name = first.file_name().must().to_string_lossy().into_owned();
    assert_ne!(name, oxabl_schema_link::program_file_name());
    assert!(!first.exists(), "{} is left", first.display());
    let parent = first.parent().must();
    assert_eq!(parent.file_name().must(), "oxabl-schema");
    assert!(
        !parent.starts_with(std::env::temp_dir()),
        "{}",
        parent.display()
    );
    let found = std::fs::symlink_metadata(parent).must();
    assert_eq!(found.mode() & 0o777, 0o700, "{}", parent.display());
    let me = std::fs::metadata(std::env::current_exe().must())
        .must()
        .uid();
    assert_eq!(found.uid(), me);
}

#[cfg(unix)]
#[test]
fn a_folder_that_other_users_can_write_in_is_refused() {
    use std::os::unix::fs::PermissionsExt;

    let shared = folder("hostile-shared");
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o777)).must();
    let client = start(&fixture("shop.df"));
    let connection = Connection {
        name: "shared".into(),
        command: fake(&["-p".into(), "{program}".into()]),
        directory: Some(shared.clone()),
        runtime_directory: None,
        access: Access::ReadOnly,
        scratch_command: Vec::new(),
    };
    call(&client, Command::SaveConnection { connection });
    let failure = refused(
        &client,
        Command::Connect {
            name: "shared".into(),
        },
    );
    assert!(failure.message.contains("other users"), "{failure}");
    let left = std::fs::read_dir(&shared).must().count();
    assert_eq!(left, 0);
}

/// Where OpenEdge is, from the variables of `tests/openedge.rs`.
struct Place {
    exec: Vec<String>,
    folder: String,
    dlc: String,
}

fn place(name: &str) -> Place {
    let read = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let exec: Vec<String> = serde_json::from_str(&read("OXS_OPENEDGE_EXEC")).must();
    Place {
        exec,
        folder: format!("{}/{name}", read("OXS_OPENEDGE_SCRATCH")),
        dlc: read("OXS_OPENEDGE_DLC"),
    }
}

impl Place {
    fn shell(&self, script: &str) -> String {
        let mut words = self.exec.clone();
        words.extend(["sh".into(), "-c".into(), script.into()]);
        let output = Process::new(&words[0]).args(&words[1..]).output().must();
        assert!(
            output.status.success(),
            "{script}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn runtime(&self, database: &str) -> Vec<String> {
        let mut words = self.exec.clone();
        let script = format!(
            "cd {dir} && F={{program}}; head -c {{program_bytes}} > \"$F\" && {dlc}/bin/_progres -b {database} -p \"$F\"; rm -f \"$F\"",
            dir = self.folder,
            dlc = self.dlc,
        );
        words.extend(["sh".into(), "-c".into(), script]);
        words
    }

    fn connection(&self, database: &str) -> Connection {
        Connection {
            name: "dev".into(),
            command: self.runtime(database),
            directory: None,
            runtime_directory: Some(self.folder.clone()),
            access: Access::Develop,
            scratch_command: self.runtime(""),
        }
    }

    /// Files whose name holds `oxspwn` anywhere the runtime can write.
    fn planted(&self) -> String {
        self.shell("find / -xdev -name '*oxspwn*' 2>/dev/null; true")
    }
}

fn openedge_client(place: &Place, first: &[u8], next: &[u8], database: &str) -> Client {
    let world = MemoryWorld::new();
    world.put("first.df", first);
    world.put("next.df", next);
    let client = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    });
    let create = Command::CreateProject {
        path: "project.oxs".into(),
        df: Some("first.df".into()),
    };
    call(&client, create);
    let connection = place.connection(database);
    call(&client, Command::SaveConnection { connection });
    let Reply::ConnectionState(ConnectionState::Connected { .. }) =
        call(&client, Command::Connect { name: "dev".into() })
    else {
        panic!("not connected")
    };
    client
}

/// The next version, from the file `next.df` of the project.
fn next_version(client: &Client) -> VersionId {
    let import = Command::ImportDf {
        path: "next.df".into(),
        mode: oxabl_schema_api::ImportMode::Ask,
    };
    call(client, import);
    commit(client, "The next version")
}

/// The storage areas of the served database, as a structure file.
const STRUCTURE: &str =
    "b .\\nd \"Schema Area\":6,32;1 .\\nd \"Data\":7,32;8 .\\nd \"Index\":8,32;8 .\\n";

const TRAILER_UTF8: &str = ".\nPSC\ncpstream=UTF-8\n.\n0000000000\n";

/// A table and an index whose names hold `&` and `$IFS`, which OpenEdge
/// allows and a shell runs.
const HOSTILE: &str = "ADD TABLE \"t&touch$IFS#oxspwn1\"\n  AREA \"Data\"\n  DUMP-NAME \"hostile\"\n\nADD FIELD \"k\" OF \"t&touch$IFS#oxspwn1\" AS integer\n  FORMAT \">>>>9\"\n  INITIAL \"0\"\n  POSITION 2\n  ORDER 10\n\nADD INDEX \"k\" ON \"t&touch$IFS#oxspwn1\"\n  AREA \"Data\"\n  UNIQUE\n  PRIMARY\n  INDEX-FIELD \"k\" ASCENDING\n\n";

const HOSTILE_INDEX: &str = "ADD INDEX \"i&touch$IFS#oxspwn2\" ON \"t&touch$IFS#oxspwn1\"\n  AREA \"Data\"\n  INDEX-FIELD \"k\" DESCENDING\n\n";

/// The hostile table, moved to another area, with a new index.
fn hostile_next() -> String {
    let moved = HOSTILE.replacen(
        "AREA \"Data\"\n  DUMP-NAME",
        "AREA \"Index\"\n  DUMP-NAME",
        1,
    );
    format!("{moved}{HOSTILE_INDEX}{TRAILER_UTF8}")
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn hostile_names_reach_proutil_as_one_word_and_run_nothing() {
    let place = place("hostile");
    place.shell(&format!("rm -rf {f} && mkdir -p {f}", f = place.folder));
    assert_eq!(place.planted(), "");
    let first = format!("{HOSTILE}{TRAILER_UTF8}");
    let client = openedge_client(&place, first.as_bytes(), hostile_next().as_bytes(), "");
    let second = next_version(&client);
    let Reply::Simulation(simulation) = call(&client, simulate(second, false)) else {
        panic!("a simulation")
    };
    println!("{simulation:?}");
    let ran = |start: &str| {
        let step = simulation.steps.iter().find(|s| s.name.starts_with(start));
        step.is_some_and(|step| step.passed)
    };
    assert!(ran("Build the index"), "{simulation:?}");
    assert!(ran("Move "), "{simulation:?}");
    assert!(simulation.passed, "{simulation:?}");
    assert_eq!(place.planted(), "");
    place.shell(&format!("rm -rf {}", place.folder));
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn the_line_for_a_person_quotes_hostile_names() {
    let place = place("hostile-served");
    place.shell(&format!(
        "rm -rf {f} && mkdir -p {f} && cd {f} && printf '{STRUCTURE}' > shop.st && {d}/bin/prostrct create shop shop.st >/dev/null && {d}/bin/procopy {d}/empty shop >/dev/null && {d}/bin/proserve shop -H localhost -S 21231 >/dev/null",
        f = place.folder,
        d = place.dlc
    ));
    let first = format!("{HOSTILE}{TRAILER_UTF8}");
    let next = format!("{HOSTILE}{HOSTILE_INDEX}{TRAILER_UTF8}");
    let database = format!("-db {}/shop -H localhost -S 21231", place.folder);
    let client = openedge_client(&place, first.as_bytes(), next.as_bytes(), &database);
    let second = next_version(&client);
    let line = {
        let applied_first = applied(&client, VersionId(1), None);
        assert!(applied_first.passed, "{applied_first:?}");
        let run = applied(&client, second, None);
        println!("{run:?}");
        run.steps.last().and_then(|step| step.todo.clone()).must()
    };
    let words = place.shell(&format!(
        "cd {} && proutil() {{ for w; do echo \"[$w]\"; done; }}; {line}",
        place.folder
    ));
    let words: Vec<&str> = words.lines().collect();
    let wanted = [
        "-C",
        "idxactivate",
        "t&touch$IFS#oxspwn1.i&touch$IFS#oxspwn2",
        "useindex",
        "k",
    ];
    let wanted: Vec<String> = wanted.iter().map(|word| format!("[{word}]")).collect();
    assert_eq!(words[1..], wanted, "{line}");
    assert_eq!(place.planted(), "");
    drop(client);
    place.shell(&format!(
        "cd {f} && timeout 60 {d}/bin/proshut shop -by >/dev/null; rm -rf {f}",
        f = place.folder,
        d = place.dlc
    ));
}

/// `text` in ISO8859-1 or 1252: one byte for each character, which both
/// write the same for the letters of these tests.
fn single_byte(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| u8::try_from(u32::from(c)).must())
        .collect()
}

fn accented(codepage: &str, label: &str) -> (String, String) {
    let table = "ADD TABLE \"Item\"\n  AREA \"Schema Area\"\n  DUMP-NAME \"item\"\n\nADD FIELD \"ItemNum\" OF \"Item\" AS integer\n  FORMAT \">>>>9\"\n  INITIAL \"0\"\n  LABEL \"Numéro\"\n  POSITION 2\n  ORDER 10\n\n";
    let field = format!(
        "ADD FIELD \"Name\" OF \"Item\" AS character\n  DESCRIPTION \"Été, où ça\"\n  FORMAT \"x(30)\"\n  INITIAL \"Zoë\"\n  LABEL \"{label}\"\n  POSITION 3\n  ORDER 20\n\n"
    );
    let trailer = format!(".\nPSC\ncpstream={codepage}\n.\n0000000000\n");
    (
        format!("{table}{trailer}"),
        format!("{table}{field}{trailer}"),
    )
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn accented_labels_load_in_the_code_page_of_their_project() {
    let place = place("hostile-codepage");
    for (codepage, label) in [("ISO8859-1", "Prénom"), ("1252", "Qualité ü")] {
        place.shell(&format!("rm -rf {f} && mkdir -p {f}", f = place.folder));
        let (first, next) = accented(codepage, label);
        let client = openedge_client(&place, &single_byte(&first), &single_byte(&next), "");
        let second = next_version(&client);
        let Reply::Simulation(simulation) = call(&client, simulate(second, false)) else {
            panic!("a simulation")
        };
        println!("{codepage}: {simulation:?}");
        assert!(simulation.passed, "{codepage}: {simulation:?}");
    }
    place.shell(&format!("rm -rf {}", place.folder));
}

#[test]
fn a_script_that_failed_after_it_started_runs_again_only_when_a_person_says_so() {
    let directory = folder("hostile-failed");
    let client = start(&fixture("shop.df"));
    let failing = "CREATE Item ItemNum=96 Name=Elk\nRETURN ERROR.";
    let version = version_with(&client, "Color", Some(failing));
    connect(&client, &directory, &fixture("shop.df"), None);
    let failed = applied(&client, version, None);
    assert!(!failed.passed, "{failed:?}");

    let asked = refused(&client, apply(version, None));
    assert!(asked.message.contains("failed after it started"), "{asked}");
    assert!(asked.message.contains("say whether it ran"), "{asked}");
    let finished = applied(&client, version, Some(true));
    assert!(finished.passed, "{finished:?}");
}

#[test]
fn simulate_runs_only_the_scripts_that_the_person_was_shown() {
    let directory = folder("hostile-consent");
    let client = start(&fixture("shop.df"));
    connect(&client, &directory, &fixture("shop.df"), None);
    let scripted = version_with(&client, "Size", Some("CREATE Item ItemNum=95 Name=Emu"));
    let asked = refused(&client, simulate(scripted, false));
    let consent = asked.consent.clone().must();
    let blind = Command::SimulateMigration {
        version: scripted,
        run_scripts: true,
        scripts: None,
        plan: None,
    };
    assert_eq!(refused(&client, blind).kind, FailureKind::Refused);

    let scripts = vec![MigrationScript {
        name: "fill-Size".into(),
        phase: ScriptPhase::After,
        abl: "CREATE Item ItemNum=94 Name=Gnu".into(),
        generated: false,
    }];
    let save = Command::SaveMigration {
        version: scripted,
        scripts: Some(scripts),
        renames: Some(Vec::new()),
    };
    call(&client, save);
    let stale = Command::SimulateMigration {
        version: scripted,
        run_scripts: true,
        scripts: Some(consent),
        plan: None,
    };
    let again = refused(&client, stale);
    assert!(again.message.contains("fill-Size"), "{again}");
    let shown = Command::SimulateMigration {
        version: scripted,
        run_scripts: true,
        scripts: again.consent.clone(),
        plan: None,
    };
    let Reply::Simulation(simulation) = call(&client, shown) else {
        panic!("a simulation")
    };
    assert!(simulation.passed, "{simulation:?}");

    let moved = vec![MigrationScript {
        name: "fill-Size".into(),
        phase: ScriptPhase::Before,
        abl: "CREATE Item ItemNum=94 Name=Gnu".into(),
        generated: false,
    }];
    call(
        &client,
        Command::SaveMigration {
            version: scripted,
            scripts: Some(moved),
            renames: Some(Vec::new()),
        },
    );
    let earlier = Command::SimulateMigration {
        version: scripted,
        run_scripts: true,
        scripts: again.consent,
        plan: None,
    };
    assert_eq!(refused(&client, earlier).kind, FailureKind::Refused);
}

/// A database that keeps its schema as text and fills in the area of each
/// table and index that a load leaves out, as `prodict/dump_df.p` shows it.
struct Areas {
    schema: Arc<Mutex<String>>,
    facts: DatabaseFacts,
    /// Loads that change nothing, as when the loader writes its errors
    /// where nobody reads them.
    deaf: bool,
    spy: Arc<Spy>,
}

/// The scripts that an [`Areas`] database ran, and how many of the next ones fail.
#[derive(Default)]
struct Spy {
    ran: Mutex<Vec<String>>,
    fail: Mutex<u32>,
    /// What each script prints.
    says: Mutex<String>,
    /// A text that a load stores as another one.
    stores: Mutex<Option<(String, String)>>,
}

struct AreasDialer {
    schema: Arc<Mutex<String>>,
    deaf: bool,
    spy: Arc<Spy>,
}

impl Dialer for AreasDialer {
    fn dial(&self, _: &Connection, _: &Cancel) -> Result<Box<dyn Link>, LinkError> {
        Ok(Box::new(Areas {
            schema: Arc::clone(&self.schema),
            facts: DatabaseFacts::default(),
            deaf: self.deaf,
            spy: Arc::clone(&self.spy),
        }))
    }

    fn dial_scratch(&self, _: &Connection, _: &Cancel) -> Result<Box<dyn Link>, LinkError> {
        Ok(Box::new(Areas {
            schema: Arc::default(),
            facts: DatabaseFacts::default(),
            deaf: self.deaf,
            spy: Arc::clone(&self.spy),
        }))
    }
}

fn with_areas(df: &str) -> String {
    let mut out = String::with_capacity(df.len() * 2);
    for block in df.split("\n\n") {
        let first = block.lines().next().unwrap_or_default();
        let storage = first.starts_with("ADD TABLE ") || first.starts_with("ADD INDEX ");
        if storage && !block.contains("\n  AREA ") {
            out.push_str(first);
            out.push_str("\n  AREA \"Schema Area\"");
            out.push_str(&block[first.len()..]);
        } else {
            out.push_str(block);
        }
        out.push_str("\n\n");
    }
    out
}

impl Link for Areas {
    fn facts(&self) -> &DatabaseFacts {
        &self.facts
    }
    fn dump(&mut self, _: &Cancel) -> Result<String, LinkError> {
        Ok(self.schema.lock().must().clone())
    }
    fn rows(&mut self, _: &RowQuery, _: &Cancel) -> Result<RowPage, LinkError> {
        Ok(RowPage::default())
    }
    fn search(&mut self, _: &SearchQuery, _: &Cancel) -> Result<SearchResult, LinkError> {
        Ok(SearchResult::default())
    }
    fn measure(&mut self, _: &Cancel) -> Result<Telemetry, LinkError> {
        Ok(Telemetry::default())
    }
    fn load(&mut self, df: &str, _: &Cancel) -> Result<(), LinkError> {
        if self.deaf {
            return Ok(());
        }
        let mut schema = self.schema.lock().must();
        let image = Image::from_df(&schema).must().image;
        let loaded = image
            .apply_df(df)
            .map_err(|e| LinkError::Refused(e.to_string()))?;
        *schema = with_areas(&loaded.image.to_df());
        if let Some((written, stored)) = &*self.spy.stores.lock().must() {
            *schema = schema.replace(written, stored);
        }
        Ok(())
    }
    fn run(&mut self, abl: &str, _: &Cancel) -> Result<ScriptRun, LinkError> {
        self.spy.ran.lock().must().push(abl.to_string());
        let mut fail = self.spy.fail.lock().must();
        let passed = *fail == 0;
        *fail = fail.saturating_sub(1);
        Ok(ScriptRun {
            passed,
            output: self.spy.says.lock().must().clone(),
            elapsed_ms: 0,
        })
    }
    fn activate_index(&mut self, _: &str, _: &str, _: &Cancel) -> Result<Storage, LinkError> {
        Ok(Storage::Done)
    }
    fn move_to_area(
        &mut self,
        _: &str,
        _: Option<&str>,
        _: &str,
        _: &Cancel,
    ) -> Result<Storage, LinkError> {
        Ok(Storage::Done)
    }
}

/// A project of `shop.df` connected as `dev` to an [`Areas`] database.
fn areas_client(schema: &str, deaf: bool) -> Client {
    areas_spied(
        schema,
        deaf,
        Arc::new(Spy::default()),
        Box::new(MemoryWorld::new()),
    )
}

/// The same, with the world as it is given.
fn areas_spied(schema: &str, deaf: bool, spy: Arc<Spy>, world: Box<dyn World>) -> Client {
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    world.write(Path::new("first.df"), shop.as_bytes()).must();
    let client = Client::start(Parts {
        world,
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AreasDialer {
            schema: Arc::new(Mutex::new(schema.to_string())),
            deaf,
            spy,
        }),
    });
    let create = Command::CreateProject {
        path: "project.oxs".into(),
        df: Some("first.df".into()),
    };
    call(&client, create);
    let connection = Connection {
        name: "dev".into(),
        command: vec!["areas".into()],
        directory: None,
        runtime_directory: None,
        access: Access::Develop,
        scratch_command: Vec::new(),
    };
    call(&client, Command::SaveConnection { connection });
    call(&client, Command::Connect { name: "dev".into() });
    client
}

const NOTE: &str = "ADD TABLE \"Note\"\n  DUMP-NAME \"note\"\n\nADD FIELD \"NoteNum\" OF \"Note\" AS integer\n  FORMAT \"->,>>>,>>9\"\n  INITIAL \"0\"\n  ORDER 10\n\nADD INDEX \"NoteNum\" ON \"Note\"\n  UNIQUE\n  PRIMARY\n  INDEX-FIELD \"NoteNum\" ASCENDING\n\n";

fn add(client: &Client, df: &str, message: &str) -> VersionId {
    let edit = Command::Edit {
        edits: vec![Edit::Add { df: df.into() }],
    };
    call(client, edit);
    commit(client, message)
}

#[test]
fn a_table_that_the_database_puts_in_an_area_ends_as_done() {
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    let client = areas_client(&shop, false);
    let note = add(&client, NOTE, "Notes");
    let run = applied(&client, note, None);
    assert!(run.passed, "{run:?}");
    let color = version_with(&client, "Color", None);
    let next = applied(&client, color, None);
    assert!(next.passed, "{next:?}");
}

/// The simulation of `version` on a database that stores `written` as `stored`.
fn simulated_with(edit: &str, (written, stored): (&str, &str)) -> Simulation {
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    let spy = Arc::new(Spy::default());
    *spy.stores.lock().must() = Some((written.into(), stored.into()));
    let client = areas_spied(&shop, false, spy, Box::new(MemoryWorld::new()));
    let version = add(&client, edit, "An edit");
    let simulate = Command::SimulateMigration {
        version,
        run_scripts: false,
        scripts: None,
        plan: None,
    };
    match call(&client, simulate) {
        Reply::Simulation(simulation) => simulation,
        other => panic!("no simulation: {other:?}"),
    }
}

fn message_of<'s>(simulation: &'s Simulation, step: &str) -> &'s str {
    let step = simulation.steps.iter().find(|s| s.name == step);
    step.and_then(|s| s.message.as_deref()).unwrap_or_default()
}

const LOAD_OLD: &str = "Load the old schema";
const COMPARE_NEW: &str = "Compare with the new version";

#[test]
fn a_value_that_the_database_stores_in_its_own_way_is_a_note_when_nothing_changes_it() {
    let quirk = ("FORMAT \"x(30)\"", "FORMAT \"X(30)\"");
    let run = simulated_with(NOTE, quirk);
    assert!(run.passed, "{run:?}");
    let differ = "Item.Name (FORMAT is \"X(30)\" in the database and \"x(30)\" in the version)";
    for step in [LOAD_OLD, COMPARE_NEW] {
        assert!(message_of(&run, step).contains(differ), "{step}: {run:?}");
    }
    assert!(message_of(&run, LOAD_OLD).contains("Apply compares them too"));
}

#[test]
fn a_change_that_the_database_does_not_store_fails_the_simulation() {
    let quirk = ("\"Note number\"", "\"NOTE\"");
    let note = NOTE.replace("  ORDER 10", "  LABEL \"Note number\"\n  ORDER 10");
    let run = simulated_with(&note, quirk);
    assert!(!run.passed, "{run:?}");
    assert_eq!(message_of(&run, LOAD_OLD), "");
    assert_eq!(
        message_of(&run, COMPARE_NEW),
        "These differ: Note.NoteNum (LABEL is \"NOTE\" in the database and \"Note number\" in the version)."
    );
}

/// The settings of a large object on a text field, as an old schema may have them. A database
/// drops all but the width.
const LARGE: &str = "  LOB-AREA \"Schema Area\"\n  LOB-BYTES 104857600\n  LOB-SIZE 100M\n";

#[test]
fn an_apply_goes_on_over_settings_that_no_database_stores() {
    let city = format!(
        "ADD TABLE \"City\"\n  DUMP-NAME \"city\"\n\nADD FIELD \"Zip\" OF \"City\" AS character\n  FORMAT \"x(10)\"\n  INITIAL \"\"\n  MAX-WIDTH 20\n{LARGE}  ORDER 10\n\n"
    );
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    let spy = Arc::new(Spy::default());
    let stored = (
        "  MAX-WIDTH 20\n".to_owned() + LARGE,
        "  MAX-WIDTH 104857600\n".into(),
    );
    *spy.stores.lock().must() = Some(stored);
    let client = areas_spied(&shop, false, spy, Box::new(MemoryWorld::new()));
    let first = add(&client, &city, "Cities");
    assert!(applied(&client, first, None).passed);
    let note = add(&client, NOTE, "Notes");
    let run = applied(&client, note, None);
    assert!(run.passed, "{run:?}");

    let object = ObjectName {
        kind: ObjectKind::Field,
        table: Some("City".into()),
        name: "Zip".into(),
    };
    let unset = |keyword: &str| Edit::Unset {
        object: object.clone(),
        keyword: keyword.into(),
    };
    let edits = ["LOB-AREA", "LOB-BYTES", "LOB-SIZE"].map(unset).to_vec();
    call(&client, Command::Edit { edits });
    let narrow = commit(&client, "A plain width");
    let run = applied(&client, narrow, None);
    assert!(run.passed, "{run:?}");
}

#[test]
fn a_stopped_apply_ends_when_the_person_types_the_name() {
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    let client = areas_client(&shop, true);
    let note = add(&client, NOTE, "Notes");
    assert!(!applied(&client, note, None).passed);
    let stuck = refused(&client, apply(note, None));
    assert_eq!(stuck.kind, FailureKind::Refused);

    let end = |confirm: &str| Command::EndApply {
        version: note,
        confirm: confirm.into(),
    };
    let shown = refused(&client, end(""));
    assert!(
        shown
            .message
            .contains("These differ: Note (not in the database)."),
        "{shown}"
    );
    assert!(shown.message.contains("Type dev"), "{shown}");
    call(&client, end("dev"));
    let Reply::Applied(records) = call(&client, Command::Applied) else {
        panic!("the records")
    };
    assert!(records[0].done, "{records:?}");
    let color = version_with(&client, "Color", None);
    let behind = refused(&client, apply(color, None));
    assert!(behind.message.contains("not at version 2"), "{behind}");
    assert!(
        behind
            .message
            .contains("These differ: Note (not in the database)."),
        "{behind}"
    );
    assert!(behind.message.contains("Import from database"), "{behind}");
    let again = refused(&client, end("dev"));
    assert!(again.message.contains("did not stop"), "{again}");

    call(&client, Command::ImportDatabase);
    let as_it_is = commit(&client, "As the database is");
    let recorded = applied(&client, as_it_is, None);
    assert!(recorded.passed, "{recorded:?}");
    assert!(
        recorded.steps[0]
            .message
            .as_deref()
            .is_some_and(|m| m.contains("nothing ran")),
        "{recorded:?}"
    );
    let Reply::Applied(records) = call(&client, Command::Applied) else {
        panic!("the records")
    };
    assert_eq!((records[0].to, records[0].done), (as_it_is, true));
}

#[test]
fn a_database_whose_schema_does_not_read_whole_is_refused() {
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    let odd = "ADD TABLE \"Odd\"\n\nADD FIELD \"f\" OF \"Odd\" AS character\n  FIELD-TRIGGER \"\n\" NO-OVERRIDE PROCEDURE \"p.p\" CRC \"?\"\n\n";
    let broken = format!("{odd}{shop}");
    let client = areas_client(&broken, false);
    let import = refused(&client, Command::ImportDatabase);
    assert!(import.message.contains("cannot read all"), "{import}");
    assert!(import.message.contains("odd was left out"), "{import}");
}

/// A world whose clock stands still.
struct Frozen(MemoryWorld);

impl World for Frozen {
    fn now_ms(&self) -> i64 {
        1_800_000_000_000
    }
    fn author(&self) -> String {
        self.0.author()
    }
    fn read(&self, path: &Path) -> Result<Vec<u8>, String> {
        self.0.read(path)
    }
    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        self.0.write(path, bytes)
    }
    fn kind(&self, path: &Path) -> Result<PathKind, String> {
        self.0.kind(path)
    }
    fn remove(&self, path: &Path) -> Result<(), String> {
        self.0.remove(path)
    }
    fn connections(&self) -> Result<Vec<Connection>, String> {
        self.0.connections()
    }
    fn save_connections(&self, connections: &[Connection]) -> Result<(), String> {
        self.0.save_connections(connections)
    }
}

fn spy_ran(spy: &Spy, mark: &str) -> Vec<String> {
    let ran = spy.ran.lock().must();
    ran.iter()
        .filter(|abl| abl.contains(mark))
        .cloned()
        .collect()
}

#[test]
fn a_script_that_the_app_wrote_to_be_safe_runs_again_with_no_question() {
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    let spy = Arc::new(Spy::default());
    let client = areas_spied(&shop, false, Arc::clone(&spy), Box::new(MemoryWorld::new()));
    let edit = Command::Edit {
        edits: vec![Edit::Set {
            object: ObjectName {
                kind: ObjectKind::Field,
                table: Some("Item".into()),
                name: "Note".into(),
            },
            attribute: AttributeEdit {
                keyword: "MANDATORY".into(),
                value: None,
            },
        }],
    };
    call(&client, edit);
    let version = commit(&client, "Note is needed");

    *spy.fail.lock().must() = 1;
    let failed = applied(&client, version, None);
    assert!(!failed.passed, "{failed:?}");
    let again = applied(&client, version, None);
    assert!(again.passed, "{again:?}");
    assert_eq!(spy_ran(&spy, "Safe to run again.").len(), 2);
}

#[test]
fn a_script_that_a_client_edited_is_asked_about_whatever_it_says() {
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    let spy = Arc::new(Spy::default());
    let client = areas_spied(&shop, false, Arc::clone(&spy), Box::new(MemoryWorld::new()));
    let edit = Command::Edit {
        edits: vec![Edit::Set {
            object: ObjectName {
                kind: ObjectKind::Field,
                table: Some("Item".into()),
                name: "Note".into(),
            },
            attribute: AttributeEdit {
                keyword: "MANDATORY".into(),
                value: None,
            },
        }],
    };
    call(&client, edit);
    let version = commit(&client, "Note is needed");
    let Reply::Migration(planned) = call(&client, Command::Migration { version }) else {
        panic!("a migration")
    };
    let mut scripts = planned.scripts;
    assert!(scripts.iter().any(|s| s.generated), "{scripts:?}");
    for script in &mut scripts {
        script.abl.push_str("/* changed */\n");
    }
    let save = Command::SaveMigration {
        version,
        scripts: Some(scripts),
        renames: Some(Vec::new()),
    };
    call(&client, save);
    let Reply::Migration(saved) = call(&client, Command::Migration { version }) else {
        panic!("a migration")
    };
    assert!(saved.scripts.iter().all(|s| !s.generated), "{saved:?}");

    *spy.fail.lock().must() = 1;
    assert!(!applied(&client, version, None).passed);
    let asked = refused(&client, apply(version, None));
    assert!(asked.message.contains("say whether it ran"), "{asked}");
    assert_eq!(spy_ran(&spy, "Safe to run again.").len(), 1);
}

#[test]
fn two_applies_in_one_second_write_their_exports_to_two_folders() {
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    let spy = Arc::new(Spy::default());
    let world = Box::new(Frozen(MemoryWorld::new()));
    let client = areas_spied(&shop, false, Arc::clone(&spy), world);
    let drop = |table: &str| Command::Edit {
        edits: vec![Edit::Remove {
            object: ObjectName {
                kind: ObjectKind::Table,
                table: None,
                name: table.into(),
            },
        }],
    };
    let mut folders = Vec::new();
    for table in ["Visit", "Item"] {
        call(&client, drop(table));
        let version = commit(&client, &format!("Drop {table}"));
        let run = applied(&client, version, None);
        assert!(run.passed, "{run:?}");
        folders.push(exports_folder(&spy));
    }
    assert!(folders[0].ends_with("-080000/v2\"."), "{folders:?}");
    assert!(folders[1].ends_with("-080000-2/v3\"."), "{folders:?}");
}

/// The folder of the newest export script that the database ran.
fn exports_folder(spy: &Spy) -> String {
    let ran = spy.ran.lock().must();
    let script = ran
        .iter()
        .rev()
        .find(|abl| abl.contains("oxabl-schema/exports/"));
    let line = script.and_then(|abl| abl.lines().find(|l| l.contains("oxabl-schema/exports/")));
    line.must().to_string()
}

#[test]
fn two_versions_that_export_the_same_file_write_to_two_folders() {
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    let spy = Arc::new(Spy::default());
    let client = areas_spied(&shop, false, Arc::clone(&spy), Box::new(MemoryWorld::new()));
    let note = ObjectName {
        kind: ObjectKind::Field,
        table: Some("Item".into()),
        name: "Price".into(),
    };
    let readd = "ADD FIELD \"Price\" OF \"Item\" AS decimal\n  FORMAT \"->>,>>9.99\"\n  INITIAL \"0\"\n  POSITION 9\n  DECIMALS 2\n  ORDER 90\n\n";
    let drop = Command::Edit {
        edits: vec![Edit::Remove { object: note }],
    };
    let first = version_with(&client, "Color", None);
    let run = applied(&client, first, None);
    assert!(run.passed, "{run:?}");
    call(&client, drop.clone());
    let dropped = commit(&client, "Drop Price");
    add(&client, readd, "Price again");
    call(&client, drop);
    let last = commit(&client, "Drop Price again");
    for version in [dropped, last] {
        let Reply::Migration(planned) = call(&client, Command::Migration { version }) else {
            panic!("a migration")
        };
        let save = Command::SaveMigration {
            version,
            scripts: Some(planned.scripts),
            renames: Some(Vec::new()),
        };
        call(&client, save);
    }

    spy.ran.lock().must().clear();
    let run = applied(&client, last, None);
    assert!(run.passed, "{run:?}");
    let ran = spy.ran.lock().must();
    let exports: Vec<&String> = ran
        .iter()
        .filter(|abl| abl.contains("oxabl-schema/exports/"))
        .collect();
    assert_eq!(exports.len(), 4, "{exports:?}");
    let folder = |abl: &str| {
        let line = abl.lines().find(|l| l.contains("cOxsPath = ")).must();
        line.to_string()
    };
    assert_eq!(folder(exports[0]), folder(exports[1]));
    assert_eq!(folder(exports[2]), folder(exports[3]));
    assert_ne!(folder(exports[0]), folder(exports[2]));
    assert!(
        folder(exports[0]).ends_with("/v3\"."),
        "{}",
        folder(exports[0])
    );
    assert!(
        folder(exports[2]).ends_with("/v5\"."),
        "{}",
        folder(exports[2])
    );
    assert!(exports[0].contains("is there already"), "{}", exports[0]);
    assert!(!exports[1].contains("is there already"), "{}", exports[1]);
}

/// Makes `Note` of `Item` mandatory, so that a script fills the rows that are there.
fn mandatory_note(client: &Client) -> VersionId {
    let edit = Command::Edit {
        edits: vec![Edit::Set {
            object: ObjectName {
                kind: ObjectKind::Field,
                table: Some("Item".into()),
                name: "Note".into(),
            },
            attribute: AttributeEdit {
                keyword: "MANDATORY".into(),
                value: None,
            },
        }],
    };
    call(client, edit);
    commit(client, "Note is needed")
}

fn steps_with_message(simulation: &Simulation) -> Vec<(String, Option<String>)> {
    let steps = simulation.steps.iter();
    steps
        .map(|step| (step.name.clone(), step.message.clone()))
        .collect()
}

/// What a script printed is in its step, whether the step passed or not.
#[test]
fn what_a_script_prints_is_in_its_step_of_an_apply_and_of_a_simulation() {
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    let said = |steps: &[(String, Option<String>)]| {
        steps
            .iter()
            .filter(|(name, _)| name.starts_with("Run fill-"))
            .map(|(_, message)| message.clone().unwrap_or_default())
            .collect::<Vec<_>>()
    };
    let spy_with_output = || {
        let spy = Arc::new(Spy::default());
        *spy.says.lock().must() = "Done: 4 rows read, 4 rows written.".to_string();
        spy
    };
    let client = areas_spied(
        &shop,
        false,
        spy_with_output(),
        Box::new(MemoryWorld::new()),
    );
    let version = mandatory_note(&client);
    let Reply::Simulation(simulated) = call(&client, simulate(version, true)) else {
        panic!("a simulation")
    };
    assert!(simulated.passed, "{simulated:?}");
    let simulated = said(&steps_with_message(&simulated));
    assert_eq!(simulated, ["Done: 4 rows read, 4 rows written."]);
    let client = areas_spied(
        &shop,
        false,
        spy_with_output(),
        Box::new(MemoryWorld::new()),
    );
    let version = mandatory_note(&client);
    let ended = applied(&client, version, None);
    assert!(ended.passed, "{ended:?}");
    let ended = said(&steps_with_message(&ended));
    assert_eq!(ended, ["Done: 4 rows read, 4 rows written."]);
}

/// Test rows of a field that becomes a number hold numbers, so that the copy can run on them.
#[test]
fn test_rows_hold_values_that_the_new_type_of_a_field_reads() {
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    let spy = Arc::new(Spy::default());
    let client = areas_spied(&shop, false, Arc::clone(&spy), Box::new(MemoryWorld::new()));
    let edit = Command::Edit {
        edits: vec![Edit::SetType {
            object: ObjectName {
                kind: ObjectKind::Field,
                table: Some("Item".into()),
                name: "Name".into(),
            },
            data_type: "integer".into(),
        }],
    };
    call(&client, edit);
    let version = commit(&client, "A number for a name");
    let Reply::Simulation(simulated) = call(&client, simulate(version, true)) else {
        panic!("a simulation")
    };
    assert!(simulated.passed, "{simulated:?}");
    let rows = spy_ran(&spy, "CREATE Item");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].contains("Item.Name = STRING(i)"), "{}", rows[0]);
    assert!(
        rows[0].contains("Item.Note = \"r\" + STRING(i)"),
        "{}",
        rows[0]
    );
}

/// A name that OpenEdge refuses, on the old side of a renamed table, stops the
/// simulation before any program runs.
#[test]
fn a_bad_name_on_the_old_side_of_a_renamed_table_runs_no_program() {
    let shop = std::fs::read_to_string(fixture("shop.df")).must();
    let spy = Arc::new(Spy::default());
    let client = areas_spied(&shop, false, Arc::clone(&spy), Box::new(MemoryWorld::new()));
    let bad = "Num. MESSAGE 'injected'. MESSAGE 1";
    let old = format!(
        "ADD TABLE \"Old\"\n  DUMP-NAME \"old\"\n\nADD FIELD \"Key\" OF \"Old\" AS integer\n  FORMAT \"->>9\"\n  INITIAL \"0\"\n  ORDER 10\n\nADD FIELD \"{bad}\" OF \"Old\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  ORDER 20\n\n"
    );
    add(&client, &old, "A table with a bad field");
    let table = |name: &str| ObjectName {
        kind: ObjectKind::Table,
        table: None,
        name: name.into(),
    };
    let field = ObjectName {
        kind: ObjectKind::Field,
        table: Some("Old".into()),
        name: bad.into(),
    };
    let edits = vec![
        Edit::Remove { object: field },
        Edit::Rename {
            object: table("Old"),
            new_name: "Fresh".into(),
        },
    ];
    call(&client, Command::Edit { edits });
    let version = commit(&client, "Renamed, and the field is gone");
    let hint = RenameHint {
        object: table("Old"),
        new_name: "Fresh".into(),
    };
    let save = Command::SaveMigration {
        version,
        scripts: Some(Vec::new()),
        renames: Some(vec![hint]),
    };
    call(&client, save);
    let Reply::Simulation(simulated) = call(&client, simulate(version, true)) else {
        panic!("a simulation")
    };
    assert!(!simulated.passed, "{simulated:?}");
    assert!(
        last_message(&simulated).contains("does not allow"),
        "{simulated:?}"
    );
    let ran = spy.ran.lock().must().join("\n");
    assert!(!ran.contains("injected"), "{ran}");
}
