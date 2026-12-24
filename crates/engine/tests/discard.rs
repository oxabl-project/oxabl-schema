//! Discarding the change of one object keeps every other change.

use oxabl_schema_api::{
    AttributeEdit, ChangeKind, Command, Edit, ObjectChange, ObjectKind, ObjectName, Reply,
    SchemaChanges, VersionRef,
};
use oxabl_schema_engine::synthetic::{MemoryWorld, Rng, memory_parts, schema_df};
use oxabl_schema_engine::{Client, MemoryShelf};

const TABLES: usize = 4;
const FIELDS: usize = 6;
const EDITS: u64 = 24;
const SEEDS: u64 = 24;

fn call(client: &Client, command: Command) -> Reply {
    match client.call(command.clone()) {
        Ok(reply) => reply,
        Err(failure) => panic!("{command:?} failed: {failure}"),
    }
}

fn table(n: u64) -> String {
    format!("tab{n:05}")
}

fn member(kind: ObjectKind, table: &str, name: &str) -> ObjectName {
    ObjectName {
        kind,
        table: Some(table.to_string()),
        name: name.to_string(),
    }
}

fn start(seed: u64) -> Client {
    let world = MemoryWorld::new();
    world.put("s.df", schema_df(TABLES, FIELDS, seed).as_bytes());
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    call(
        &client,
        Command::CreateProject {
            path: "s.oxs".into(),
            df: Some("s.df".into()),
        },
    );
    let mut edits = Vec::new();
    for t in 0..TABLES as u64 {
        let name = table(t);
        edits.push(Edit::Add {
            df: format!(
                "ADD INDEX \"ix1\" ON \"{name}\"\n  AREA \"Index\"\n  INDEX-FIELD \"fld001\" ASCENDING\n\nADD INDEX \"ix2\" ON \"{name}\"\n  AREA \"Index\"\n  INDEX-FIELD \"fld002\" DESCENDING\n"
            ),
        });
    }
    call(&client, Command::Edit { edits });
    call(
        &client,
        Command::Commit {
            message: "Indexes".into(),
            tag: None,
        },
    );
    client
}

/// One random edit. It may be refused, as a person's edit may be.
fn random_edit(rng: &mut Rng, n: u64) -> Edit {
    let t = table(rng.below(TABLES as u64));
    let field = format!("fld{:03}", 1 + rng.below(FIELDS as u64 - 1));
    let index = format!("ix{}", 1 + rng.below(2));
    match rng.below(9) {
        0 => Edit::Set {
            object: member(ObjectKind::Field, &t, &field),
            attribute: AttributeEdit {
                keyword: "LABEL".into(),
                value: Some(format!("Label {n}")),
            },
        },
        1 => Edit::Unset {
            object: member(ObjectKind::Field, &t, &field),
            keyword: "LABEL".into(),
        },
        2 => Edit::Remove {
            object: member(ObjectKind::Field, &t, &field),
        },
        3 => Edit::Add {
            df: format!(
                "ADD FIELD \"new{n}\" OF \"{t}\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  ORDER {}\n",
                1000 + n
            ),
        },
        4 => Edit::Rename {
            object: member(ObjectKind::Field, &t, &field),
            new_name: format!("ren{n}"),
        },
        5 => Edit::Remove {
            object: member(ObjectKind::Index, &t, &index),
        },
        6 => Edit::Add {
            df: format!(
                "ADD INDEX \"nix{n}\" ON \"{t}\"\n  AREA \"Index\"\n  INDEX-FIELD \"{field}\" ASCENDING\n"
            ),
        },
        7 => Edit::Rename {
            object: member(ObjectKind::Index, &t, &index),
            new_name: format!("rix{n}"),
        },
        _ => Edit::Set {
            object: member(ObjectKind::Field, &t, &field),
            attribute: AttributeEdit {
                keyword: "FORMAT".into(),
                value: Some(format!("x({})", 10 + n)),
            },
        },
    }
}

fn compare(client: &Client, renames: &[oxabl_schema_api::RenameHint]) -> SchemaChanges {
    let command = Command::Compare {
        from: VersionRef::Head,
        to: VersionRef::Draft,
        renames: renames.to_vec(),
    };
    match call(client, command) {
        Reply::Changes(changes) => changes,
        other => panic!("compare gave {other:?}"),
    }
}

/// The changes with one member taken out, as a discard of it should leave them.
fn without(changes: &SchemaChanges, top: usize, at: usize) -> Vec<(String, Vec<ObjectChange>)> {
    let mut out = Vec::new();
    for (i, object) in changes.objects.iter().enumerate() {
        let mut members = object.members.clone();
        if i == top {
            members.remove(at);
            let empty = members.is_empty() && object.attributes.is_empty() && object.kind.is_none();
            if empty {
                continue;
            }
        }
        out.push((object.object.name.clone(), members));
    }
    out
}

