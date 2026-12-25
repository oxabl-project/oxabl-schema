//! A migration from a schema that left attributes out does not touch them in a real database.
//! It runs only when asked, with
//! `cargo test -p oxabl_schema_engine --test openedge_kept -- --ignored`, and needs the variables
//! of `openedge.rs`. The test keeps its files in the folder `kept` of the scratch folder.

mod common;

use std::process::Command as Process;

use common::Must;
use oxabl_schema_api::{
    Access, Command, Connection, ConnectionState, Edit, Project, Reply, VersionId,
};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts};
use oxabl_schema_link::AblDialer;

const GATE: &str = "ADD TABLE \"Gate\"\n  AREA \"Schema Area\"\n  CAN-WRITE \"admin\"\n  \
                    DUMP-NAME \"gate\"\n\n\
                    ADD FIELD \"Code\" OF \"Gate\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  \
                    POSITION 2\n  MAX-WIDTH 16\n  VIEW-AS \"VIEW-AS FILL-IN SIZE 8 BY 1\"\n  \
                    ORDER 10\n\n\
                    ADD INDEX \"Code\" ON \"Gate\"\n  AREA \"Schema Area\"\n  UNIQUE\n  PRIMARY\n  \
                    INDEX-FIELD \"Code\" ASCENDING\n\n";

const NOTE: &str = "ADD FIELD \"Note\" OF \"Gate\" AS character\n  FORMAT \"x(20)\"\n  INITIAL \"\"\n  \
                    POSITION 3\n  MAX-WIDTH 40\n  ORDER 20\n\n";

const ASK: &str = "FIND FIRST _File WHERE _File._File-Name = \"Gate\" NO-LOCK.\n\
                   PUT UNFORMATTED \"CAN-WRITE=\" _File._Can-Write SKIP.\n\
                   FOR EACH _Field OF _File NO-LOCK:\n    \
                   PUT UNFORMATTED \"FIELD \" _Field._Field-Name \" VIEW-AS=\" _Field._View-As SKIP.\n\
                   END.\n";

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
        folder: format!("{}/kept", read("OXS_OPENEDGE_SCRATCH")),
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

    /// A served database with the table of [`GATE`], as OpenEdge loads it with its own program.
    fn start(&self) {
        let (f, d) = (&self.folder, &self.dlc);
        self.shell(&format!(
            "rm -rf {f} && mkdir -p {f} && cd {f} && {d}/bin/prodb shop empty >/dev/null && \
             cat > gate.df <<'DF'\n{GATE}.\nPSC\ncpstream=UTF-8\n.\n0000000000\nDF\n\
             printf 'CREATE ALIAS DICTDB FOR DATABASE shop.\\nRUN prodict/load_df.p (\"{f}/gate.df\").\\nQUIT.\\n' > load.p && \
             DLC={d} TERM=xterm {d}/bin/_progres -b shop -1 -p load.p >/dev/null && \
             test ! -s shop.e && {d}/bin/proserve shop >/dev/null"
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

fn import_database(client: &Client) -> Project {
    match call(client, Command::ImportDatabase) {
        Reply::Project(Some(project)) => project,
        other => panic!("no project: {other:?}"),
    }
}

fn asked(client: &Client) -> String {
    let run = Command::RunScript {
        abl: ASK.into(),
        confirm: "openedge".into(),
    };
    let Reply::ScriptRun(ran) = call(client, run) else {
        panic!("a run")
    };
    assert!(ran.passed, "{}", ran.output);
    ran.output
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_migration_leaves_the_attributes_that_the_schema_did_not_keep_in_the_database() {
    let place = place();
    place.start();
    let client = Client::start(Parts {
        world: Box::new(MemoryWorld::new()),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    });
    let create = Command::CreateProject {
        path: "kept.oxs".into(),
        df: None,
    };
    call(&client, create);
    let save = Command::SaveConnection {
        connection: place.connection(),
    };
    call(&client, save);
    let connect = Command::Connect {
        name: "openedge".into(),
    };
    let connected = call(&client, connect);
    assert!(matches!(
        connected,
        Reply::ConnectionState(ConnectionState::Connected { .. })
    ));
    let before = asked(&client);
    assert!(before.contains("CAN-WRITE=admin"), "{before}");
    assert!(
        before.contains("Code VIEW-AS=VIEW-AS FILL-IN SIZE 8 BY 1"),
        "{before}"
    );

    let imported = import_database(&client);
    assert_eq!(
        imported.not_kept.as_deref(),
        Some("Not kept: CAN-WRITE on 1 table (Gate). An export leaves them out.")
    );
    let first = commit(&client, "The database");
    call(
        &client,
        Command::Edit {
            edits: vec![Edit::Add { df: NOTE.into() }],
        },
    );
    let second = commit(&client, "Add Note");
    let apply = Command::ApplyMigration {
        version: second,
        confirm: "openedge".into(),
        script_ran: None,
    };
    let Reply::Simulation(applied) = call(&client, apply) else {
        panic!("a simulation")
    };
    println!("{applied:?}");
    assert!(applied.passed);
    assert_ne!(first, second);

    let after = asked(&client);
    assert_eq!(
        after.lines().find(|l| l.starts_with("CAN-WRITE")),
        Some("CAN-WRITE=admin")
    );
    assert!(
        after.contains("Code VIEW-AS=VIEW-AS FILL-IN SIZE 8 BY 1"),
        "{after}"
    );
    assert!(after.contains("FIELD Note "), "{after}");
    assert_eq!(
        import_database(&client).not_kept.as_deref(),
        Some("Not kept: CAN-WRITE on 1 table (Gate). An export leaves them out.")
    );
    drop(client);
    place.stop();
}
