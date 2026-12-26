//! A plan that is asked for with new renames keeps the renames that its version holds.

mod common;

use common::Must;
use oxabl_schema_api::{
    Command, Edit, MigrationScript, ObjectKind, ObjectName, RenameHint, Reply, ScriptPhase,
    VersionId, VersionRef,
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

/// A project whose version 2 has two fields of version 1 under new names.
fn renamed() -> Client {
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
    client
}

fn save(client: &Client, scripts: Option<Vec<MigrationScript>>, renames: Option<Vec<RenameHint>>) {
    let save = Command::SaveMigration {
        version: VersionId(2),
        scripts,
        renames,
    };
    client.call(save).must();
}

fn saved(client: &Client) -> (Vec<RenameHint>, Vec<String>) {
    let read = Command::Migration {
        version: VersionId(2),
    };
    let Reply::Migration(migration) = client.call(read).must() else {
        panic!("a migration")
    };
    let own = migration.scripts.iter().filter(|script| !script.generated);
    let names = own.map(|script| script.name.clone()).collect();
    (migration.renames, names)
}

#[test]
fn a_new_rename_does_not_replace_the_renames_that_the_version_holds() {
    let client = renamed();
    let keep = Command::SaveMigration {
        version: VersionId(2),
        scripts: Some(Vec::new()),
        renames: Some(vec![hint("Price", "Cost")]),
    };
    client.call(keep).must();
    assert_eq!(renames_of(&client, Vec::new()), [hint("Price", "Cost")]);
    let both = renames_of(&client, vec![hint("Weight", "Mass")]);
    assert_eq!(both.len(), 2, "{both:?}");
    assert!(both.contains(&hint("Price", "Cost")) && both.contains(&hint("Weight", "Mass")));
    let answer = renames_of(&client, vec![hint("Price", "Weight2")]);
    assert_eq!(answer, [hint("Price", "Weight2")]);
}

#[test]
fn a_rename_in_other_letters_is_the_same_rename() {
    let client = renamed();
    save(&client, None, Some(vec![hint("Price", "Cost")]));
    let mut upper = hint("PRICE", "Cost");
    upper.object.table = Some("ITEM".into());
    assert_eq!(renames_of(&client, vec![upper.clone()]), [upper.clone()]);
    save(&client, None, Some(vec![hint("Price", "Cost"), upper]));
    assert_eq!(saved(&client).0, [hint("Price", "Cost")]);
}

#[test]
fn a_save_keeps_what_it_does_not_name() {
    let client = renamed();
    let script = MigrationScript {
        name: "check".into(),
        phase: ScriptPhase::After,
        abl: "MESSAGE 1.".into(),
        generated: false,
    };
    let cost = vec![hint("Price", "Cost")];
    save(&client, Some(vec![script]), None);
    save(&client, None, Some(cost.clone()));
    assert_eq!(saved(&client), (cost.clone(), vec!["check".to_string()]));
    save(&client, Some(Vec::new()), None);
    assert_eq!(saved(&client), (cost, Vec::new()));
    save(&client, None, Some(Vec::new()));
    assert_eq!(saved(&client), (Vec::new(), Vec::new()));
}
