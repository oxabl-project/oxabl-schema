//! The history of one object follows it through the versions and its renames.

use oxabl_schema_api::{
    AttributeEdit, ChangeKind, Command, Edit, ObjectHistory, ObjectKind, ObjectName, RenameHint,
    Reply, VersionId,
};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

const SPORTS: &str = include_str!("../../image/tests/fixtures/sp2k.df");

fn call(client: &Client, command: Command) -> Reply {
    match client.call(command.clone()) {
        Ok(reply) => reply,
        Err(failure) => panic!("{command:?} failed: {failure}"),
    }
}

fn field(table: &str, name: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Field,
        table: Some(table.into()),
        name: name.into(),
    }
}

fn table(name: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Table,
        table: None,
        name: name.into(),
    }
}

fn label(object: ObjectName, text: &str) -> Edit {
    Edit::Set {
        object,
        attribute: AttributeEdit {
            keyword: "LABEL".into(),
            value: Some(text.into()),
        },
    }
}

/// Commits one edit, and keeps `renames` with the new version.
fn commit(client: &Client, edit: Edit, renames: Vec<RenameHint>) {
    call(client, Command::Edit { edits: vec![edit] });
    let committed = call(
        client,
        Command::Commit {
            message: "step".into(),
            tag: None,
        },
    );
    let Reply::Committed(version) = committed else {
        panic!("a version");
    };
    if !renames.is_empty() {
        let save = Command::SaveMigration {
            version,
            scripts: Some(Vec::new()),
            renames: Some(renames),
        };
        call(client, save);
    }
}

fn history(client: &Client, object: ObjectName, before: Option<u32>, limit: u32) -> ObjectHistory {
    let command = Command::ObjectHistory {
        object,
        before: before.map(VersionId),
        limit,
    };
    let Reply::ObjectHistory(history) = call(client, command) else {
        panic!("a history");
    };
    history
}

fn versions(history: &ObjectHistory) -> Vec<(u32, Option<ChangeKind>)> {
    (history.entries.iter())
        .map(|e| (e.version.0, e.change.kind))
        .collect()
}

/// Seven versions: labels, a field rename and a table rename, both saved.
fn project() -> Client {
    let world = MemoryWorld::new();
    world.put("sports.df", SPORTS.as_bytes());
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let create = Command::CreateProject {
        path: "sports.oxs".into(),
        df: Some("sports.df".into()),
    };
    call(&client, create);
    commit(&client, label(field("Customer", "Name"), "Who"), Vec::new());
    commit(
        &client,
        label(field("Customer", "City"), "Town"),
        Vec::new(),
    );
    let rename = Edit::Rename {
        object: field("Customer", "Name"),
        new_name: "FullName".into(),
    };
    let hint = RenameHint {
        object: field("Customer", "Name"),
        new_name: "FullName".into(),
    };
    commit(&client, rename, vec![hint]);
    commit(
        &client,
        label(field("Customer", "FullName"), "Full name"),
        Vec::new(),
    );
    let rename = Edit::Rename {
        object: table("Customer"),
        new_name: "Client".into(),
    };
    let hint = RenameHint {
        object: table("Customer"),
        new_name: "Client".into(),
    };
    commit(&client, rename, vec![hint]);
    commit(
        &client,
        label(field("Client", "FullName"), "Name"),
        Vec::new(),
    );
    client
}

#[test]
fn a_field_and_its_table_are_followed_through_saved_renames() {
    let client = project();
    let changed = Some(ChangeKind::Changed);
    let whole = history(&client, field("Client", "FullName"), None, 100);
    assert_eq!(
        versions(&whole),
        [
            (7, changed),
            (5, changed),
            (4, Some(ChangeKind::Renamed)),
            (2, changed),
            (1, Some(ChangeKind::Added)),
        ]
    );
    assert_eq!(whole.next, None);
    let label = &whole.entries[0].change.attributes[0];
    assert_eq!(label.keyword, "LABEL");

    let table_history = history(&client, table("Client"), None, 100);
    let found: Vec<u32> = table_history.entries.iter().map(|e| e.version.0).collect();
    assert_eq!(found, [7, 6, 5, 4, 3, 2, 1]);
    assert_eq!(
        table_history.entries[1].change.kind,
        Some(ChangeKind::Renamed)
    );
}

#[test]
fn a_history_comes_in_pages_that_say_how_the_object_was_named() {
    let client = project();
    let first = history(&client, field("Client", "FullName"), None, 2);
    assert_eq!(versions(&first).len(), 2);
    assert_eq!(first.next, Some(VersionId(5)));
    assert_eq!(first.next_object, Some(field("Customer", "FullName")));
    let object = first
        .next_object
        .clone()
        .unwrap_or_else(|| panic!("a name"));
    let second = history(&client, object, first.next.map(|v| v.0), 2);
    let found: Vec<u32> = second.entries.iter().map(|e| e.version.0).collect();
    assert_eq!(found, [4, 2]);
    assert_eq!(second.next_object, Some(field("Customer", "Name")));
    let object = second
        .next_object
        .clone()
        .unwrap_or_else(|| panic!("a name"));
    let third = history(&client, object, second.next.map(|v| v.0), 2);
    assert_eq!(versions(&third), [(1, Some(ChangeKind::Added))]);
    assert_eq!(third.next, None);
}
