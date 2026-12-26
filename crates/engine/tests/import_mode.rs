//! A `.df` file that has only `ADD` never removes an object that the person or the assistant did
//! not choose to remove.

mod common;

use common::Must;
use oxabl_schema_api::{
    ChangeKind, Command, Failure, FailureKind, ImportMode, Project, Reply, SchemaSummary,
    VersionRef,
};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

const SCHEMA: &str = "ADD SEQUENCE \"Ids\"\n  INITIAL 1\n  INCREMENT 1\n\n\
    ADD TABLE \"Alpha\"\n  AREA \"Data\"\n\n\
    ADD TABLE \"Beta\"\n  AREA \"Data\"\n\n\
    ADD TABLE \"Gamma\"\n  AREA \"Data\"\n\n";

const NEW_TABLE: &str = "ADD TABLE \"Delta\"\n  AREA \"Data\"\n\n\
    ADD FIELD \"Id\" OF \"Delta\" AS integer\n  FORMAT \">>9\"\n  INITIAL 0\n\n";

const NEW_SEQUENCE: &str = "ADD SEQUENCE \"Orders\"\n  INITIAL 1\n  INCREMENT 1\n\n";

const TRAILER: &str = ".\nPSC\ncpstream=UTF-8\n.\n0000000000\n";

fn start() -> Client {
    let world = MemoryWorld::new();
    for (name, text) in [
        ("base.df", SCHEMA),
        ("table.df", NEW_TABLE),
        ("sequence.df", NEW_SEQUENCE),
    ] {
        world.put(name, format!("{text}{TRAILER}").as_bytes());
    }
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let create = Command::CreateProject {
        path: "p.oxs".into(),
        df: Some("base.df".into()),
    };
    client.call(create).must();
    client
}

fn import(client: &Client, path: &str, mode: ImportMode) -> Result<Reply, Failure> {
    client.call(Command::ImportDf {
        path: path.into(),
        mode,
    })
}

fn summary(client: &Client) -> SchemaSummary {
    let Ok(Reply::Summary(summary)) = client.call(Command::Summary {
        version: VersionRef::Draft,
    }) else {
        panic!("a summary");
    };
    summary
}

/// The names of the tables that the working copy has, not those that it dropped.
fn tables(client: &Client) -> Vec<String> {
    let mut names: Vec<String> = (summary(client).tables.into_iter())
        .filter(|table| table.changed != Some(ChangeKind::Removed))
        .map(|table| table.name)
        .collect();
    names.sort();
    names
}

fn sequences(client: &Client) -> usize {
    (summary(client).sequences.iter())
        .filter(|sequence| sequence.changed != Some(ChangeKind::Removed))
        .count()
}

fn project(client: &Client) -> Project {
    match client.call(Command::Project) {
        Ok(Reply::Project(Some(project))) => project,
        other => panic!("no project: {other:?}"),
    }
}

#[test]
fn a_file_with_only_add_asks_before_it_removes_a_table() {
    let client = start();
    let failure = import(&client, "table.df", ImportMode::Ask).expect_err("a refusal");
    assert_eq!(failure.kind, FailureKind::Removes);
    for name in ["Alpha", "Beta", "Gamma", "3 tables", "1 sequence"] {
        assert!(failure.message.contains(name), "{}", failure.message);
    }
    assert_eq!(tables(&client), ["Alpha", "Beta", "Gamma"]);
    assert_eq!(project(&client).changed_objects, 0);
}

#[test]
fn a_file_with_only_a_sequence_asks_before_it_removes_the_tables() {
    let client = start();
    let failure = import(&client, "sequence.df", ImportMode::Ask).expect_err("a refusal");
    assert_eq!(failure.kind, FailureKind::Removes);
    assert_eq!(tables(&client), ["Alpha", "Beta", "Gamma"]);
}

#[test]
fn add_keeps_what_the_working_copy_has() {
    let client = start();
    import(&client, "table.df", ImportMode::Add).must();
    assert_eq!(tables(&client), ["Alpha", "Beta", "Delta", "Gamma"]);
    import(&client, "sequence.df", ImportMode::Add).must();
    assert_eq!(tables(&client), ["Alpha", "Beta", "Delta", "Gamma"]);
    assert_eq!(sequences(&client), 2);
}

#[test]
fn replace_makes_the_working_copy_equal_to_the_file() {
    let client = start();
    import(&client, "table.df", ImportMode::Replace).must();
    assert_eq!(tables(&client), ["Delta"]);
    assert_eq!(sequences(&client), 0);
    client.call(Command::Undo).must();
    assert_eq!(tables(&client), ["Alpha", "Beta", "Gamma"]);
}

#[test]
fn a_whole_file_that_removes_nothing_needs_no_answer() {
    let client = start();
    import(&client, "base.df", ImportMode::Ask).must();
    assert_eq!(tables(&client), ["Alpha", "Beta", "Gamma"]);
}

#[test]
fn add_of_the_same_schema_changes_nothing() {
    let client = start();
    import(&client, "base.df", ImportMode::Add).must();
    assert_eq!(tables(&client), ["Alpha", "Beta", "Gamma"]);
    assert_eq!(project(&client).changed_objects, 0);
}