fn members(changes: &SchemaChanges) -> Vec<(String, Vec<ObjectChange>)> {
    (changes.objects.iter())
        .map(|o| (o.object.name.clone(), o.members.clone()))
        .collect()
}

/// Discards one member and checks that the rest stays. `false` when the
/// discard was refused.
fn discard_one(client: &Client, rng: &mut Rng, renames: &[oxabl_schema_api::RenameHint]) -> bool {
    let before = compare(client, renames);
    let places: Vec<(usize, usize)> = (before.objects.iter().enumerate())
        .flat_map(|(i, o)| (0..o.members.len()).map(move |m| (i, m)))
        .collect();
    if places.is_empty() {
        return false;
    }
    let pick = usize::try_from(rng.below(places.len() as u64)).unwrap_or(0);
    let (top, at) = places[pick];
    let object = before.objects[top].members[at].object.clone();
    let command = Command::DiscardChange {
        object: object.clone(),
        renames: renames.to_vec(),
    };
    if client.call(command).is_err() {
        return false;
    }
    let after = compare(client, renames);
    assert_eq!(
        members(&after),
        without(&before, top, at),
        "discard of {object:?}"
    );
    let attributes = |c: &SchemaChanges, name: &str| {
        (c.objects.iter())
            .find(|o| o.object.name == name)
            .map(|o| o.attributes.clone())
    };
    let name = &before.objects[top].object.name;
    if attributes(&after, name).is_some() {
        assert_eq!(attributes(&after, name), attributes(&before, name));
    }
    call(client, Command::Undo);
    assert_eq!(
        members(&compare(client, renames)),
        members(&before),
        "one undo step"
    );
    call(client, Command::Redo);
    true
}

#[test]
fn discard_of_one_member_keeps_every_other_change() {
    let mut discarded = 0;
    let mut renamed = 0;
    for seed in 0..SEEDS {
        let client = start(seed);
        let mut rng = Rng::new(seed);
        for n in 0..EDITS {
            let edit = random_edit(&mut rng, n);
            client.call(Command::Edit { edits: vec![edit] }).ok();
        }
        for _ in 0..4 {
            discarded += u32::from(discard_one(&client, &mut rng, &[]));
        }
        let hints = compare(&client, &[]).likely_renames;
        let renames: Vec<_> = hints
            .into_iter()
            .filter(|h| h.object.kind != ObjectKind::Table)
            .collect();
        if !renames.is_empty() {
            let with = compare(&client, &renames);
            let any = with
                .objects
                .iter()
                .flat_map(|o| &o.members)
                .any(|m| m.kind == Some(ChangeKind::Renamed));
            renamed += u32::from(any && discard_one(&client, &mut rng, &renames));
        }
    }
    assert!(
        discarded >= SEEDS as u32 * 2,
        "only {discarded} discards ran"
    );
    assert!(renamed > 0, "no discard ran with a rename");
}

#[test]
fn discard_of_a_table_or_a_renamed_field_gives_the_old_one_back() {
    let client = start(1);
    let t = table(0);
    let edits = vec![
        Edit::Rename {
            object: member(ObjectKind::Field, &t, "fld003"),
            new_name: "renamed".into(),
        },
        Edit::Set {
            object: member(ObjectKind::Field, &t, "fld004"),
            attribute: AttributeEdit {
                keyword: "LABEL".into(),
                value: Some("Kept".into()),
            },
        },
        Edit::Remove {
            object: ObjectName {
                kind: ObjectKind::Table,
                table: None,
                name: table(1),
            },
        },
    ];
    call(&client, Command::Edit { edits });
    let renames = vec![oxabl_schema_api::RenameHint {
        object: member(ObjectKind::Field, &t, "fld003"),
        new_name: "renamed".into(),
    }];
    call(
        &client,
        Command::DiscardChange {
            object: member(ObjectKind::Field, &t, "renamed"),
            renames: renames.clone(),
        },
    );
    call(
        &client,
        Command::DiscardChange {
            object: ObjectName {
                kind: ObjectKind::Table,
                table: None,
                name: table(1),
            },
            renames: Vec::new(),
        },
    );
    let left = compare(&client, &[]);
    let names: Vec<String> = (left.objects.iter())
        .flat_map(|o| o.members.iter().map(|m| m.object.name.clone()))
        .collect();
    assert_eq!(names, vec!["fld004".to_string()], "{left:?}");
    assert_eq!(left.objects.len(), 1);
}
