//! An export into the folder of an earlier export keeps every file that a person changed.

mod common;

use common::Must;
use oxabl_schema_api::{Command, FailureKind, ImportMode, Reply, VersionRef};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

const TRAILER: &str = ".\nPSC\ncpstream=UTF-8\n.\n0000000000\n";

const OLD: &str = "ADD TABLE \"Alpha\"\n  AREA \"Data\"\n\n\
    ADD FIELD \"Keep\" OF \"Alpha\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  ORDER 10\n\n\
    ADD FIELD \"Other\" OF \"Alpha\" AS integer\n  FORMAT \">>9\"\n  INITIAL 0\n  ORDER 20\n\n";

const NEW: &str = "ADD TABLE \"Alpha\"\n  AREA \"Data\"\n\n\
    ADD FIELD \"Keep\" OF \"Alpha\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  ORDER 10\n\n";

fn start() -> (Client, MemoryWorld) {
    let world = MemoryWorld::new();
    world.put("old.df", format!("{OLD}{TRAILER}").as_bytes());
    world.put("new.df", format!("{NEW}{TRAILER}").as_bytes());
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let create = Command::CreateProject {
        path: "p.oxs".into(),
        df: Some("old.df".into()),
    };
    client.call(create).must();
    let import = Command::ImportDf {
        path: "new.df".into(),
        mode: ImportMode::Replace,
    };
    client.call(import).must();
    (client, world)
}

fn export(client: &Client) -> Result<Vec<String>, oxabl_schema_api::Failure> {
    let plan = Command::ExportPlan {
        from: VersionRef::Head,
        to: VersionRef::Draft,
        renames: Vec::new(),
        directory: "out".into(),
    };
    match client.call(plan)? {
        Reply::Files(files) => Ok(files),
        other => panic!("files: {other:?}"),
    }
}

#[test]
fn an_export_stops_at_a_script_of_the_same_name_that_a_person_changed() {
    let (client, world) = start();
    let files = export(&client).must();
    let script = files.iter().find(|file| file.contains("before/")).must();
    let others: Vec<&String> = (files.iter())
        .filter(|file| *file != script && !file.ends_with("migration.json"))
        .collect();
    assert!(!others.is_empty(), "{files:?}");
    assert_eq!(export(&client).must(), files);
    let mut mine = world.get(script).must();
    mine.extend_from_slice(b"/* mine */\n");
    world.put(script, &mine);
    for other in &others {
        world.put(other, b"kept");
    }
    let refused = export(&client).expect_err("a refusal");
    assert_eq!(refused.kind, FailureKind::Refused);
    assert!(
        refused
            .message
            .ends_with("is in the new export, and it was changed. Choose another folder."),
        "{}",
        refused.message
    );
    assert_eq!(world.get(script).must(), mine);
    for other in others {
        assert_eq!(world.get(other).must(), b"kept");
    }
}
