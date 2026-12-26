//! The engine against a real OpenEdge runtime. It runs only when asked, with
//! `cargo test -p oxabl_schema_engine --test openedge -- --ignored`, and needs
//! the variables of the same test of `oxabl_schema_link`:
//!
//! - `OXS_OPENEDGE_EXEC`: a JSON array of words that run a command where
//!   OpenEdge is, with `DLC` set, such as a `docker exec -i` of a container;
//! - `OXS_OPENEDGE_SCRATCH`: a folder there that the test may fill and empty;
//! - `OXS_OPENEDGE_DLC`: the OpenEdge install there.
//!
//! The test keeps its files in the folder `engine` of the scratch folder.

mod common;
#[path = "common/openedge.rs"]
mod place;

use oxabl_schema_api::{
    Command, ConnectionState, Edit, MigrationScript, ObjectKind, ObjectName, Reply, RowQuery,
    ScriptPhase, Simulation, VersionId,
};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts};
use oxabl_schema_link::AblDialer;
use place::Place;

const SCHEMA: &str = include_str!("../../link/tests/fixtures/shop.df");

const DATA: &str = "DEFINE VARIABLE i AS INTEGER NO-UNDO.
DO i = 1 TO 20 TRANSACTION:
    CREATE Item.
    ASSIGN Item.ItemNum = i
           Item.Name = \"Item \" + STRING(i, \"999\").
END.
";

impl Place {
    /// A served database with no tables.
    fn start(&self) {
        self.shell(&format!(
            "rm -rf {f} && mkdir -p {f} && cd {f} && {d}/bin/prodb shop empty >/dev/null && {d}/bin/proserve shop >/dev/null",
            f = self.folder,
            d = self.dlc
        ));
    }
}

fn place() -> Place {
    Place::new("engine")
}

fn call(client: &Client, command: Command) -> Reply {
    match client.call(command.clone()) {
        Ok(reply) => reply,
        Err(failure) => panic!("{command:?} failed: {failure}"),
    }
}

fn simulation(reply: Reply) -> Simulation {
    let Reply::Simulation(simulation) = reply else {
        panic!("a simulation")
    };
    println!("{simulation:?}");
    simulation
}

fn commit(client: &Client, df: String, message: &str) -> VersionId {
    call(
        client,
        Command::Edit {
            edits: vec![Edit::Add { df }],
        },
    );
    let commit = Command::Commit {
        message: message.into(),
        tag: None,
    };
    let Reply::Committed(version) = call(client, commit) else {
        panic!("a version")
    };
    version
}

fn apply_command(version: VersionId) -> Command {
    Command::ApplyMigration {
        version,
        confirm: "openedge".into(),
        script_ran: None,
        plan: None,
    }
}

fn apply(client: &Client, version: VersionId) -> Simulation {
    let Reply::Migration(seen) = call(client, Command::Migration { version }) else {
        panic!("a migration")
    };
    let mut command = apply_command(version);
    if let Command::ApplyMigration { plan, .. } = &mut command {
        *plan = Some(seen.digest);
    }
    simulation(call(client, command))
}

/// Simulates `version`, and lets its scripts run as a person does.
fn simulate_agreed(client: &Client, version: VersionId) -> Simulation {
    let asked = Command::SimulateMigration {
        version,
        run_scripts: false,
        scripts: None,
        plan: None,
    };
    let consent = client.call(asked).err().and_then(|failure| failure.consent);
    let agreed = Command::SimulateMigration {
        version,
        run_scripts: true,
        scripts: consent,
        plan: None,
    };
    simulation(call(client, agreed))
}

fn measured(client: &Client) {
    call(client, Command::Measure);
    let rows = RowQuery {
        table: "Item".into(),
        limit: 10,
        ..RowQuery::default()
    };
    call(client, Command::Rows { query: rows });
    call(client, Command::Measure);
    let Reply::History(history) = call(client, Command::History { limit: 10 }) else {
        panic!("history")
    };
    assert_eq!(history.len(), 2);
    let reads = |at: usize| history[at].activity.record_reads;
    println!("record reads: {} then {}", reads(0), reads(1));
    assert!(reads(1) > reads(0));
}

