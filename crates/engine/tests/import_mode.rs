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

const ALPHA: &str = "ADD TABLE \"Alpha\"\n  AREA \"Data\"\n  DESCRIPTION \"Kept\"\n  TABLE-TRIGGER \"CREATE\" NO-OVERRIDE PROCEDURE \"keep.p\" CRC \"?\"\n\n\
    ADD FIELD \"Keep\" OF \"Alpha\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  LABEL \"Old\"\n  ORDER 10\n\n\
    ADD FIELD \"Other\" OF \"Alpha\" AS integer\n  FORMAT \">>9\"\n  INITIAL 0\n  ORDER 20\n\n\
    ADD INDEX \"Idx\" ON \"Alpha\"\n  AREA \"Data\"\n  PRIMARY\n  INDEX-FIELD \"Keep\" ASCENDING\n\n\
    ADD INDEX \"Side\" ON \"Alpha\"\n  AREA \"Data\"\n  INDEX-FIELD \"Other\" ASCENDING\n\n\
    ADD TABLE \"Beta\"\n  AREA \"Data\"\n\n";

const FEWER: &str = "ADD TABLE \"Alpha\"\n  AREA \"Data\"\n\n\
    ADD FIELD \"Keep\" OF \"Alpha\" AS character\n  FORMAT \"x(8)\"\n  INITIAL \"\"\n  LABEL \"New\"\n  ORDER 10\n\n\
    ADD FIELD \"Fresh\" OF \"Alpha\" AS integer\n  FORMAT \">>9\"\n  INITIAL 0\n  ORDER 30\n\n\
    ADD INDEX \"Own\" ON \"Alpha\"\n  AREA \"Data\"\n  PRIMARY\n  INDEX-FIELD \"Fresh\" ASCENDING\n\n";

fn start_with(base: &str, files: &[(&str, &str)]) -> (Client, MemoryWorld) {
    let world = MemoryWorld::new();
    world.put("base.df", format!("{base}{TRAILER}").as_bytes());
    for (name, text) in files {
        world.put(name, format!("{text}{TRAILER}").as_bytes());
    }
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let create = Command::CreateProject {
        path: "p.oxs".into(),
        df: Some("base.df".into()),
    };
    client.call(create).must();
    (client, world)
}

fn exported(client: &Client, world: &MemoryWorld, path: &str) -> String {
    let export = Command::ExportDf {
        version: VersionRef::Draft,
        path: path.into(),
    };
    client.call(export).must();
    String::from_utf8(world.get(path).must()).must()
}

fn lines_with<'t>(text: &'t str, word: &str) -> Vec<&'t str> {
    text.lines().filter(|line| line.contains(word)).collect()
}

#[test]
fn add_keeps_the_fields_and_indexes_that_the_file_does_not_name() {
    let (client, world) = start_with(ALPHA, &[("fewer.df", FEWER)]);
    import(&client, "fewer.df", ImportMode::Add).must();
    let text = exported(&client, &world, "out.df");
    for name in ["Keep", "Other", "Fresh"] {
        assert!(
            text.contains(&format!("ADD FIELD \"{name}\" OF \"Alpha\"")),
            "{text}"
        );
    }
    for name in ["Idx", "Side", "Own"] {
        assert!(
            text.contains(&format!("ADD INDEX \"{name}\" ON \"Alpha\"")),
            "{text}"
        );
    }
    assert!(text.contains("LABEL \"New\""), "{text}");
    assert!(!text.contains("LABEL \"Old\""), "{text}");
    assert!(text.contains("DESCRIPTION \"Kept\""), "{text}");
    assert!(text.contains("PROCEDURE \"keep.p\""), "{text}");
    assert_eq!(lines_with(&text, "  PRIMARY").len(), 1, "{text}");
    assert!(text.contains("ADD TABLE \"Beta\""), "{text}");
}

#[test]
fn what_add_made_exports_to_a_file_that_loads_to_the_same_image() {
    let (client, world) = start_with(ALPHA, &[("fewer.df", FEWER)]);
    import(&client, "fewer.df", ImportMode::Add).must();
    let first = exported(&client, &world, "first.df");
    world.put("again.df", first.as_bytes());
    let create = Command::CreateProject {
        path: "q.oxs".into(),
        df: Some("again.df".into()),
    };
    client.call(create).must();
    assert_eq!(exported(&client, &world, "second.df"), first);
}

#[test]
fn add_with_no_primary_index_in_the_file_keeps_the_primary_index() {
    let file = FEWER.replace("  PRIMARY\n", "");
    let (client, world) = start_with(ALPHA, &[("fewer.df", &file)]);
    import(&client, "fewer.df", ImportMode::Add).must();
    let text = exported(&client, &world, "out.df");
    let primary = text.find("  PRIMARY").must();
    let idx = text.find("ADD INDEX \"Idx\"").must();
    let next = text[idx..].find("\n\n").map_or(text.len(), |n| idx + n);
    assert!((idx..next).contains(&primary), "{text}");
    assert_eq!(lines_with(&text, "  PRIMARY").len(), 1, "{text}");
}

#[test]
fn ask_names_the_fields_and_indexes_that_the_file_would_remove() {
    let (client, _world) = start_with(ALPHA, &[("fewer.df", FEWER)]);
    let failure = import(&client, "fewer.df", ImportMode::Ask).expect_err("a refusal");
    assert_eq!(failure.kind, FailureKind::Removes);
    for name in [
        "1 table",
        "1 field",
        "2 indexes",
        "Beta",
        "Alpha.Other",
        "Alpha.Idx",
    ] {
        assert!(failure.message.contains(name), "{}", failure.message);
    }
    assert!(failure.message.contains("1 more"), "{}", failure.message);
    assert_eq!(tables(&client), ["Alpha", "Beta"]);
    assert_eq!(project(&client).changed_objects, 0);
}

#[test]
fn replace_makes_a_table_equal_to_the_file() {
    let (client, world) = start_with(ALPHA, &[("fewer.df", FEWER)]);
    import(&client, "fewer.df", ImportMode::Replace).must();
    let text = exported(&client, &world, "out.df");
    assert!(!text.contains("\"Other\""), "{text}");
    assert!(!text.contains("\"Idx\""), "{text}");
    assert!(!text.contains("\"Beta\""), "{text}");
}
