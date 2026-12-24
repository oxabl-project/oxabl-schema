//! A project goes through its life by commands to a client.

use oxabl_schema_api::{
    AttributeEdit, ChangeKind, Command, Edit, Event, FailureKind, ObjectKind, ObjectName, Project,
    Reply, VersionId, VersionRef,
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

fn project(client: &Client) -> Project {
    match call(client, Command::Project) {
        Reply::Project(Some(project)) => project,
        other => panic!("no project: {other:?}"),
    }
}

fn customer_field(name: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Field,
        table: Some("Customer".into()),
        name: name.into(),
    }
}

fn set_label(label: &str) -> Command {
    Command::Edit {
        edits: vec![Edit::Set {
            object: customer_field("Name"),
            attribute: AttributeEdit {
                keyword: "LABEL".into(),
                value: Some(format!("\"{label}\"")),
            },
        }],
    }
}

fn start() -> (MemoryWorld, MemoryShelf, Client) {
    let world = MemoryWorld::new();
    world.put("sports.df", SPORTS.as_bytes());
    let shelf = MemoryShelf::new();
    let client = Client::start(memory_parts(&world, &shelf));
    let create = Command::CreateProject {
        path: "sports.oxs".into(),
        df: Some("sports.df".into()),
    };
    call(&client, create);
    (world, shelf, client)
}

#[test]
fn edits_undo_redo_and_commit() {
    let (_world, _shelf, client) = start();
    let events = client.events();
    assert_eq!(project(&client).head, Some(VersionId(1)));
    call(&client, set_label("Buyer"));
    let edited = project(&client);
    assert_eq!((edited.changed_objects, edited.can_undo), (1, true));
    assert!(matches!(
        events.try_recv(),
        Ok(Event::ProjectChanged { .. })
    ));
    let Reply::Summary(summary) = call(
        &client,
        Command::Summary {
            version: VersionRef::Draft,
        },
    ) else {
        panic!("a summary")
    };
    let customer = summary
        .tables
        .iter()
        .find(|t| t.name == "Customer")
        .expect("Customer");
    assert_eq!(customer.changed, Some(ChangeKind::Changed));
    call(&client, Command::Undo);
    assert_eq!(project(&client).changed_objects, 0);
    call(&client, Command::Redo);
    let commit = Command::Commit {
        message: "Rename a label".into(),
        tag: Some("v2".into()),
    };
    assert_eq!(call(&client, commit), Reply::Committed(VersionId(2)));
    let Reply::Versions(versions) = call(&client, Command::Versions) else {
        panic!("versions")
    };
    assert_eq!(versions.len(), 2);
    let Reply::Table(table) = call(
        &client,
        Command::Table {
            version: VersionRef::Tag("v2".into()),
            name: "customer".into(),
        },
    ) else {
        panic!("a table")
    };
    let name = table
        .fields
        .iter()
        .find(|f| f.name == "Name")
        .expect("Name");
    assert_eq!(name.label.as_deref(), Some("Buyer"));
    assert!(project(&client).revision > edited.revision);
}

#[test]
fn a_bad_edit_changes_nothing() {
    let (_world, _shelf, client) = start();
    let before = project(&client);
    let edits = vec![
        Edit::Rename {
            object: customer_field("Name"),
            new_name: "FullName".into(),
        },
        Edit::Remove {
            object: customer_field("NoSuchField"),
        },
    ];
    let failure = client
        .call(Command::Edit { edits })
        .expect_err("one edit is bad");
    assert_eq!(failure.kind, FailureKind::Invalid);
    assert_eq!(project(&client), before);
}

#[test]
fn find_ranks_names_first_and_marks_the_match() {
    let (_world, _shelf, client) = start();
    let find = Command::Find {
        text: "cust".into(),
        limit: 20,
    };
    let Reply::Matches(found) = call(&client, find) else {
        panic!("matches")
    };
    assert_eq!(found[0].object.kind, ObjectKind::Table);
    assert_eq!(found[0].text, "Customer");
    assert_eq!(found[0].ranges, vec![(0, 4)]);
}

#[test]
fn the_draft_outlives_the_client_and_export_keeps_the_code_page() {
    let (world, shelf, client) = start();
    call(&client, set_label("Käufer"));
    drop(client);
    let client = Client::start(memory_parts(&world, &shelf));
    call(
        &client,
        Command::OpenProject {
            path: "sports.oxs".into(),
        },
    );
    assert_eq!(project(&client).changed_objects, 1);
    let export = Command::ExportDf {
        version: VersionRef::Draft,
        path: "out.df".into(),
    };
    call(&client, export);
    let bytes = world.get("out.df").expect("written");
    assert!(bytes.windows(7).any(|w| w == b"K\xe4ufer\""));
    assert!(String::from_utf8_lossy(&bytes).contains("cpstream=ISO8859-15"));
}

#[test]
fn a_delta_file_applies_over_the_draft() {
    let (world, _shelf, client) = start();
    let delta = "UPDATE FIELD \"Name\" OF \"Customer\"\n  LABEL \"Client\"\n\n\
                 ADD FIELD \"Rank\" OF \"Customer\" AS integer\n  FORMAT \"9\"\n  INITIAL 0\n\n";
    world.put("delta.df", delta.as_bytes());
    call(
        &client,
        Command::ImportDf {
            path: "delta.df".into(),
        },
    );
    let table = Command::Table {
        version: VersionRef::Draft,
        name: "Customer".into(),
    };
    let Reply::Table(table) = call(&client, table) else {
        panic!("a table")
    };
    assert!(table.fields.iter().any(|f| f.name == "Rank"));
    assert!(project(&client).table_count > 5);
    let compare = Command::Compare {
        from: VersionRef::Head,
        to: VersionRef::Head,
        renames: Vec::new(),
    };
    assert_eq!(call(&client, compare), Reply::Changes(Default::default()));
}
