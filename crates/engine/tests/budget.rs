//! An edit costs work in proportion to what it changes: the engine parses the
//! one table that changed and reads the whole image once for its findings.

mod common;

use common::Must;
use oxabl_schema_api::{AttributeEdit, Command, Edit, ObjectKind, ObjectName, VersionRef};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts, schema_df};
use oxabl_schema_engine::{Engine, MemoryShelf, WorkDone};
use oxabl_schema_link::Cancel;

const TABLES: usize = 300;

fn run(engine: &mut Engine, command: Command) {
    engine
        .run(command, &Cancel::default(), &mut Vec::new())
        .must();
}

/// What the window asks after a change.
fn refresh(engine: &mut Engine) {
    run(engine, Command::Project);
    run(
        engine,
        Command::Summary {
            version: VersionRef::Draft,
        },
    );
    run(
        engine,
        Command::Find {
            text: "fld".into(),
            limit: 50,
        },
    );
    run(engine, Command::Findings);
}

fn spent(before: WorkDone, after: WorkDone) -> (u64, u64) {
    (
        after.objects_parsed - before.objects_parsed,
        after.readings - before.readings,
    )
}

#[test]
fn an_edit_parses_one_table_and_reads_the_image_once() {
    let world = MemoryWorld::new();
    world.put("big.df", schema_df(TABLES, 10, 3).as_bytes());
    let mut engine = Engine::new(memory_parts(&world, &MemoryShelf::new()));
    let create = Command::CreateProject {
        path: "big.oxs".into(),
        df: Some("big.df".into()),
    };
    run(&mut engine, create);
    refresh(&mut engine);
    let warm = engine.work_done();
    refresh(&mut engine);
    assert_eq!(
        spent(warm, engine.work_done()),
        (0, 0),
        "a second look costs nothing"
    );
    let edit = Command::Edit {
        edits: vec![Edit::Set {
            object: ObjectName {
                kind: ObjectKind::Field,
                table: Some("tab00007".into()),
                name: "fld001".into(),
            },
            attribute: AttributeEdit {
                keyword: "LABEL".into(),
                value: Some("Changed".into()),
            },
        }],
    };
    run(&mut engine, edit);
    refresh(&mut engine);
    run(&mut engine, Command::Undo);
    refresh(&mut engine);
    run(&mut engine, Command::Redo);
    refresh(&mut engine);
    assert_eq!(
        spent(warm, engine.work_done()),
        (1, 1),
        "the edit did more work than it changed"
    );
}
