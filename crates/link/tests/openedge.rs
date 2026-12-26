//! The link against a real OpenEdge runtime. It runs only when asked, with
//! `cargo test -p oxabl_schema_link --test openedge -- --ignored`, and needs:
//!
//! - `OXS_OPENEDGE_EXEC`: a JSON array of words that run a command where
//!   OpenEdge is, with `DLC` set, such as a `docker exec -i` of a container;
//! - `OXS_OPENEDGE_SCRATCH`: a folder there that the test may fill and empty;
//! - `OXS_OPENEDGE_DLC`: the OpenEdge install there.

mod common;

use std::process::Command;

use common::Must;
use oxabl_schema_api::{
    Access, Connection, FilterOp, PageDirection, RowFilter, RowQuery, SearchQuery,
};
use oxabl_schema_link::{AblDialer, Cancel, Dialer, Link, LinkError, Storage};

struct Place {
    exec: Vec<String>,
    scratch: String,
    dlc: String,
}

fn place() -> Place {
    let read = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let exec: Vec<String> = serde_json::from_str(&read("OXS_OPENEDGE_EXEC"))
        .must("OXS_OPENEDGE_EXEC is a JSON array of words");
    assert!(!exec.is_empty());
    Place {
        exec,
        scratch: read("OXS_OPENEDGE_SCRATCH"),
        dlc: read("OXS_OPENEDGE_DLC"),
    }
}

impl Place {
    fn shell(&self, script: &str) -> String {
        let mut words = self.exec.clone();
        words.extend(["sh".into(), "-c".into(), script.into()]);
        let output = Command::new(&words[0])
            .args(&words[1..])
            .output()
            .must("the command starts");
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "{script}: {text}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        text
    }

    fn runtime(&self, database: &str) -> Vec<String> {
        let mut words = self.exec.clone();
        let script = format!(
            "cd {dir} && F={{program}}; head -c {{program_bytes}} > \"$F\" && {dlc}/bin/_progres -b {database} -p \"$F\"; rm -f \"$F\"",
            dir = self.scratch,
            dlc = self.dlc,
        );
        words.extend(["sh".into(), "-c".into(), script]);
        words
    }

    fn connection(&self, database: &str, access: Access) -> Connection {
        Connection {
            name: "openedge".into(),
            command: self.runtime(database),
            directory: None,
            runtime_directory: Some(self.scratch.clone()),
            access,
            scratch_command: self.runtime(""),
        }
    }
}

const SCHEMA: &str = include_str!("fixtures/shop.df");

/// A table in areas that a new scratch database lacks.
const AREAS: &str = "ADD TABLE \"Stock\"\n  AREA \"Data\"\n\nADD FIELD \"Qty\" OF \"Stock\" AS integer\n  FORMAT \">>9\"\n  INITIAL \"0\"\n  ORDER 10\n\nADD INDEX \"Qty\" ON \"Stock\"\n  AREA \"Index\"\n  PRIMARY\n  INDEX-FIELD \"Qty\" ASCENDING\n";

const DATA: &str = r#"
DEFINE VARIABLE i AS INTEGER NO-UNDO.
DO i = 1 TO 120 TRANSACTION:
    CREATE Item.
    ASSIGN Item.ItemNum = i
           Item.Name = "Item " + STRING(i, "999")
           Item.Note = (IF i MODULO 10 = 0 THEN "red paint" ELSE "plain")
           Item.Price = i / 4.
END.
DO i = 1 TO 30 TRANSACTION:
    CREATE Visit.
    ASSIGN Visit.Day = (IF i = 30 THEN ? ELSE DATE(1, 1, 2024) + i)
           Visit.Who = (IF i = 7 THEN "red Dee" ELSE "visitor " + STRING(i))
           Visit.Score[2] = i.
END.
"#;

fn rows(
    link: &mut dyn Link,
    cursor: Option<String>,
    back: bool,
) -> (Vec<String>, Option<String>, Option<String>) {
    let query = RowQuery {
        table: "Item".into(),
        fields: vec!["Name".into(), "Price".into()],
        index: Some("Name".into()),
        cursor,
        direction: if back {
            PageDirection::Previous
        } else {
            PageDirection::Next
        },
        limit: 50,
        ..RowQuery::default()
    };
    let page = link.rows(&query, &Cancel::default()).must("a page");
    assert_eq!(page.fields, ["Name", "Price"]);
    let names = page
        .rows
        .iter()
        .map(|row| row.values[0].clone().must("the step works"))
        .collect();
    (names, page.next, page.previous)
}

