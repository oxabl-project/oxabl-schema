//! A load into a project says what the project does not keep of the text, and never refuses it.

use oxabl_schema_api::{
    AttributeEdit, Command, Edit, ObjectKind, ObjectName, Project, Reply, VersionRef,
};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

const SPORTS: &str = include_str!("../../image/tests/fixtures/sp2k.df");

const PLAIN: &str = "ADD TABLE \"Alpha\"\n  AREA \"Schema Area\"\n\n\
                     ADD FIELD \"Id\" OF \"Alpha\" AS integer\n  FORMAT \">>9\"\n  INITIAL \"0\"\n  \
                     POSITION 2\n  MAX-WIDTH 4\n  ORDER 10\n\n";

const GUARDED: &str = "ADD TABLE \"Beta\"\n  AREA \"Schema Area\"\n  CAN-WRITE \"admin\"\n\n\
                       ADD FIELD \"Id\" OF \"Beta\" AS integer\n  FORMAT \">>9\"\n  INITIAL \"0\"\n  \
                       POSITION 2\n  MAX-WIDTH 4\n  ORDER 10\n  VIEW-AS \"VIEW-AS FILL-IN\"\n\n";

const SPORTS_NOTE: &str = "Not kept: BUFFER-POOL on 1 index (Warehouse.warehousenum), 1 constraint (xxx). \
                           An export leaves them out.";
const BETA_NOTE: &str = "Not kept: CAN-WRITE on 1 table (Beta). An export leaves them out.";

const TRAILER: &str = ".\nPSC\ncpstream=UTF-8\n.\n0000000000\n";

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

/// A client with `files`, each as a whole file with a trailer.
fn start(files: &[(&str, &str)]) -> (MemoryWorld, MemoryShelf, Client) {
    let world = MemoryWorld::new();
    for (name, text) in files {
        let end = if text.contains("\nPSC\n") {
            ""
        } else {
            TRAILER
        };
        world.put(name, format!("{text}{end}").as_bytes());
    }
    let shelf = MemoryShelf::new();
    let client = Client::start(memory_parts(&world, &shelf));
    (world, shelf, client)
}

fn create(client: &Client, df: Option<&str>) -> Project {
    let command = Command::CreateProject {
        path: "p.oxs".into(),
        df: df.map(str::to_owned),
    };
    match call(client, command) {
        Reply::Project(Some(project)) => project,
        other => panic!("no project: {other:?}"),
    }
}

fn import(client: &Client, path: &str) -> Project {
    match call(
        client,
        Command::ImportDf {
            path: path.into(),
            mode: oxabl_schema_api::ImportMode::Replace,
        },
    ) {
        Reply::Project(Some(project)) => project,
        other => panic!("no project: {other:?}"),
    }
}

#[test]
fn a_file_that_opens_a_project_says_what_it_does_not_keep_until_the_project_closes() {
    let (_world, _shelf, client) = start(&[("sports.df", SPORTS)]);
    let created = create(&client, Some("sports.df"));
    assert_eq!(created.not_kept.as_deref(), Some(SPORTS_NOTE));
    assert_eq!(project(&client).not_kept.as_deref(), Some(SPORTS_NOTE));
    call(&client, Command::CloseProject);
    call(
        &client,
        Command::OpenProject {
            path: "p.oxs".into(),
        },
    );
    assert_eq!(project(&client).not_kept, None);
}

#[test]
fn a_whole_file_replaces_the_note_and_a_delta_that_keeps_all_leaves_it() {
    let label = "UPDATE FIELD \"Id\" OF \"Beta\"\n  LABEL \"Number\"\n\n";
    let guard = "UPDATE TABLE \"Alpha\"\n  CAN-READ \"admin\"\n\n";
    let (_world, _shelf, client) = start(&[
        ("plain.df", PLAIN),
        ("guarded.df", GUARDED),
        ("label.df", label),
        ("guard.df", guard),
    ]);
    assert_eq!(create(&client, None).not_kept, None);
    assert_eq!(
        import(&client, "guarded.df").not_kept.as_deref(),
        Some(BETA_NOTE)
    );
    assert_eq!(
        import(&client, "label.df").not_kept.as_deref(),
        Some(BETA_NOTE)
    );
    assert_eq!(import(&client, "plain.df").not_kept, None);
    assert_eq!(
        import(&client, "guard.df").not_kept.as_deref(),
        Some("Not kept: CAN-READ on 1 table (Alpha). An export leaves them out.")
    );
    assert_eq!(project(&client).table_count, 1);
}

#[test]
fn a_table_that_is_added_as_text_says_what_it_does_not_keep() {
    let (_world, _shelf, client) = start(&[("plain.df", PLAIN)]);
    create(&client, Some("plain.df"));
    assert_eq!(project(&client).not_kept, None);
    let add = Command::Edit {
        edits: vec![Edit::Add {
            df: GUARDED.to_owned(),
        }],
    };
    call(&client, add);
    assert_eq!(project(&client).not_kept.as_deref(), Some(BETA_NOTE));
}

#[test]
fn a_comparison_with_a_file_says_what_the_file_did_not_keep() {
    let (_world, _shelf, client) = start(&[("plain.df", PLAIN), ("guarded.df", GUARDED)]);
    create(&client, Some("plain.df"));
    let compare = |to: VersionRef| {
        let command = Command::Compare {
            from: VersionRef::Head,
            to,
            renames: Vec::new(),
        };
        match call(&client, command) {
            Reply::Changes(changes) => changes,
            other => panic!("changes: {other:?}"),
        }
    };
    let against_file = compare(VersionRef::File("guarded.df".into()));
    assert_eq!(against_file.not_kept.as_deref(), Some(BETA_NOTE));
    assert_eq!(against_file.objects.len(), 2);
    assert_eq!(compare(VersionRef::File("plain.df".into())).not_kept, None);
    assert_eq!(compare(VersionRef::Draft).not_kept, None);
    assert_eq!(project(&client).not_kept, None);
}

#[test]
fn a_change_that_the_database_does_not_store_is_named_in_the_comparison() {
    let (_world, _shelf, client) = start(&[("plain.df", PLAIN)]);
    create(&client, Some("plain.df"));
    let set = |keyword: &str, value: &str| Command::Edit {
        edits: vec![Edit::Set {
            object: ObjectName {
                kind: ObjectKind::Table,
                table: None,
                name: "Alpha".into(),
            },
            attribute: AttributeEdit {
                keyword: keyword.into(),
                value: Some(value.into()),
            },
        }],
    };
    call(&client, set("CATEGORY", "Sales"));
    let compare = Command::Compare {
        from: VersionRef::Head,
        to: VersionRef::Draft,
        renames: Vec::new(),
    };
    let Reply::Changes(changes) = call(&client, compare) else {
        panic!("changes");
    };
    assert!(changes.objects.is_empty());
    assert_eq!(
        changes.not_stored.as_deref(),
        Some("A database does not store: CATEGORY of Alpha.")
    );
}
