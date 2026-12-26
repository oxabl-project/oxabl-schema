//! The engine over the fake runtime, through the real link. The test program
//! starts itself as the fake: its test `fake_avm` serves when its arguments
//! name the fake.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::Must;
use oxabl_schema_api::{
    Access, AppliedMigration, Command, Connection, ConnectionState, Edit, MigrationScript,
    PageDirection, Reply, RowQuery, ScriptPhase, SearchQuery, Simulation, VersionId,
};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts, PathKind, Saved, World};
use oxabl_schema_link::AblDialer;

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

/// An empty folder for the database of the fake.
fn directory() -> String {
    folder("engine-fake")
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

fn connection(directory: &str, fault: Option<&str>) -> Command {
    let rows = ["--rows".to_string(), fixture("shop.rows")];
    connection_of(directory, &fixture("shop.df"), &rows, fault)
}

fn connection_of(directory: &str, df: &str, extra: &[String], fault: Option<&str>) -> Command {
    let mut words: Vec<String> = vec![
        "--df".into(),
        df.into(),
        "--state".into(),
        "{directory}/state".into(),
    ];
    words.extend(extra.iter().cloned());
    if let Some(fault) = fault {
        words.extend(["--fault".into(), fault.into()]);
    }
    words.extend(["-p".into(), "{program}".into()]);
    Command::SaveConnection {
        connection: Connection {
            name: "dev".into(),
            command: fake(&words),
            directory: Some(directory.into()),
            runtime_directory: None,
            access: Access::Develop,
            scratch_command: fake(&["-p".into(), "{program}".into()]),
        },
    }
}

fn call(client: &Client, command: Command) -> Reply {
    match client.call(command.clone()) {
        Ok(reply) => reply,
        Err(failure) => panic!("{command:?} failed: {failure}"),
    }
}

fn connect(client: &Client, directory: &str, fault: Option<&str>) {
    call(client, connection(directory, fault));
    let Reply::ConnectionState(ConnectionState::Connected { access, .. }) =
        call(client, Command::Connect { name: "dev".into() })
    else {
        panic!("not connected")
    };
    assert_eq!(access, Access::Develop);
}

fn apply(client: &Client, version: u32) -> Simulation {
    let version = VersionId(version);
    let Reply::Migration(plan) = call(client, Command::Migration { version }) else {
        panic!("a migration")
    };
    let apply = Command::ApplyMigration {
        version,
        confirm: "dev".into(),
        script_ran: None,
        plan: Some(plan.digest),
    };
    let Reply::Simulation(simulation) = call(client, apply) else {
        panic!("a simulation")
    };
    simulation
}

fn record(client: &Client) -> AppliedMigration {
    let Reply::Applied(records) = call(client, Command::Applied) else {
        panic!("the records")
    };
    records.into_iter().next().must()
}

fn names(
    client: &Client,
    cursor: Option<String>,
    direction: PageDirection,
) -> (Vec<String>, Option<String>, Option<String>) {
    let query = RowQuery {
        table: "Item".into(),
        fields: vec!["Name".into()],
        index: Some("Name".into()),
        cursor,
        direction,
        limit: 5,
        ..RowQuery::default()
    };
    let Reply::Rows(page) = call(client, Command::Rows { query }) else {
        panic!("rows")
    };
    let names = page
        .rows
        .iter()
        .map(|row| row.values[0].clone().unwrap_or_default())
        .collect();
    (names, page.next, page.previous)
}

/// Adds a field to Item and commits it with an after script.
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
    let commit = Command::Commit {
        message: format!("Add {field}"),
        tag: None,
    };
    let Reply::Committed(version) = call(client, commit) else {
        panic!("a version")
    };
    if let Some(abl) = script {
        let scripts = vec![MigrationScript {
            name: format!("fill-{field}"),
            phase: ScriptPhase::After,
            abl: abl.into(),
            generated: false,
        }];
        call(
            client,
            Command::SaveMigration {
                version,
                scripts: Some(scripts),
                renames: Some(Vec::new()),
            },
        );
    }
    version
}

fn start(directory: &str) -> Client {
    let world = MemoryWorld::new();
    world.put("shop.df", &std::fs::read(fixture("shop.df")).must());
    start_in(directory, Box::new(world))
}