fn second_version(client: &Client) -> VersionId {
    let size = "ADD FIELD \"Size\" OF \"Item\" AS character\n  FORMAT \"x(4)\"\n  INITIAL \"M\"\n  POSITION 9\n  ORDER 90\n\n";
    let version = commit(client, size.to_string(), "Add Size");
    let scripts = vec![MigrationScript {
        name: "fill-size".into(),
        phase: ScriptPhase::After,
        abl:
            "FOR EACH Item EXCLUSIVE-LOCK WHERE Item.ItemNum > 10:\n    Item.Size = \"L\".\nEND.\n"
                .into(),
        generated: false,
    }];
    let save = Command::SaveMigration {
        version,
        scripts: Some(scripts),
        renames: Some(Vec::new()),
    };
    call(client, save);
    version
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_migration_goes_through_a_test_database_into_openedge() {
    let place = place();
    place.start();
    let world = MemoryWorld::new();
    let client = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    });
    let create = Command::CreateProject {
        path: "shop.oxs".into(),
        df: None,
    };
    call(&client, create);
    let first = commit(&client, SCHEMA.to_string(), "The shop");
    call(
        &client,
        Command::SaveConnection {
            connection: place.connection(),
        },
    );
    let connected = call(
        &client,
        Command::Connect {
            name: "openedge".into(),
        },
    );
    assert!(matches!(
        connected,
        Reply::ConnectionState(ConnectionState::Connected { .. })
    ));
    assert!(apply(&client, first).passed);
    let run = Command::RunScript {
        abl: DATA.into(),
        confirm: "openedge".into(),
    };
    let Reply::ScriptRun(ran) = call(&client, run) else {
        panic!("a run")
    };
    assert!(ran.passed, "{}", ran.output);
    measured(&client);
    let second = second_version(&client);
    let simulated = simulate_agreed(&client, second);
    assert!(simulated.passed);
    assert!(apply(&client, second).passed);
    let again = client.call(apply_command(second));
    println!("{again:?}");
    assert!(again.is_err());
    let sizes = RowQuery {
        table: "Item".into(),
        fields: vec!["Size".into()],
        limit: 20,
        ..RowQuery::default()
    };
    let Reply::Rows(page) = call(&client, Command::Rows { query: sizes }) else {
        panic!("rows")
    };
    let values: Vec<_> = page.rows.iter().map(|row| row.values[0].clone()).collect();
    println!("sizes: {values:?}");
    assert_eq!(values[0].as_deref(), Some("M"));
    assert_eq!(values[19].as_deref(), Some("L"));
    drop(client);
    place.stop();
}

/// A served database with `schema` applied as the first version of a project.
fn shop_on_openedge(place: &Place, schema: String) -> Client {
    place.start();
    let client = Client::start(Parts {
        world: Box::new(MemoryWorld::new()),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    });
    let create = Command::CreateProject {
        path: "shop.oxs".into(),
        df: None,
    };
    call(&client, create);
    let first = commit(&client, schema, "The shop");
    let connection = place.connection();
    call(&client, Command::SaveConnection { connection });
    let connect = Command::Connect {
        name: "openedge".into(),
    };
    call(&client, connect);
    assert!(apply(&client, first).passed);
    client
}

/// A table with a field and an index, as the window makes them: no area.
const NOTE: &str = "ADD TABLE \"Note\"\n  DUMP-NAME \"note\"\n\nADD FIELD \"NoteNum\" OF \"Note\" AS integer\n  FORMAT \"->,>>>,>>9\"\n  INITIAL \"0\"\n  ORDER 10\n\nADD INDEX \"NoteNum\" ON \"Note\"\n  UNIQUE\n  PRIMARY\n  INDEX-FIELD \"NoteNum\" ASCENDING\n\n";

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_table_made_with_no_area_ends_as_done() {
    let mut place = place();
    place.folder = format!("{}-area", place.folder);
    let client = shop_on_openedge(&place, SCHEMA.to_string());
    let note = commit(&client, NOTE.to_string(), "Notes");
    assert!(apply(&client, note).passed);
    let Reply::Applied(records) = call(&client, Command::Applied) else {
        panic!("the records")
    };
    assert!(records.iter().all(|record| record.done), "{records:?}");
    let size = second_version(&client);
    assert!(apply(&client, size).passed);
    drop(client);
    place.stop();
}

