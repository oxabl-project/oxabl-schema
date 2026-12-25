//! A search over the sports schema, against `tests/golden/find.txt`, which a person read.
//! `OXS_BLESS=1` writes it again after a change that is meant.

use std::fmt::Write as _;
use std::path::PathBuf;

use oxabl_schema_api::{AttributeEdit, Command, Edit, ObjectKind, ObjectName, Reply, SearchMatch};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts, schema_df};
use oxabl_schema_engine::{Client, FIND_LIMIT_MAX, MemoryShelf};

macro_rules! put {
    ($out:expr, $($arg:tt)*) => {
        assert!(writeln!($out, $($arg)*).is_ok(), "text goes to memory")
    };
}

const SPORTS: &str = include_str!("../../image/tests/fixtures/sp2k.df");

const QUERIES: [(&str, u32); 19] = [
    ("customer", 12),
    ("cust", 12),
    ("BENEFITS", 6),
    ("custnum", 8),
    ("cn", 10),
    ("emp no", 8),
    ("name", 15),
    ("ord", 15),
    ("bill to address", 6),
    ("zip", 6),
    ("a", 5),
    ("nvl", 8),
    ("postal", 5),
    ("cstm", 8),
    ("ordln", 8),
    ("sp", 8),
    ("x", 4),
    ("cc", 6),
    ("xyzzy", 5),
];

fn start() -> Client {
    start_with(SPORTS)
}

fn start_with(df: &str) -> Client {
    let world = MemoryWorld::new();
    world.put("sports.df", df.as_bytes());
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let create = Command::CreateProject {
        path: "sports.oxs".into(),
        df: Some("sports.df".into()),
    };
    assert!(client.call(create).is_ok(), "the project is made");
    client
}

fn find(client: &Client, text: &str, limit: u32) -> Vec<SearchMatch> {
    let command = Command::Find {
        text: text.into(),
        limit,
    };
    match client.call(command) {
        Ok(Reply::Matches(found)) => found,
        other => panic!("no matches: {other:?}"),
    }
}

fn line(found: &SearchMatch) -> String {
    let object = &found.object;
    let table = object
        .table
        .as_deref()
        .map_or(String::new(), |t| format!("{t}."));
    format!(
        "{:?} {table}{} | {} | {:?}\n",
        object.kind, object.name, found.text, found.ranges
    )
}

#[test]
fn a_search_is_what_a_person_read() {
    let client = start();
    let mut text = String::new();
    for (query, limit) in QUERIES {
        let found = find(&client, query, limit);
        put!(text, "=== {query:?} limit {limit}: {} ===", found.len());
        for one in &found {
            text.push_str(&line(one));
        }
    }
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/find.txt");
    if std::env::var_os("OXS_BLESS").is_some() {
        std::fs::write(&path, &text).expect("a golden file");
    }
    let golden = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(text, golden, "read the change, then OXS_BLESS=1");
}

#[test]
fn the_limit_holds_and_an_empty_search_finds_nothing() {
    let client = start();
    assert!(find(&client, "a", 0).is_empty());
    assert!(find(&client, "   ", 10).is_empty());
    assert_eq!(find(&client, "a", 1).len(), 1);
    assert_eq!(find(&client, "a", 3).len(), 3);
    let large = start_with(&schema_df(60, 20, 7));
    let many = find(&large, "f", FIND_LIMIT_MAX + 500);
    assert_eq!(many.len(), usize::try_from(FIND_LIMIT_MAX).unwrap_or(0));
    let few = find(&large, "f", 7);
    assert_eq!(few.len(), 7);
    assert!(few.iter().all(|one| many.contains(one)));
}

#[test]
fn an_edit_shows_in_the_next_search() {
    let client = start();
    assert!(find(&client, "zebra", 5).is_empty());
    let object = ObjectName {
        kind: ObjectKind::Field,
        table: Some("Customer".into()),
        name: "Name".into(),
    };
    let edit = Command::Edit {
        edits: vec![Edit::Set {
            object: object.clone(),
            attribute: AttributeEdit {
                keyword: "LABEL".into(),
                value: Some("Zebra Name".into()),
            },
        }],
    };
    assert!(client.call(edit).is_ok());
    let found = find(&client, "zebra", 5);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].object, object);
    assert_eq!(found[0].text, "Zebra Name");
    assert_eq!(found[0].ranges, vec![(0, 5)]);
    assert!(client.call(Command::Undo).is_ok());
    assert!(find(&client, "zebra", 5).is_empty());
}

fn field_df(table: &str, field: &str) -> String {
    format!(
        "ADD TABLE \"{table}\"\n  AREA \"Data\"\n\nADD FIELD \"{field}\" OF \"{table}\" AS integer\n  FORMAT \"->9\"\n  INITIAL \"0\"\n  POSITION 2\n  ORDER 10\n\n"
    )
}

#[test]
fn a_better_match_that_comes_late_still_wins() {
    let mut df = String::new();
    for table in ["aa", "ab", "ac", "x"] {
        df.push_str(&field_df(table, "x"));
    }
    df.push_str(".\nPSC\ncpstream=UTF-8\n.\n0000000000\n");
    let client = start_with(&df);
    let found = find(&client, "x", 2);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].object.kind, ObjectKind::Table);
    assert_eq!(found[0].object.name, "x");
}