fn start_in(directory: &str, world: Box<dyn World>) -> Client {
    let client = Client::start(Parts {
        world,
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    });
    let create = Command::CreateProject {
        path: "shop.oxs".into(),
        df: Some("shop.df".into()),
    };
    call(&client, create);
    connect(&client, directory, None);
    client
}

fn reads(client: &Client) {
    let first = names(client, None, PageDirection::Next);
    assert_eq!(first.0, ["Anvil", "Bucket", "Chisel", "Drill", "Easel"]);
    let second = names(client, first.1.clone(), PageDirection::Next);
    assert_eq!(second.0, ["File", "Gauge", "Hammer", "Iron", "Jack"]);
    let back = names(client, second.2.clone(), PageDirection::Previous);
    assert_eq!(back.0, first.0);
    let search = SearchQuery {
        text: "paint".into(),
        tables: Vec::new(),
        limit: 10,
    };
    let Reply::SearchRows(found) = call(client, Command::SearchRows { query: search }) else {
        panic!("hits")
    };
    assert!(
        found.hits.iter().any(|hit| hit.text.contains("paint")),
        "{found:?}"
    );
    call(client, Command::Measure);
    names(client, None, PageDirection::Next);
    call(client, Command::Measure);
    let Reply::History(history) = call(client, Command::History { limit: 10 }) else {
        panic!("history")
    };
    assert_eq!(history.len(), 2);
    let reads = |at: usize| history[at].activity.record_reads;
    assert!(reads(1) > reads(0), "{} then {}", reads(0), reads(1));
}

#[test]
fn a_migration_goes_from_a_test_database_to_the_database_through_faults() {
    let directory = directory();
    let client = start(&directory);
    reads(&client);

    let second = version_with(&client, "Color", Some("CREATE Item ItemNum=99 Name=Zed"));
    let asked = Command::SimulateMigration {
        version: second,
        run_scripts: false,
        scripts: None,
        plan: None,
    };
    let consent = client.call(asked).err().and_then(|failure| failure.consent);
    let simulated = Command::SimulateMigration {
        version: second,
        run_scripts: true,
        scripts: consent,
        plan: None,
    };
    let Reply::Simulation(simulation) = call(&client, simulated) else {
        panic!("a simulation")
    };
    assert!(
        simulation
            .steps
            .iter()
            .any(|s| s.name == "Load the pre-deploy section" && s.passed),
        "{simulation:?}"
    );

    connect(&client, &directory, Some("crash@RUN"));
    let stopped = apply(&client, second.0);
    assert!(!stopped.passed);
    let names_of = |simulation: &Simulation| -> Vec<(String, bool)> {
        simulation
            .steps
            .iter()
            .map(|s| (s.name.clone(), s.passed))
            .collect()
    };
    let crashed = vec![
        ("Load the pre-deploy section".to_string(), true),
        ("Run fill-Color".to_string(), false),
    ];
    assert_eq!(names_of(&stopped), crashed);
    let kept = record(&client);
    assert!(!kept.done);
    assert_eq!(kept.steps.len(), 2);

    connect(&client, &directory, None);
    let again = Command::ApplyMigration {
        version: second,
        confirm: "dev".into(),
        script_ran: Some(false),
        plan: None,
    };
    let Reply::Simulation(finished) = call(&client, again) else {
        panic!("a simulation")
    };
    assert!(finished.passed, "{finished:?}");
    assert_eq!(finished.steps[0], stopped.steps[0]);
    assert_eq!(finished.steps[1].name, "Run fill-Color");
    let (names, _, _) = names(&client, None, PageDirection::Previous);
    assert!(names.contains(&"Zed".to_string()), "{names:?}");
    assert!(record_done(&client, second));

    cancel_then_finish(&client, &directory);
}