/// A table whose trigger procedure is nowhere to be found.
const LOG: &str = "ADD TABLE \"Log\"\n  DUMP-NAME \"log\"\n  TABLE-TRIGGER \"CREATE\" NO-OVERRIDE PROCEDURE \"oxs/nowhere.p\" CRC \"?\"\n\nADD FIELD \"LogNum\" OF \"Log\" AS integer\n  FORMAT \"->,>>>,>>9\"\n  INITIAL \"0\"\n  ORDER 10\n\n";

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn test_rows_fire_no_trigger() {
    let mut place = place();
    place.folder = format!("{}-trigger", place.folder);
    let client = shop_on_openedge(&place, format!("{LOG}{SCHEMA}"));
    let text = "ADD FIELD \"Body\" OF \"Log\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  ORDER 20\n\n";
    let second = commit(&client, text.to_string(), "Log text");
    let simulate = Command::SimulateMigration {
        version: second,
        run_scripts: false,
        scripts: None,
        plan: None,
    };
    let simulated = simulation(call(&client, simulate));
    drop(client);
    place.stop();
    assert!(simulated.passed);
}

/// The words of a step's message from `/` on to the end of the file name.
fn path_in(message: &str) -> String {
    let at = message.find('/').unwrap_or(message.len());
    message[at..]
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string()
}

fn export_step(simulation: &Simulation) -> String {
    let step = simulation
        .steps
        .iter()
        .find(|step| step.name.contains("export"))
        .unwrap_or_else(|| panic!("an export step: {simulation:?}"));
    assert!(step.passed, "{step:?}");
    step.message.clone().unwrap_or_default()
}

