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
    Access, Command, Connection, ConnectionState, Edit, MigrationScript, Reply, RowQuery,
    ScriptPhase, Simulation, VersionId,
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
    let simulated = simulation(call(
        &client,
        Command::SimulateMigration {
            version: second,
            run_scripts: true,
        },
    ));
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