/// A load that hangs is cancelled, and the next apply loads it.
fn cancel_then_finish(client: &Client, directory: &str) {
    let third = version_with(client, "Size", None);
    connect(client, directory, Some("slow@LOAD"));
    let pending = client.send(Command::ApplyMigration {
        version: third,
        confirm: "dev".into(),
        script_ran: None,
        plan: None,
    });
    for _ in 0..200 {
        let now = record(client);
        if now.to == third && !now.done {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    std::thread::sleep(Duration::from_millis(200));
    pending.cancel();
    let Ok(Reply::Simulation(cancelled)) = pending.wait() else {
        panic!("a simulation")
    };
    assert!(!cancelled.passed);
    assert_eq!(cancelled.steps[0].name, "Load the pre-deploy section");
    let stopped = cancelled.steps[0].message.as_deref().unwrap_or_default();
    assert!(
        stopped.starts_with("Cancelled. The database may hold"),
        "{stopped}"
    );
    connect(client, directory, None);
    let finished = apply(client, third.0);
    assert!(finished.passed, "{finished:?}");
    assert!(record_done(client, third));
    let again = client.call(Command::ApplyMigration {
        version: third,
        confirm: "dev".into(),
        script_ran: None,
        plan: None,
    });
    assert!(again.is_err());
}

fn record_done(client: &Client, version: VersionId) -> bool {
    let record = record(client);
    record.to == version && record.done && record.schema_digest.is_some()
}

fn case(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../migrate/tests/cases")
        .join(name)
        .display()
        .to_string()
}

/// A project at the base schema of the cases of the migrations, a fake
/// database at the same schema, and a version that is the case `name`.
fn case_project(name: &str) -> (Client, String) {
    let directory = folder(&format!("engine-order-{name}"));
    let world = MemoryWorld::new();
    let from = case(&format!("{name}.from.df"));
    let from = if std::path::Path::new(&from).exists() {
        from
    } else {
        case("base.df")
    };
    world.put("from.df", &std::fs::read(&from).must());
    world.put("to.df", &std::fs::read(case(&format!("{name}.df"))).must());
    let client = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    });
    let create = Command::CreateProject {
        path: "case.oxs".into(),
        df: Some("from.df".into()),
    };
    call(&client, create);
    call(
        &client,
        Command::ImportDf {
            path: "to.df".into(),
            mode: oxabl_schema_api::ImportMode::Replace,
        },
    );
    let commit = Command::Commit {
        message: name.into(),
        tag: None,
    };
    call(&client, commit);
    call(&client, connection_of(&directory, &from, &[], None));
    call(&client, Command::Connect { name: "dev".into() });
    (client, directory)
}

#[test]
fn the_steps_run_in_the_order_that_the_fields_need() {
    for name in [
        "type-change",
        "add-mandatory-field",
        "add-unique-index",
        "move-area",
        "rename-field",
    ] {
        let (client, directory) = case_project(name);
        if name == "type-change" {
            old_order_fails(&directory, &migration_of(&client));
        }
        let migration = migration_of(&client);
        let applied = apply(&client, 2);
        assert!(applied.passed, "{name}: {applied:?}\n{:?}", migration.steps);
        let compare = Command::Compare {
            from: oxabl_schema_api::VersionRef::Database,
            to: oxabl_schema_api::VersionRef::Version(VersionId(2)),
            renames: Vec::new(),
        };
        let Reply::Changes(changes) = call(&client, compare) else {
            panic!("changes")
        };
        let left: Vec<String> = changes
            .objects
            .iter()
            .flat_map(|object| {
                let own = object
                    .attributes
                    .iter()
                    .map(move |a| format!("{} {}", object.object.name, a.keyword));
                let members = object.members.iter().flat_map(|member| {
                    member.attributes.iter().map(move |a| {
                        format!(
                            "{}.{} {}",
                            object.object.name, member.object.name, a.keyword
                        )
                    })
                });
                own.chain(members).collect::<Vec<_>>()
            })
            .filter(|text| !text.ends_with(" POSITION") && !text.ends_with(" MAX-WIDTH"))
            .collect();
        assert!(
            left.is_empty(),
            "{name}: the database is not the version: {left:?}"
        );
    }
}

fn migration_of(client: &Client) -> oxabl_schema_api::Migration {
    let Reply::Migration(migration) = call(
        client,
        Command::Migration {
            version: VersionId(2),
        },
    ) else {
        panic!("a migration")
    };
    *migration
}

/// The copy script, run on the old schema as the old order did, names a
/// field that only the pre-deploy section adds, and the fake refuses it.
fn old_order_fails(directory: &str, migration: &oxabl_schema_api::Migration) {
    let copy = migration
        .scripts
        .iter()
        .find(|script| script.phase == ScriptPhase::During)
        .must();
    let Command::SaveConnection { connection } =
        connection_of(directory, &case("base.df"), &[], None)
    else {
        panic!("a connection")
    };
    let mut link = oxabl_schema_link::Dialer::dial(
        &AblDialer::new(),
        &connection,
        &oxabl_schema_link::Cancel::default(),
    )
    .must();
    let run = link
        .run(&copy.abl, &oxabl_schema_link::Cancel::default())
        .must();
    assert!(
        !run.passed && run.output.contains("There is no field"),
        "{}",
        run.output
    );
}

