//! Times the engine on a synthetic schema of 2,000 tables of 40 fields in a
//! project file.
//!
//! `cargo run --release -p oxabl_schema_engine --features test-support --example timing`

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use oxabl_schema_api::{AttributeEdit, Command, Edit, ObjectKind, ObjectName, Reply, VersionRef};
use oxabl_schema_engine::synthetic::{MemoryWorld, NoDatabase, schema_df};
use oxabl_schema_engine::{Engine, Parts};
use oxabl_schema_link::Cancel;
use oxabl_schema_store::FileShelf;

const TABLES: usize = 2_000;
/// 80,000 fields in all.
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
                table: Some(format!("tab{:05}", (round as usize * 7) % TABLES)),
                name: "fld001".into(),
            },
            attribute: AttributeEdit {
                keyword: "LABEL".into(),
                value: Some(format!("Label {round}")),
            },
        }],
    }
}

/// The median and the slowest time of `ROUNDS` runs of the commands of one step.
fn slowest(engine: &mut Engine, commands: impl Fn(u32) -> Vec<Command>) -> (Duration, Duration) {
    let mut times: Vec<Duration> = (0..ROUNDS)
        .map(|round| {
            commands(round)
                .into_iter()
                .map(|command| run(engine, command).1)
                .sum::<Duration>()
        })
        .collect();
    times.sort();
    let median = times.get(times.len() / 2).copied().unwrap_or_default();
    (median, times.last().copied().unwrap_or_default())
}

/// What the window asks after a change: the project and the summary.
fn refresh() -> [Command; 2] {
    [
        Command::Project,
        Command::Summary {
            version: VersionRef::Draft,
        },
    ]
}

/// Times each interactive step and says whether it is in its budget.
fn steps(engine: &mut Engine) -> bool {
    let words = ["fld", "tab01", "part 9", "f39", "label 3"];
    let budgets = [50, 50, 50, 50, 50, 10];
    let times = [
        slowest(engine, |round| {
            let mut list = vec![edit(round)];
            list.extend(refresh());
            list
        }),
        slowest(engine, |_| {
            let mut list = vec![Command::Undo];
            list.extend(refresh());
            list
        }),
        slowest(engine, |round| {
            vec![
                edit(round + 100),
                Command::Compare {
                    from: VersionRef::Head,
                    to: VersionRef::Draft,
                    renames: Vec::new(),
                },
            ]
        }),
        slowest(engine, |round| {
            vec![
                edit(round + 200),
                Command::Commit {
                    message: format!("Step {round}"),
                    tag: None,
                },
            ]
        }),
        slowest(engine, |round| vec![edit(round + 300), Command::Findings]),
        slowest(engine, |round| {
            vec![Command::Find {
                text: words[round as usize % words.len()].into(),
                limit: 50,
            }]
        }),
    ];
    let names = [
        "edit and refresh",
        "undo and refresh",
        "edit and compare",
        "edit and commit",
        "edit and findings",
        "find",
    ];
    let mut fine = true;
    for ((name, (median, slowest)), budget) in names.iter().zip(times).zip(budgets) {
        let within = median < Duration::from_millis(budget);
        fine &= within;
        let mark = if within { "" } else { "  over" };
        println!("{name:>18}: median {median:?}, slowest {slowest:?} (budget {budget} ms){mark}");
    }
    fine
}

/// A directory for the project file, below the build output.
fn scratch() -> PathBuf {
    let target =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from);
    let directory = target.join("timing");
    if let Err(error) = std::fs::create_dir_all(&directory) {
        panic!("{}: {error}", directory.display());
    }
    directory
}

/// Times the steps that read `.df` text. The text of `world` is `big.df`.
fn texts(engine: &mut Engine) {
    let add = |round: u32, fields: u32| Command::Edit {
        edits: (0..fields)
            .map(|field| Edit::Add {
                df: format!(
                    "ADD FIELD \"new{round}-{field}\" OF \"tab00007\" AS character\n  ORDER {}\n",
                    9000 + round * 100 + field
                ),
            })
            .collect(),
    };
    let table = |round: u32| Command::Edit {
        edits: vec![Edit::Add {
            df: format!("ADD TABLE \"fresh{round}\"\n"),
        }],
    };
    let import = Command::ImportDf {
        path: "big.df".into(),
        mode: oxabl_schema_api::ImportMode::Ask,
    };
    for (name, (median, slowest)) in [
        ("add a field", slowest(engine, |round| vec![add(round, 1)])),
        (
            "add 20 fields",
            slowest(engine, |round| vec![add(round + 50, 20)]),
        ),
        ("add a table", slowest(engine, |round| vec![table(round)])),
        ("import", slowest(engine, |_| vec![import.clone()])),
    ] {
        println!("{name:>18}: median {median:?}, slowest {slowest:?}");
    }
}

fn main() -> ExitCode {
    let world = MemoryWorld::new();
    world.put("big.df", schema_df(TABLES, FIELDS, 7).as_bytes());
    let project = scratch().join(format!("big-{}.oxs", std::process::id()));
    let path = project.to_string_lossy().into_owned();
    let parts = |world: &MemoryWorld| Parts {
        world: Box::new(world.clone()),
        shelf: Box::new(FileShelf::default()),
        dialer: Box::new(NoDatabase),
    };
    let mut engine = Engine::new(parts(&world));
    let create = Command::CreateProject {
        path: path.clone(),
        df: Some("big.df".into()),
    };
    let (_, created) = run(&mut engine, create);
    drop(engine);

    let mut engine = Engine::new(parts(&world));
    let started = Instant::now();
    run(&mut engine, Command::OpenProject { path: path.clone() });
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

    println!("create {created:?}, open {opened:?}, first summary {summary:?}");
    println!("{ROUNDS} runs of each step:");
    let fine = steps(&mut engine) && opened < Duration::from_millis(100);
    texts(&mut engine);
    drop(engine);
    if let Err(error) = std::fs::remove_file(&project) {
        println!("{}: {error}", project.display());
    }
    if fine {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
