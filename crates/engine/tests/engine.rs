//! A project goes through its life by commands to a client.

use oxabl_schema_api::{
    AttributeEdit, ChangeKind, Command, Connection, ConnectionState, Edit, Event, FailureKind,
    ObjectKind, ObjectName, Origin, Project, Reply, VersionId, VersionRef,
};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf, Parts, World};
use oxabl_schema_link::{Cancel, Dialer, Link, LinkError};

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
                value: Some(label.to_owned()),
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
            mode: oxabl_schema_api::ImportMode::Ask,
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

/// Waits for a cancel, or panics for the connection named `panic`.
struct StuckDialer;

impl Dialer for StuckDialer {
    fn dial(&self, connection: &Connection, cancel: &Cancel) -> Result<Box<dyn Link>, LinkError> {
        assert!(connection.name != "panic", "the dialer broke");
        for _ in 0..10_000 {
            if cancel.is_cancelled() {
                return Err(LinkError::Cancelled);
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Err(LinkError::Start("No cancel came.".into()))
    }

    fn dial_scratch(&self, c: &Connection, cancel: &Cancel) -> Result<Box<dyn Link>, LinkError> {
        self.dial(c, cancel)
    }
}

#[test]
fn a_stuck_database_holds_no_schema_command_and_a_panic_is_a_failure() {
    let world = MemoryWorld::new();
    let connection = |name: &str| Connection {
        name: name.into(),
        command: vec!["run".into()],
        ..Connection::default()
    };
    world
        .save_connections(&[connection("stuck"), connection("panic")])
        .unwrap();
    let parts = Parts {
        world: Box::new(world.clone()),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(StuckDialer),
    };
    let client = Client::start(parts);
    let events = client.events();
    let connect = || Command::Connect {
        name: "stuck".into(),
    };
    let mut pending = client.send(connect());
    let heard = events.recv_timeout(std::time::Duration::from_secs(5));
    assert_eq!(heard, Ok(Event::ConnectionChanged));
    let connecting = ConnectionState::Connecting {
        name: "stuck".into(),
    };
    assert_eq!(
        call(&client, Command::ConnectionState),
        Reply::ConnectionState(connecting)
    );
    assert_eq!(call(&client, Command::Project), Reply::Project(None));
    assert!(pending.try_take().is_none());
    pending.cancel();
    assert_eq!(pending.wait().unwrap_err().kind, FailureKind::Cancelled);
    let pending = client.send(connect());
    for _ in 0..10 {
        let heard = events.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(heard, Ok(Event::ConnectionChanged));
        let state = call(&client, Command::ConnectionState);
        if matches!(
            state,
            Reply::ConnectionState(ConnectionState::Connecting { .. })
        ) {
            break;
        }
    }
    call(&client, Command::Disconnect);
    assert_eq!(pending.wait().unwrap_err().kind, FailureKind::Cancelled);
    assert_eq!(
        call(&client, Command::ConnectionState),
        Reply::ConnectionState(ConnectionState::Disconnected)
    );
    let broken = client
        .call(Command::Connect {
            name: "panic".into(),
        })
        .unwrap_err();
    assert!(broken.message.contains("went wrong"), "{broken}");
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    client.send_with(Command::ConnectionState, move |answer| {
        sender.send(answer).unwrap();
    });
    assert!(matches!(
        receiver.recv().unwrap(),
        Ok(Reply::ConnectionState(_))
    ));
}

#[test]
fn saved_connections_are_private() {
    let directory = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("connections");
    let file = directory.join(format!("{}.json", std::process::id()));
    let world = oxabl_schema_engine::RealWorld {
        connections_file: Some(file.clone()),
    };
    let parts = Parts {
        world: Box::new(world.clone()),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(StuckDialer),
    };
    let client = Client::start(parts);
    let connection = Connection {
        name: "dev".into(),
        command: vec!["_progres".into(), "-p".into(), "{program}".into()],
        ..Connection::default()
    };
    call(
        &client,
        Command::SaveConnection {
            connection: connection.clone(),
        },
    );
    assert_eq!(
        call(&client, Command::Connections),
        Reply::Connections(vec![connection])
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    call(&client, Command::RemoveConnection { name: "dev".into() });
    assert_eq!(world.connections().unwrap(), Vec::new());
    std::fs::remove_file(&file).unwrap();
}

#[test]
fn an_open_that_fails_keeps_the_project_and_its_undo_steps() {
    let (world, _shelf, client) = start();
    call(&client, set_label("Buyer"));
    let before = project(&client);
    let failing = [
        Command::OpenProject {
            path: "missing.oxs".into(),
        },
        Command::CreateProject {
            path: "sports.oxs".into(),
            df: None,
        },
    ];
    for command in failing {
        assert!(client.call(command.clone()).is_err(), "{command:?}");
        assert_eq!(project(&client), before, "{command:?}");
    }
    call(
        &client,
        Command::OpenProject {
            path: "sports.oxs".into(),
        },
    );
    assert!(project(&client).can_undo, "the file is open already");
    call(&client, Command::Undo);
    assert_eq!(project(&client).changed_objects, 0);
    drop(world);
}

#[test]
fn an_undone_import_does_not_name_its_file_in_the_next_version() {
    let (world, _shelf, client) = start();
    world.put("other.df", b"ADD TABLE \"Other\"\n  AREA \"Data\"\n\n");
    call(&client, set_label("Buyer"));
    call(
        &client,
        Command::ImportDf {
            path: "other.df".into(),
            mode: oxabl_schema_api::ImportMode::Replace,
        },
    );
    call(&client, Command::Undo);
    let commit = |message: &str| Command::Commit {
        message: message.into(),
        tag: None,
    };
    call(&client, commit("A label"));
    call(&client, Command::Undo);
    call(&client, Command::Redo);
    call(
        &client,
        Command::ImportDf {
            path: "other.df".into(),
            mode: oxabl_schema_api::ImportMode::Replace,
        },
    );
    call(&client, Command::Undo);
    call(&client, Command::Redo);
    call(&client, commit("The import"));
    let Reply::Versions(versions) = call(&client, Command::Versions) else {
        panic!("the versions")
    };
    let origins: Vec<&Origin> = versions
        .iter()
        .skip(1)
        .map(|version| &version.origin)
        .collect();
    assert_eq!(origins, [&Origin::Edit, &Origin::File("other.df".into())]);
}