/// A second export to the same file stops, and the first file stays.
fn export_twice_fails(client: &Client, version: VersionId) {
    let Reply::Migration(migration) = call(client, Command::Migration { version }) else {
        panic!("a migration")
    };
    let export = migration.scripts.iter().find(|s| s.name.contains("export"));
    let mut twice = export.cloned().unwrap_or_else(|| panic!("an export"));
    twice.name = "export-twice".into();
    twice.generated = false;
    let save = |scripts: Vec<MigrationScript>| Command::SaveMigration {
        version,
        scripts: Some(scripts),
        renames: Some(Vec::new()),
    };
    call(client, save(vec![twice]));
    let simulated = simulate_agreed(client, version);
    let failed = simulated.steps.iter().find(|step| !step.passed);
    let message = failed.and_then(|step| step.message.clone());
    assert!(
        message
            .as_deref()
            .is_some_and(|m| m.contains("is there already")),
        "{simulated:?}"
    );
    call(client, save(Vec::new()));
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn the_export_of_a_dropped_field_runs_again_into_the_same_file() {
    let mut place = place();
    place.folder = format!("{}-again", place.folder);
    let client = shop_on_openedge(&place, SCHEMA.to_string());
    let run = Command::RunScript {
        abl: DATA.into(),
        confirm: "openedge".into(),
    };
    call(&client, run);
    let size = second_version(&client);
    assert!(apply(&client, size).passed);
    let remove = Command::Edit {
        edits: vec![Edit::Remove {
            object: ObjectName {
                kind: ObjectKind::Field,
                table: Some("Item".into()),
                name: "Size".into(),
            },
        }],
    };
    call(&client, remove);
    let commit_drop = Command::Commit {
        message: "No size".into(),
        tag: None,
    };
    let Reply::Committed(dropped) = call(&client, commit_drop) else {
        panic!("a version")
    };
    let applied = apply(&client, dropped);
    assert!(applied.passed, "{applied:?}");
    let exports: Vec<_> = (applied.steps.iter())
        .filter(|step| step.name.contains("export"))
        .collect();
    assert_eq!(exports.len(), 2, "{applied:?}");
    let files: Vec<String> = (exports.iter())
        .map(|step| path_in(step.message.as_deref().unwrap_or_default()))
        .collect();
    assert_eq!(files[0], files[1], "{files:?}");
    let file = &files[0];
    place.shell(&format!(
        "test $(wc -l < '{file}') = 20 && ! test -e '{file}.new'"
    ));
    let run = file
        .rsplit_once('/')
        .and_then(|(folder, _)| folder.rsplit_once('/'))
        .map(|(run, _)| run.to_string())
        .unwrap_or_default();
    drop(client);
    place.shell(&format!("rm -r '{run}'"));
    place.stop();
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn the_rows_of_a_dropped_table_stay_in_a_folder_of_the_person() {
    let mut place = place();
    place.folder = format!("{}-export", place.folder);
    let client = shop_on_openedge(&place, format!("{NOTE}{SCHEMA}"));
    let rows = "DEFINE VARIABLE i AS INTEGER NO-UNDO.\nDO i = 1 TO 5 TRANSACTION:\n    CREATE Note.\n    Note.NoteNum = i.\nEND.\n";
    let run = Command::RunScript {
        abl: rows.into(),
        confirm: "openedge".into(),
    };
    call(&client, run);
    let remove = Command::Edit {
        edits: vec![Edit::Remove {
            object: ObjectName {
                kind: ObjectKind::Table,
                table: None,
                name: "Note".into(),
            },
        }],
    };
    call(&client, remove);
    let commit_drop = Command::Commit {
        message: "No notes".into(),
        tag: None,
    };
    let Reply::Committed(dropped) = call(&client, commit_drop) else {
        panic!("a version")
    };
    export_twice_fails(&client, dropped);
    let simulated = simulate_agreed(&client, dropped);
    assert!(simulated.passed);
    place.shell(&format!("test ! -e '{}/note.d'", place.folder));
    let applied = apply(&client, dropped);
    assert!(applied.passed);
    let message = export_step(&applied);
    let file = path_in(&message);
    println!("{message}");
    assert!(
        file.contains("/oxabl-schema/exports/openedge-"),
        "{message}"
    );
    let folder = file
        .rsplit_once('/')
        .map(|(f, _)| f.to_string())
        .unwrap_or_default();
    let run = folder
        .rsplit_once('/')
        .map(|(f, _)| f.to_string())
        .unwrap_or_default();
    let exports = run
        .rsplit_once('/')
        .map(|(f, _)| f.to_string())
        .unwrap_or_default();
    place.shell(&format!(
        "test $(wc -l < '{file}') = 5 && test $(stat -c %a '{exports}') = 700"
    ));
    drop(client);
    place.shell(&format!("rm -r '{run}'"));
    place.stop();
}

/// A field of text becomes a number: the test rows hold numbers, so the copy runs on them, and
/// its step says how many rows it read and wrote.
#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_simulation_of_text_that_becomes_a_number_copies_its_test_rows() {
    let mut place = place();
    place.folder = format!("{}-text", place.folder);
    let client = shop_on_openedge(&place, SCHEMA.to_string());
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
    let Reply::Committed(version) = call(
        &client,
        Command::Commit {
            message: "A number for a name".into(),
            tag: None,
        },
    ) else {
        panic!("a version")
    };
    let simulated = simulate_agreed(&client, version);
    drop(client);
    place.stop();
    assert!(simulated.passed, "{simulated:?}");
    let copy = simulated
        .steps
        .iter()
        .find(|step| step.name.starts_with("Run copy-item-name"));
    let said = copy
        .and_then(|step| step.message.clone())
        .unwrap_or_default();
    assert!(said.contains("rows written."), "{simulated:?}");
}
