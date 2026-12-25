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

use std::process::Command as Process;

use common::Must;
use oxabl_schema_api::{
    Access, Command, Connection, ConnectionState, Edit, MigrationScript, ObjectKind, ObjectName,
    Reply, RowQuery, ScriptPhase, Simulation, VersionId,
};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts};
use oxabl_schema_link::AblDialer;

const SCHEMA: &str = include_str!("../../link/tests/fixtures/shop.df");

const DATA: &str = "DEFINE VARIABLE i AS INTEGER NO-UNDO.
DO i = 1 TO 20 TRANSACTION:
    CREATE Item.
    ASSIGN Item.ItemNum = i
           Item.Name = \"Item \" + STRING(i, \"999\").
END.
";

struct Place {
    exec: Vec<String>,
    folder: String,
    dlc: String,
}

fn place() -> Place {
    let read = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let exec: Vec<String> = serde_json::from_str(&read("OXS_OPENEDGE_EXEC")).must();
    assert!(!exec.is_empty(), "OXS_OPENEDGE_EXEC names a command");
    Place {
        exec,
        folder: format!("{}/engine", read("OXS_OPENEDGE_SCRATCH")),
        dlc: read("OXS_OPENEDGE_DLC"),
    }
}

impl Place {
    fn shell(&self, script: &str) {
        let mut words = self.exec.clone();
        words.extend(["sh".into(), "-c".into(), script.into()]);
        let output = Process::new(&words[0]).args(&words[1..]).output().must();
        assert!(
            output.status.success(),
            "{script}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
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

    fn connection(&self) -> Connection {
        Connection {
            name: "openedge".into(),
            command: self.runtime(&format!("-db {}/shop", self.folder)),
            directory: None,
            runtime_directory: Some(self.folder.clone()),
            access: Access::Develop,
            scratch_command: self.runtime(""),
        }
    }

    /// A served database with no tables.
    fn start(&self) {
        self.shell(&format!(
            "rm -rf {f} && mkdir -p {f} && cd {f} && {d}/bin/prodb shop empty >/dev/null && {d}/bin/proserve shop >/dev/null",
            f = self.folder,
            d = self.dlc
        ));
    }

    fn stop(&self) {
        self.shell(&format!(
            "cd {f} && timeout 60 {d}/bin/proshut shop -by >/dev/null; rm -rf {f}",
            f = self.folder,
            d = self.dlc
        ));
    }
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
    }
}

fn apply(client: &Client, version: VersionId) -> Simulation {
    simulation(call(client, apply_command(version)))
}

/// Simulates `version`, and lets its scripts run as a person does.
fn simulate_agreed(client: &Client, version: VersionId) -> Simulation {
    let asked = Command::SimulateMigration {
        version,
        run_scripts: false,
        scripts: None,
    };
    let consent = client.call(asked).err().and_then(|failure| failure.consent);
    let agreed = Command::SimulateMigration {
        version,
        run_scripts: true,
        scripts: consent,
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
        scripts,
        renames: Vec::new(),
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
        scripts,
        renames: Vec::new(),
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
    let exports = folder
        .rsplit_once('/')
        .map(|(f, _)| f.to_string())
        .unwrap_or_default();
    place.shell(&format!(
        "test $(wc -l < '{file}') = 5 && test $(stat -c %a '{exports}') = 700"
    ));
    drop(client);
    place.shell(&format!("rm -r '{folder}'"));
    place.stop();
}