/// With no proutil beside the database, an index build is a step for a
/// person, the record says so, and the next apply checks it and goes on.
#[test]
fn a_build_without_proutil_waits_for_a_person() {
    let (client, directory) = case_project("add-unique-index");
    let client_only = ["--no-proutil".to_string()];
    call(
        &client,
        connection_of(&directory, &case("base.df"), &client_only, None),
    );
    call(&client, Command::Connect { name: "dev".into() });
    let waiting = apply(&client, 2);
    let last = waiting.steps.last().must();
    assert!(!waiting.passed);
    let message = last.message.as_deref().unwrap_or_default();
    assert!(
        message.starts_with("For you to do: run `proutil "),
        "{message}"
    );
    let todo = last.todo.as_deref().unwrap_or_default();
    assert!(
        todo.starts_with("proutil ") && todo.ends_with(" -C idxactivate Item.Code"),
        "{todo}"
    );
    let kept = record(&client);
    assert!(!kept.done && kept.steps.last() == Some(last));
    call(
        &client,
        connection_of(&directory, &case("base.df"), &[], None),
    );
    call(&client, Command::Connect { name: "dev".into() });
    let finished = apply(&client, 2);
    assert!(finished.passed, "{finished:?}");
}

fn other_connection(name: &str) -> Connection {
    Connection {
        name: name.into(),
        command: vec!["_progres".into(), "-p".into(), "{program}".into()],
        ..Connection::default()
    }
}

fn saved_names(client: &Client) -> Vec<String> {
    let Reply::Connections(list) = call(client, Command::Connections) else {
        panic!("the connections")
    };
    list.into_iter().map(|connection| connection.name).collect()
}

fn refusal(client: &Client, command: Command) -> String {
    match client.call(command) {
        Ok(reply) => panic!("a refusal, got {reply:?}"),
        Err(failure) => failure.message,
    }
}

/// A name in use is refused for a new connection and for a rename. Returns the rename.
fn names_in_use_are_refused(client: &Client, dev: &Connection) -> impl Fn(&str, &str) -> Command {
    let add = |name: &str| Command::AddConnection {
        connection: other_connection(name),
    };
    assert!(refusal(client, add("dev")).contains("already"));
    assert!(refusal(client, add("DEV")).contains("already"));
    call(client, add("spare"));
    assert_eq!(saved_names(client), ["dev", "spare"]);

    let dev = dev.clone();
    let rename = move |from: &str, to: &str| Command::ReplaceConnection {
        name: from.into(),
        connection: Connection {
            name: to.into(),
            ..dev.clone()
        },
    };
    assert!(refusal(client, rename("dev", "spare")).contains("already"));
    assert!(refusal(client, rename("dev", "prod")).contains("Disconnect"));
    assert!(refusal(client, rename("missing", "prod")).contains("no connection"));
    assert_eq!(saved_names(client), ["dev", "spare"]);

    rename
}

#[test]
fn a_name_in_use_is_refused_and_a_rename_takes_the_apply_records_with_it() {
    let directory = folder("engine-fake-rename");
    let client = start(&directory);
    let second = version_with(&client, "Color", Some("CREATE Item ItemNum=99 Name=Zed"));
    connect(&client, &directory, Some("crash@RUN"));
    assert!(!apply(&client, second.0).passed);
    connect(&client, &directory, None);
    let Reply::Connections(saved) = call(&client, Command::Connections) else {
        panic!("the connections")
    };
    let dev = saved.into_iter().next().must();

    let rename = names_in_use_are_refused(&client, &dev);
    call(&client, Command::Disconnect);
    call(&client, rename("dev", "prod"));
    assert_eq!(saved_names(&client), ["prod", "spare"]);
    let Reply::Applied(records) = call(&client, Command::Applied) else {
        panic!("the records")
    };
    let moved = records.iter().find(|record| record.connection == "prod");
    assert!(moved.is_some_and(|record| !record.done), "{records:?}");
    assert!(
        records.iter().all(|record| record.connection != "dev"),
        "{records:?}"
    );

    let Reply::ConnectionState(_) = call(
        &client,
        Command::Connect {
            name: "prod".into(),
        },
    ) else {
        panic!("a state")
    };
    let asked = Command::ApplyMigration {
        version: second,
        confirm: "prod".into(),
        script_ran: None,
        plan: None,
    };
    assert!(refusal(&client, asked).contains("say whether it ran"));

    call(&client, Command::Disconnect);
    let again = Connection {
        name: "dev".into(),
        ..dev.clone()
    };
    let add = Command::AddConnection {
        connection: again.clone(),
    };
    assert!(refusal(&client, add).contains("earlier name"));
    let save = Command::SaveConnection {
        connection: again.clone(),
    };
    assert!(refusal(&client, save).contains("earlier name"));
    let take = Command::ReplaceConnection {
        name: "spare".into(),
        connection: again,
    };
    assert!(refusal(&client, take).contains("earlier name"));
    assert_eq!(saved_names(&client), ["prod", "spare"]);
}

