//! Times the engine on a synthetic schema of 2,000 tables of 40 fields.
//!
//! `cargo run --release -p oxabl_schema_engine --features test-support --example timing`

use std::process::ExitCode;
use std::time::{Duration, Instant};

use oxabl_schema_api::{AttributeEdit, Command, Edit, ObjectKind, ObjectName, Reply, VersionRef};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts, schema_df};
use oxabl_schema_engine::{Engine, MemoryShelf};
use oxabl_schema_link::Cancel;

const TABLES: usize = 2_000;
const FIELDS: usize = 40;
const ROUNDS: u32 = 20;

fn run(engine: &mut Engine, command: Command) -> (Reply, Duration) {
    let started = Instant::now();
    let reply = engine.run(command, &Cancel::default(), &mut Vec::new());
    let elapsed = started.elapsed();
    match reply {
        Ok(reply) => (reply, elapsed),
        Err(failure) => panic!("the command failed: {failure}"),
    }
}

fn edit(round: u32) -> Command {
    Command::Edit {
        edits: vec![Edit::Set {
            object: ObjectName {
                kind: ObjectKind::Field,
                table: Some(format!("tab{:05}", round * 7)),
                name: "fld001".into(),
            },
            attribute: AttributeEdit {
                keyword: "LABEL".into(),
                value: Some(format!("\"Label {round}\"")),
            },
        }],
    }
}

fn slowest(engine: &mut Engine, command: impl Fn(u32) -> Command) -> Duration {
    (0..ROUNDS)
        .map(|round| run(engine, command(round)).1)
        .max()
        .unwrap_or_default()
}

fn main() -> ExitCode {
    let world = MemoryWorld::new();
    world.put("big.df", schema_df(TABLES, FIELDS, 7).as_bytes());
    let shelf = MemoryShelf::new();
    let mut engine = Engine::new(memory_parts(&world, &shelf));
    let create = Command::CreateProject {
        path: "big.oxs".into(),
        df: Some("big.df".into()),
    };
    let (_, created) = run(&mut engine, create);
    run(&mut engine, Command::CloseProject);

    let started = Instant::now();
    run(
        &mut engine,
        Command::OpenProject {
            path: "big.oxs".into(),
        },
    );
    let opened = started.elapsed();
    let (_, summary) = run(
        &mut engine,
        Command::Summary {
            version: VersionRef::Draft,
        },
    );
    run(
        &mut engine,
        Command::Find {
            text: "warm".into(),
            limit: 50,
        },
    );

    let edited = slowest(&mut engine, edit);
    let words = ["fld", "tab01", "part 9", "f39", "label 3"];
    let found = slowest(&mut engine, |round| Command::Find {
        text: words[round as usize % words.len()].into(),
        limit: 50,
    });
    let summarized = slowest(&mut engine, |_| Command::Summary {
        version: VersionRef::Draft,
    });

    println!("create {created:?}, open {opened:?}, first summary {summary:?}");
    println!("slowest of {ROUNDS}: edit {edited:?}, find {found:?}, summary {summarized:?}");
    let fine = opened < Duration::from_millis(100)
        && edited < Duration::from_millis(5)
        && found < Duration::from_millis(10);
    if fine {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