fn pages_and_search(link: &mut dyn Link) {
    let first = rows(link, None, false);
    assert_eq!(first.0.first().map(String::as_str), Some("Item 001"));
    let second = rows(link, first.1.clone(), false);
    assert_eq!(second.0.first().map(String::as_str), Some("Item 051"));
    let third = rows(link, second.1.clone(), false);
    assert_eq!(third.0.len(), 20);
    assert!(third.1.is_none());
    let back = rows(link, third.2.clone(), true);
    assert_eq!(back.0, second.0);
    let search = SearchQuery {
        text: "red".into(),
        tables: vec!["Item".into(), "Visit".into()],
        limit: 100,
    };
    let found = link
        .search(&search, &Cancel::default())
        .must("the step works");
    assert_eq!(found.indexed, ["Item"]);
    assert_eq!(found.scanned, ["Visit"]);
    assert_eq!(found.hits.len(), 13, "{:?}", found.hits);
    let visits = RowQuery {
        table: "Visit".into(),
        limit: 1,
        ..RowQuery::default()
    };
    let visit = link.rows(&visits, &Cancel::default()).must("a page");
    assert_eq!(visit.rows[0].values[0].as_deref(), Some("2024-01-02"));
    assert_eq!(visit.rows[0].values[5], None);
}

/// Whether a page of `Item` with `filters` was read one by one, and its `ItemNum` values.
fn filtered_items(link: &mut dyn Link, filters: &[(&str, FilterOp, &str)]) -> (bool, Vec<String>) {
    let query = RowQuery {
        table: "Item".into(),
        fields: vec!["ItemNum".into()],
        filters: filters
            .iter()
            .map(|(field, op, value)| RowFilter {
                field: (*field).into(),
                op: *op,
                value: Some((*value).into()),
            })
            .collect(),
        limit: 50,
        ..RowQuery::default()
    };
    let page = link.rows(&query, &Cancel::default()).must("a page");
    let numbers = page.rows.iter().filter_map(|row| row.values[0].clone());
    (page.scan, numbers.collect())
}

/// An index brackets a filter only when it leads the index. A page that has a filter that no
/// index answers is read one by one, under the limits of a scan, whatever else an index answers.
fn filters_with_an_index_and_without(link: &mut dyn Link) {
    use FilterOp::{Begins, Contains, Greater};
    let mut found = |filters: &[(&str, FilterOp, &str)]| filtered_items(link, filters);
    let (scan, numbers) = found(&[("ItemNum", Greater, "100")]);
    assert!(!scan && numbers.len() == 20, "{scan} {numbers:?}");
    let (scan, numbers) = found(&[("ItemNum", Greater, "100"), ("Price", Greater, "28")]);
    assert!(scan, "a filter that no index answers is tested row by row");
    assert_eq!(
        numbers.first().map(String::as_str),
        Some("113"),
        "{numbers:?}"
    );
    assert_eq!(numbers.len(), 8);
    let (scan, numbers) = found(&[("Price", Greater, "28")]);
    assert!(scan && numbers.len() == 8, "{scan} {numbers:?}");
    let (scan, numbers) = found(&[("Note", Contains, "red")]);
    assert!(!scan && numbers.len() == 12, "{scan} {numbers:?}");
    let (scan, numbers) = found(&[("Note", Contains, "red"), ("Price", Greater, "20")]);
    assert!(scan && numbers.len() == 4, "{scan} {numbers:?}");
    let (scan, numbers) = found(&[("Name", Begins, "Item 11")]);
    assert!(!scan && numbers.len() == 10, "{scan} {numbers:?}");
}