/// A world that refuses to save the connections while `broken` holds.
struct Flaky {
    inner: MemoryWorld,
    broken: Arc<AtomicBool>,
}

impl World for Flaky {
    fn now_ms(&self) -> i64 {
        self.inner.now_ms()
    }
    fn author(&self) -> String {
        self.inner.author()
    }
    fn read(&self, path: &Path) -> Result<Vec<u8>, String> {
        self.inner.read(path)
    }
    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        self.inner.write(path, bytes)
    }
    fn kind(&self, path: &Path) -> Result<PathKind, String> {
        self.inner.kind(path)
    }
    fn remove(&self, path: &Path) -> Result<(), String> {
        self.inner.remove(path)
    }
    fn connections(&self) -> Result<Vec<Connection>, String> {
        self.inner.connections()
    }
    fn save_connections(&self, connections: &[Connection]) -> Result<(), String> {
        if self.broken.load(Ordering::SeqCst) {
            return Err("The disk is full.".into());
        }
        self.inner.save_connections(connections)
    }
    fn saved(&self) -> Result<Vec<Saved>, String> {
        self.inner.saved()
    }
    fn keep_saved(&self, saved: &[Saved]) -> Result<(), String> {
        if self.broken.load(Ordering::SeqCst) {
            return Err("The disk is full.".into());
        }
        self.inner.keep_saved(saved)
    }
}

/// A project whose apply of the second version stopped under the name `dev`,
/// with the database disconnected.
fn stopped_under_dev(name: &str, broken: &Arc<AtomicBool>) -> (Client, VersionId, Connection) {
    let directory = folder(name);
    let world = MemoryWorld::new();
    world.put("shop.df", &std::fs::read(fixture("shop.df")).must());
    let flaky = Flaky {
        inner: world,
        broken: Arc::clone(broken),
    };
    let client = start_in(&directory, Box::new(flaky));
    let second = version_with(&client, "Color", Some("CREATE Item ItemNum=99 Name=Zed"));
    connect(&client, &directory, Some("crash@RUN"));
    assert!(!apply(&client, second.0).passed);
    connect(&client, &directory, None);
    call(&client, Command::Disconnect);
    let Reply::Connections(saved) = call(&client, Command::Connections) else {
        panic!("the connections")
    };
    (client, second, saved.into_iter().next().must())
}

fn rename_to(dev: &Connection, name: &str) -> Command {
    rename_of("dev", dev, name)
}

fn rename_of(from: &str, dev: &Connection, name: &str) -> Command {
    Command::ReplaceConnection {
        name: from.into(),
        connection: Connection {
            name: name.into(),
            ..dev.clone()
        },
    }
}

fn asks_whether_it_ran(client: &Client, name: &str, version: VersionId) {
    call(client, Command::Connect { name: name.into() });
    let message = refusal(client, apply_with(version, name));
    assert!(message.contains("say whether it ran"), "{message}");
}

#[test]
fn a_stopped_apply_is_found_under_the_new_name_in_a_project_that_was_not_open() {
    let broken = Arc::new(AtomicBool::new(false));
    let (client, second, dev) = stopped_under_dev("engine-fake-rename-away", &broken);
    let other = Command::CreateProject {
        path: "other.oxs".into(),
        df: Some("shop.df".into()),
    };
    call(&client, other);
    call(&client, rename_to(&dev, "qa"));
    assert_eq!(saved_names(&client), ["qa"]);
    call(
        &client,
        Command::OpenProject {
            path: "shop.oxs".into(),
        },
    );
    asks_whether_it_ran(&client, "qa", second);
}

