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
    let renames = [("Price", "Cost"), ("Weight", "Mass")].map(|(old, new)| Edit::Rename {
        object: field(old),
        new_name: new.into(),
    });
    project(BASE, renames.to_vec())
}

/// A project whose version 2 is `base` with `renames`.
fn project(base: &str, renames: Vec<Edit>) -> Client {
    let world = MemoryWorld::new();
    world.put("base.df", base.as_bytes());
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let create = Command::CreateProject {
        path: "p.oxs".into(),
        df: Some("base.df".into()),
    };
    client.call(create).must();
    client.call(Command::Edit { edits: renames }).must();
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

/// A field of a renamed table can be named under the old or the new name of the table.
#[test]
fn a_rename_under_the_new_name_of_its_table_is_the_same_rename() {
    let client = renamed();
    let table = RenameHint {
        object: ObjectName {
            kind: ObjectKind::Table,
            table: None,
            name: "Item".into(),
        },
        new_name: "Goods".into(),
    };
    let held = vec![table.clone(), hint("Price", "Cost")];
    save(&client, None, Some(held.clone()));
    let mut again = hint("Price", "Cost");
    again.object.table = Some("GOODS".into());
    let planned = renames_of(&client, vec![again.clone()]);
    assert_eq!(planned, [again.clone(), table.clone()]);
    save(
        &client,
        None,
        Some(vec![table, hint("Price", "Cost"), again]),
    );
    assert_eq!(saved(&client).0, held);
}

/// `Goods` is the new name of one table and the old name of another, so its fields are those of
/// the other.
#[test]
fn a_table_that_takes_the_name_of_another_keeps_its_fields_apart() {
    let client = renamed();
    let table = |old: &str, new: &str| RenameHint {
        object: ObjectName {
            kind: ObjectKind::Table,
            table: None,
            name: old.into(),
        },
        new_name: new.into(),
    };
    let mut other = hint("Price", "Cost");
    other.object.table = Some("Goods".into());
    let all = vec![
        table("Item", "Goods"),
        table("Goods", "Stock"),
        hint("Price", "Cost"),
        other,
    ];
    save(&client, None, Some(all.clone()));
    assert_eq!(saved(&client).0, all);
}

/// The plan takes no hint under a name that one table leaves and another takes, so an answer
/// under it must not put away the held hint that keeps the data of the field.
#[test]
fn an_answer_that_the_plan_cannot_take_leaves_the_held_rename() {
    let (tables, _) = BASE.split_once(".\nPSC").unwrap_or_default();
    let base = format!("{}{BASE}", tables.replace("\"Item\"", "\"Goods\""));
    let object = |table: Option<&str>, name: &str| ObjectName {
        kind: table.map_or(ObjectKind::Table, |_| ObjectKind::Field),
        table: table.map(str::to_string),
        name: name.into(),
    };
    let steps = [
        (object(Some("Goods"), "Price"), "Cost"),
        (object(None, "Goods"), "Stock"),
        (object(None, "Item"), "Goods"),
    ];
    let edits = steps.map(|(object, new)| Edit::Rename {
        object,
        new_name: new.into(),
    });
    let client = project(&base, edits.to_vec());
    let rename = |object: ObjectName, new: &str| RenameHint {
        object,
        new_name: new.into(),
    };
    let held = vec![
        rename(object(None, "Goods"), "Stock"),
        rename(object(None, "Item"), "Goods"),
        rename(object(Some("Stock"), "Price"), "Cost"),
    ];
    save(&client, None, Some(held));
    let plan = Command::PlanMigration {
        from: VersionRef::Version(VersionId(1)),
        to: VersionRef::Version(VersionId(2)),
        renames: vec![rename(object(Some("Goods"), "Price"), "Cost")],
    };
    let Reply::Migration(migration) = client.call(plan).must() else {
        panic!("a migration")
    };
    let sections = format!("{:?}", migration.sections);
    assert!(!sections.contains("DROP FIELD"), "{sections}");
    assert!(sections.contains("RENAME FIELD"), "{sections}");
}