/// A table whose word index covers an array field.
const LAMPS: &str = "ADD TABLE \"Lamp\"\n  AREA \"Schema Area\"\n  DUMP-NAME \"lamp\"\n\nADD FIELD \"Tag\" OF \"Lamp\" AS character\n  FORMAT \"x(12)\"\n  INITIAL \"\"\n  POSITION 2\n  EXTENT 3\n  ORDER 10\n\nADD INDEX \"Tag\" ON \"Lamp\"\n  AREA \"Schema Area\"\n  WORD\n  INDEX-FIELD \"Tag\" ASCENDING\n\n.\nPSC\ncpstream=UTF-8\n.\n0000000000\n";

/// A search through the word index of an array field names the element that holds the word.
fn search_in_an_array_with_a_word_index(link: &mut dyn Link) {
    link.load(LAMPS, &Cancel::default()).must("the load works");
    let make = "CREATE Lamp. Lamp.Tag[2] = \"red lamp\".\nCREATE Lamp. Lamp.Tag[1] = \"blue\".\n";
    assert!(link.run(make, &Cancel::default()).must("rows").passed);
    let search = SearchQuery {
        text: "lamp".into(),
        tables: vec!["Lamp".into()],
        limit: 10,
    };
    let found = link.search(&search, &Cancel::default());
    let found = found.must("a search of an array in a word index");
    assert_eq!(found.indexed, ["Lamp"]);
    assert_eq!(found.hits.len(), 1, "{:?}", found.hits);
    assert_eq!(found.hits[0].text, "red lamp");
    assert_eq!(found.hits[0].field, "Tag[2]");
}