#[test]
fn a_rename_that_cannot_be_saved_leaves_the_records_and_a_retry_ends_right() {
    let broken = Arc::new(AtomicBool::new(false));
    let (client, second, dev) = stopped_under_dev("engine-fake-rename-fails", &broken);
    broken.store(true, Ordering::SeqCst);
    assert!(refusal(&client, rename_to(&dev, "qa")).contains("disk is full"));
    assert!(refusal(&client, rename_to(&dev, "qa")).contains("disk is full"));
    assert_eq!(saved_names(&client), ["dev"]);
    assert!(!record(&client).done);

    broken.store(false, Ordering::SeqCst);
    call(&client, rename_to(&dev, "qa"));
    assert_eq!(saved_names(&client), ["qa"]);
    let kept = record(&client);
    assert_eq!((kept.connection.as_str(), kept.done), ("qa", false));
    asks_whether_it_ran(&client, "qa", second);
}

fn refused(client: &Client, command: Command) -> String {
    let failure = client.call(command).err().must();
    assert_eq!(
        failure.kind,
        oxabl_schema_api::FailureKind::Refused,
        "{}",
        failure.message
    );
    failure.message
}

fn apply_with(version: VersionId, confirm: &str) -> Command {
    Command::ApplyMigration {
        version,
        confirm: confirm.into(),
        script_ran: None,
        plan: None,
    }
}

/// The versions of the steps that name one, in order and without repeats.
fn versions_of(simulation: &Simulation) -> Vec<u32> {
    let mut seen: Vec<u32> = Vec::new();
    for version in simulation.steps.iter().filter_map(|step| step.version) {
        if seen.last() != Some(&version.0) {
            seen.push(version.0);
        }
    }
    seen
}

