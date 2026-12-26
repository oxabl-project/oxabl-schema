//! A plan that is asked for with new renames keeps the renames that its version holds.

mod common;

use common::Must;
use oxabl_schema_api::{
    Command, Edit, ObjectKind, ObjectName, RenameHint, Reply, VersionId, VersionRef,
};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

const BASE: &str = "ADD TABLE \"Item\"\n  AREA \"Data\"\n\n\
    ADD FIELD \"Price\" OF \"Item\" AS decimal\n  FORMAT \">>9.99\"\n  INITIAL 0\n  DECIMALS 2\n  ORDER 10\n\n\
    ADD FIELD \"Weight\" OF \"Item\" AS decimal\n  FORMAT \">>9.99\"\n  INITIAL 0\n  DECIMALS 2\n  ORDER 20\n\n\
    .\nPSC\ncpstream=UTF-8\n.\n0000000000\n";

fn field(name: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Field,
        table: Some("Item".into()),
        name: name.into(),
    }
}

fn hint(old: &str, new: &str) -> RenameHint {
    RenameHint {
        object: field(old),
        new_name: new.into(),
    }
}

fn renames_of(client: &Client, asked: Vec<RenameHint>) -> Vec<RenameHint> {
    let plan = Command::PlanMigration {
        from: VersionRef::Version(VersionId(1)),
        to: VersionRef::Version(VersionId(2)),
        renames: asked,
    };
    let Reply::Migration(migration) = client.call(plan).must() else {
        panic!("a migration")
    };
    migration.renames
}

#[test]
fn a_new_rename_does_not_replace_the_renames_that_the_version_holds() {
    let world = MemoryWorld::new();
    world.put("base.df", BASE.as_bytes());
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let create = Command::CreateProject {
        path: "p.oxs".into(),
        df: Some("base.df".into()),
    };
    client.call(create).must();
    let renames = [("Price", "Cost"), ("Weight", "Mass")].map(|(old, new)| Edit::Rename {
        object: field(old),
        new_name: new.into(),
    });
    client
        .call(Command::Edit {
            edits: renames.to_vec(),
        })
        .must();
    let commit = Command::Commit {
        message: "Renames".into(),
        tag: None,
    };
    client.call(commit).must();
    let keep = Command::SaveMigration {
        version: VersionId(2),
        scripts: Vec::new(),
        renames: vec![hint("Price", "Cost")],
    };
    client.call(keep).must();
    assert_eq!(renames_of(&client, Vec::new()), [hint("Price", "Cost")]);
    let both = renames_of(&client, vec![hint("Weight", "Mass")]);
    assert_eq!(both.len(), 2, "{both:?}");
    assert!(both.contains(&hint("Price", "Cost")) && both.contains(&hint("Weight", "Mass")));
    let answer = renames_of(&client, vec![hint("Price", "Weight2")]);
    assert_eq!(answer, [hint("Price", "Weight2")]);
}