fn migration_facts(link: &mut dyn Link) {
    let added = "ADD FIELD \"Size\" OF \"Item\" AS character\n  FORMAT \"x(4)\"\n  INITIAL \"M\"\n  POSITION 6\n  ORDER 50\n\n.\nPSC\ncpstream=UTF-8\n.\n0000000000\n";
    link.load(added, &Cancel::default()).must("the load works");
    let sizes = RowQuery {
        table: "Item".into(),
        fields: vec!["Size".into()],
        limit: 1,
        ..RowQuery::default()
    };
    let page = link.rows(&sizes, &Cancel::default()).must("a page");
    println!("an added field on an old row: {:?}", page.rows[0].values[0]);
    let wider =
        "UPDATE FIELD \"ItemNum\" OF \"Item\" AS int64\n\n.\nPSC\ncpstream=UTF-8\n.\n0000000000\n";
    println!(
        "integer to int64 on an indexed field: {:?}",
        link.load(wider, &Cancel::default())
    );
    let dump = link.dump(&Cancel::default()).must("the dump works");
    let at = dump.find("ADD FIELD \"ItemNum\"").must("the text is there");
    println!("after it: {}", dump[at..].lines().next().must("a line"));
    let inactive = "ADD INDEX \"PriceName\" ON \"Item\"\n  AREA \"Schema Area\"\n  INACTIVE\n  INDEX-FIELD \"Price\" ASCENDING\n  INDEX-FIELD \"Name\" ASCENDING\n\n.\nPSC\ncpstream=UTF-8\n.\n0000000000\n";
    link.load(inactive, &Cancel::default())
        .must("the load works");
    let order = RowQuery {
        table: "Item".into(),
        index: Some("PriceName".into()),
        limit: 1,
        ..RowQuery::default()
    };
    let inactive = link.rows(&order, &Cancel::default());
    assert!(
        matches!(inactive, Err(LinkError::Refused(_))),
        "{inactive:?}"
    );
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_scratch_database_takes_a_schema_and_rows() {
    let place = place();
    place.shell(&format!("mkdir -p {0}", place.scratch));
    let mut link = AblDialer::new()
        .dial_scratch(&place.connection("", Access::ReadOnly), &Cancel::default())
        .unwrap();
    println!("facts: {:?}", link.facts());
    assert!(link.facts().openedge_version.starts_with("12."));
    link.load(SCHEMA, &Cancel::default()).unwrap();
    link.load(AREAS, &Cancel::default()).unwrap();
    let dump = link.dump(&Cancel::default()).unwrap();
    assert!(
        dump.contains("AREA \"Data\"") && dump.contains("AREA \"Index\""),
        "{dump}"
    );
    let run = link.run(DATA, &Cancel::default()).unwrap();
    assert!(run.passed, "{}", run.output);
    let broken = link.run("FIND FIRST Nope.", &Cancel::default()).unwrap();
    assert!(!broken.passed);
    println!("a broken script: {}", broken.output.trim());
    pages_and_search(link.as_mut());
    filters_with_an_index_and_without(link.as_mut());
    search_in_an_array_with_a_word_index(link.as_mut());
    migration_facts(link.as_mut());
    let measured = link.measure(&Cancel::default()).unwrap();
    assert!(measured.areas.iter().any(|area| area.name == "Schema Area"));
    assert_eq!(measured.sequences, [("NextItem".to_string(), 100)]);
    drop(link);
    let left = place.shell(&format!("ls {0}", place.scratch));
    assert!(!left.contains("oxs-scratch-"), "{left}");
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_served_database_shows_its_sessions_and_counters() {
    let place = place();
    let db = format!("{}/served/shop", place.scratch);
    place.shell(&format!(
        "rm -rf {s}/served && mkdir -p {s}/served && cd {s}/served && {d}/bin/prodb shop empty >/dev/null && {d}/bin/proserve shop >/dev/null",
        s = place.scratch,
        d = place.dlc
    ));
    let develop = place.connection(&format!("-db {db}"), Access::Develop);
    let mut link = AblDialer::new().dial(&develop, &Cancel::default()).unwrap();
    link.load(SCHEMA, &Cancel::default()).unwrap();
    assert!(link.run(DATA, &Cancel::default()).unwrap().passed);
    let reader = place.connection(&format!("-db {db}"), Access::ReadOnly);
    let mut other = AblDialer::new().dial(&reader, &Cancel::default()).unwrap();
    assert_eq!(other.load("", &Cancel::default()), Err(LinkError::ReadOnly));
    let before = other.measure(&Cancel::default()).unwrap();
    pages_and_search(other.as_mut());
    let after = other.measure(&Cancel::default()).unwrap();
    println!("sessions: {:?}", after.sessions);
    println!("activity: {:?}", after.activity);
    assert!(after.sessions.len() >= 2);
    assert!(after.activity.record_reads > before.activity.record_reads);
    let item = after
        .tables
        .iter()
        .find(|table| table.table == "Item")
        .unwrap();
    assert!(item.reads.unwrap_or(0) > 0, "{item:?}");
    drop(other);
    drop(link);
    place.shell(&format!(
        "cd {s}/served && timeout 60 {d}/bin/proshut shop -by >/dev/null; cd {s} && rm -rf served",
        s = place.scratch,
        d = place.dlc
    ));
}

/// Passwords that a parameter file has to carry as they are.
const PASSWORDS: &[&str] = &[
    "plain",
    "p\"q",
    "p'q",
    "p\\q",
    "p~q",
    "p q",
    "p#q",
    "p\\\"q",
    "\"start",
    "end\\",
    "p~\"q",
    "sp #h\"'\\~",
];

/// The word of ABL that gives `text`, one `CHR` at a time.
fn abl_text(text: &str) -> String {
    let parts: Vec<String> = text.bytes().map(|byte| format!("CHR({byte})")).collect();
    parts.join(" + ")
}

/// A program named `_progres`, which gives the words of the runtime of this
/// computer to the runtime of the container, with the file `-pf` names.
fn local_runtime(place: &Place) -> String {
    let folder = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("link-runtime");
    std::fs::create_dir_all(&folder).must("a folder");
    let script = format!(
        "#!/bin/sh\nrest=''\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n    -pf) pf=\"$2\"; shift 2;;\n    -bytes) bytes=\"$2\"; shift 2;;\n    *) rest=\"$rest $1\"; shift;;\n  esac\ndone\n{exec} sh -c \"cat > {scratch}/pw.pf\" < \"$pf\"\nexec {exec} sh -c \"cd {scratch} && head -c $bytes > pw.p && {dlc}/bin/_progres$rest -pf pw.pf -p pw.p; rm -f pw.pf pw.p\"\n",
        exec = place.exec.join(" "),
        scratch = place.scratch,
        dlc = place.dlc,
    );
    let path = folder.join("_progres");
    std::fs::write(&path, script).must("the script");
    #[cfg(unix)]
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .must("the mode");
    path.display().to_string()
}

#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_password_with_special_characters_logs_in() {
    let place = place();
    let db = format!("{}/users/db", place.scratch);
    place.shell(&format!(
        "rm -rf {s}/users && mkdir -p {s}/users && cd {s}/users && {d}/bin/procopy {d}/empty8 db >/dev/null",
        s = place.scratch,
        d = place.dlc
    ));
    let mut make = String::new();
    for (at, password) in PASSWORDS.iter().enumerate() {
        make.push_str(&format!(
            "CREATE _User.\nASSIGN _User._Userid = \"u{at}\" _User._Password = ENCODE({}).\n",
            abl_text(password)
        ));
    }
    let open = place.connection(&format!("-db {db} -1"), Access::Develop);
    let mut link = AblDialer::new()
        .dial(&open, &Cancel::default())
        .must("open");
    assert!(link.run(&make, &Cancel::default()).must("users").passed);
    drop(link);
    let program = local_runtime(&place);
    let mut refused = Vec::new();
    for (at, password) in PASSWORDS.iter().enumerate() {
        let connection = Connection {
            name: "login".into(),
            command: [
                program.as_str(),
                "-b",
                "-db",
                &db,
                "-1",
                "-U",
                &format!("u{at}"),
                "-P",
                "{env:OXS_TEST_PASSWORD}",
                "-bytes",
                "{program_bytes}",
            ]
            .map(String::from)
            .to_vec(),
            directory: None,
            runtime_directory: Some(place.scratch.clone()),
            access: Access::Develop,
            scratch_command: Vec::new(),
        };
        let wanted = (*password).to_string();
        let dialer = AblDialer::with_variables(move |name| {
            (name == "OXS_TEST_PASSWORD").then(|| wanted.clone())
        })
        .waiting_at_most(std::time::Duration::from_secs(60));
        match dialer.dial(&connection, &Cancel::default()) {
            Err(error) => refused.push(format!("{password}: {error}")),
            Ok(mut link) if at == 0 => {
                let line = link.activate_index("Item", "PriceName", &Cancel::default());
                if !matches!(line, Ok(Storage::ForPerson(ref text)) if text.starts_with("proutil "))
                {
                    refused.push(format!(
                        "a step with a password is not left to a person: {line:?}"
                    ));
                }
            }
            Ok(_) => {}
        }
    }
    place.shell(&format!("rm -rf {}/users", place.scratch));
    assert!(refused.is_empty(), "{refused:#?}");
}

/// An inactive index on `Item`, for a step on the storage.
const INACTIVE: &str = "ADD INDEX \"PriceName\" ON \"Item\"\n  AREA \"Schema Area\"\n  INACTIVE\n  INDEX-FIELD \"Price\" ASCENDING\n  INDEX-FIELD \"Name\" ASCENDING\n\n.\nPSC\ncpstream=UTF-8\n.\n0000000000\n";

/// A database whose folder has a space and a comma opens again after `proutil`.
#[test]
#[ignore = "needs an OpenEdge runtime"]
fn a_step_on_the_storage_opens_a_database_whose_path_has_a_space_and_a_comma_again() {
    let place = place();
    let folder = format!("{}/odd name,here", place.scratch);
    let db = format!("{folder}/shop");
    place.shell(&format!(
        "rm -rf '{folder}' && mkdir -p '{folder}' && cd '{folder}' && {d}/bin/prodb shop empty >/dev/null",
        d = place.dlc
    ));
    let single = place.connection(&format!("-db '{db}' -1"), Access::Develop);
    let mut link = AblDialer::new()
        .dial(&single, &Cancel::default())
        .must("open");
    link.load(SCHEMA, &Cancel::default()).must("the schema");
    link.load(INACTIVE, &Cancel::default()).must("the index");
    let done = link.activate_index("Item", "PriceName", &Cancel::default());
    let reads = RowQuery {
        table: "Item".into(),
        limit: 1,
        ..RowQuery::default()
    };
    let page = link.rows(&reads, &Cancel::default());
    drop(link);
    place.shell(&format!("rm -rf '{folder}'"));
    assert_eq!(done, Ok(Storage::Done));
    assert!(page.is_ok(), "{page:?}");
}