/// Simulates a version, and agrees to the scripts that the refusal names.
fn simulate(client: &Client, version: VersionId) -> Simulation {
    let ask = |scripts: Option<String>| {
        client.call(Command::SimulateMigration {
            version,
            run_scripts: scripts.is_some(),
            scripts,
            plan: None,
        })
    };
    let answer = match ask(None) {
        Err(failure) if failure.consent.is_some() => ask(failure.consent),
        answer => answer,
    };
    match answer {
        Ok(Reply::Simulation(simulation)) => simulation,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_record_of_the_database_decides_what_runs_next() {
    let directory = folder("engine-fake-record");
    let client = start(&directory);
    let second = version_with(&client, "Color", None);
    let third = version_with(&client, "Size", Some("CREATE Item ItemNum=98 Name=Yes"));
    let fourth = version_with(&client, "Mark", None);

    assert_eq!(
        refused(&client, apply_with(second, "other")),
        "Type dev to apply version 2."
    );
    assert_eq!(
        refused(&client, apply_with(fourth, "")),
        "Type dev to apply version 4."
    );
    let fresh = simulate(&client, fourth);
    assert!(fresh.passed, "{fresh:?}");
    assert_eq!(versions_of(&fresh), [4]);

    assert!(apply(&client, second.0).passed);
    assert_eq!(
        refused(&client, apply_with(second, "dev")),
        "The database of dev is already at version 2."
    );
    assert_eq!(
        refused(&client, apply_with(fourth, "nope")),
        "Type dev to apply 2 versions, 3 to 4."
    );
    assert_eq!(versions_of(&simulate(&client, fourth)), [3, 4]);
    assert_eq!(versions_of(&simulate(&client, second)), [2]);

    connect(&client, &directory, Some("crash@RUN"));
    assert!(!apply(&client, third.0).passed);
    let stopped = record(&client);
    assert!(!stopped.done);
    assert_eq!((stopped.from, stopped.to), (Some(second), third));
    connect(&client, &directory, None);
    assert_eq!(
        refused(&client, apply_with(second, "dev")),
        "Version 3 stopped in the database of dev. Apply it or a later version to finish it."
    );
    assert_eq!(versions_of(&simulate(&client, fourth)), [3, 4]);
    assert_eq!(versions_of(&simulate(&client, third)), [3]);
    assert_eq!(versions_of(&simulate(&client, second)), [2]);
    let asked = refused(&client, apply_with(fourth, "dev"));
    assert!(asked.contains("say whether it ran"), "{asked}");
    let answered = Command::ApplyMigration {
        version: fourth,
        confirm: "dev".into(),
        script_ran: Some(false),
        plan: None,
    };
    let Reply::Simulation(applied) = call(&client, answered) else {
        panic!("the steps")
    };
    assert!(applied.passed, "{applied:?}");
    assert!(record_done(&client, fourth));
    assert_eq!(versions_of(&simulate(&client, fourth)), [4]);
}

#[test]
fn the_schema_of_the_database_replaces_the_draft() {
    let directory = folder("engine-fake-import");
    let client = start(&directory);
    let with_color = version_with(&client, "Color", None);
    assert_eq!(with_color, VersionId(2));
    let Reply::Project(Some(project)) = call(&client, Command::ImportDatabase) else {
        panic!("the project")
    };
    assert_eq!((project.changed_objects, project.not_kept), (1, None));
    let compare = Command::Compare {
        from: oxabl_schema_api::VersionRef::Head,
        to: oxabl_schema_api::VersionRef::Draft,
        renames: Vec::new(),
    };
    let Reply::Changes(changes) = call(&client, compare) else {
        panic!("changes")
    };
    let item = changes
        .objects
        .iter()
        .find(|o| o.object.name == "Item")
        .must();
    assert!(item.members.iter().any(|m| m.object.name == "Color"));
    let against = Command::Compare {
        from: oxabl_schema_api::VersionRef::Database,
        to: oxabl_schema_api::VersionRef::Draft,
        renames: Vec::new(),
    };
    let Reply::Changes(same) = call(&client, against) else {
        panic!("changes")
    };
    assert!(same.objects.is_empty(), "{same:?}");
}

const DAY_MS: i64 = 24 * 3_600 * 1_000;

/// A project of the shop whose file already holds five measurements over four days.
fn measured_project(directory: &str) -> Client {
    let world = MemoryWorld::new();
    world.put("shop.df", &std::fs::read(fixture("shop.df")).must());
    let shelf = MemoryShelf::new();
    let parts = |world: &MemoryWorld, shelf: &MemoryShelf| Parts {
        world: Box::new(world.clone()),
        shelf: Box::new(shelf.clone()),
        dialer: Box::new(AblDialer::new()),
    };
    let client = Client::start(parts(&world, &shelf));
    let create = Command::CreateProject {
        path: "shop.oxs".into(),
        df: Some("shop.df".into()),
    };
    call(&client, create);
    call(&client, Command::CloseProject);
    let mut store =
        oxabl_schema_store::Shelf::open(&shelf, std::path::Path::new("shop.oxs")).must();
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .must()
            .as_millis(),
    )
    .must();
    for at in 0..5_i64 {
        let area = oxabl_schema_api::AreaSize {
            name: "Schema Area".into(),
            total_blocks: 1_000,
            used_blocks: u64::try_from(at + 1).must(),
            ..oxabl_schema_api::AreaSize::default()
        };
        let sample = oxabl_schema_api::Telemetry {
            taken_ms: now - (5 - at) * DAY_MS,
            uptime_s: u64::try_from(at).must() * 1_000,
            areas: vec![area],
            ..oxabl_schema_api::Telemetry::default()
        };
        store.record(&sample).must();
    }
    drop(store);
    call(
        &client,
        Command::OpenProject {
            path: "shop.oxs".into(),
        },
    );
    connect(&client, directory, None);
    client
}

fn area_points(client: &Client) -> usize {
    let Reply::Forecasts(forecasts) = call(client, Command::Forecasts) else {
        panic!("forecasts")
    };
    let found = forecasts
        .iter()
        .find(|f| f.title == "Area Schema Area fills up");
    found.map_or(0, |forecast| forecast.measured.len())
}

#[test]
fn a_forecast_reads_the_measurements_up_to_now() {
    let directory = folder("engine-fake-forecast");
    let client = measured_project(&directory);
    assert_eq!(area_points(&client), 5);
    assert_eq!(area_points(&client), 5);
    call(&client, Command::Measure);
    assert_eq!(area_points(&client), 6);
    call(&client, Command::Measure);
    assert_eq!(area_points(&client), 7);
}
