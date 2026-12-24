//! The engine over the fake runtime, through the real link. The test program
//! starts itself as the fake: its test `fake_avm` serves when its arguments
//! name the fake.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::Must;
use oxabl_schema_api::{
    Access, AppliedMigration, Command, Connection, ConnectionState, Edit, MigrationScript,
    PageDirection, Reply, RowQuery, ScriptPhase, SearchQuery, Simulation, VersionId,
};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts};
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
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("engine-fake");
    if path.exists() {
        std::fs::remove_dir_all(&path).must();
    }
    std::fs::create_dir_all(&path).must();
    path.display().to_string()
}

fn connection(directory: &str, fault: Option<&str>) -> Command {
    let mut words: Vec<String> = vec![
        "--df".into(),
        fixture("shop.df"),
        "--rows".into(),
        fixture("shop.rows"),
        "--state".into(),
        "{directory}/state".into(),
    ];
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
    let apply = Command::ApplyMigration {
        version: VersionId(version),
        confirm: "dev".into(),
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
                scripts,
                renames: Vec::new(),
            },
        );
    }
    version
}

fn start(directory: &str) -> Client {
    let world = MemoryWorld::new();
    world.put("shop.df", &std::fs::read(fixture("shop.df")).must());
    let client = Client::start(Parts {
        world: Box::new(world),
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
    let simulated = Command::SimulateMigration { version: second };
    let Reply::Simulation(simulation) = call(&client, simulated) else {
        panic!("a simulation")
    };
    assert!(
        simulation
            .steps
            .iter()
            .any(|s| s.name == "Load part 1" && s.passed),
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
        ("Load part 1".to_string(), true),
        ("Run fill-Color".to_string(), false),
    ];
    assert_eq!(names_of(&stopped), crashed);
    let kept = record(&client);
    assert!(!kept.done);
    assert_eq!(kept.steps.len(), 2);

    connect(&client, &directory, None);
    let finished = apply(&client, second.0);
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
    assert_eq!(cancelled.steps[0].name, "Load part 1");
    assert_eq!(cancelled.steps[0].message.as_deref(), Some("Cancelled."));
    connect(client, directory, None);
    let finished = apply(client, third.0);
    assert!(finished.passed, "{finished:?}");
    assert!(record_done(client, third));
    let again = client.call(Command::ApplyMigration {
        version: third,
        confirm: "dev".into(),
    });
    assert!(again.is_err());
}

fn record_done(client: &Client, version: VersionId) -> bool {
    let record = record(client);
    record.to == version && record.done && record.schema_digest.is_some()
}
