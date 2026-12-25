//! What discarding one change gives back, in cases that a person met, against
//! `tests/golden/discard.txt`, which a person read. `OXS_BLESS=1` writes it again after a change
//! that is meant.

mod common;

use std::fmt::Write as _;
use std::path::PathBuf;

use common::Must;
use oxabl_schema_api::{
    AttributeEdit, Command, Edit, ObjectKind, ObjectName, RenameHint, Reply, VersionRef,
};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts};
use oxabl_schema_engine::{Client, MemoryShelf};

macro_rules! put {
    ($out:expr, $($arg:tt)*) => {
        assert!(writeln!($out, $($arg)*).is_ok(), "text goes to memory")
    };
}

macro_rules! puts {
    ($out:expr, $($arg:tt)*) => {
        assert!(write!($out, $($arg)*).is_ok(), "text goes to memory")
    };
}

fn field(table: &str, name: &str, data_type: &str, order: u32) -> String {
    let places = if table == "Customer" {
        String::new()
    } else {
        format!("  POSITION {}\n  ORDER {order}\n", order / 10 + 1)
    };
    format!("ADD FIELD \"{name}\" OF \"{table}\" AS {data_type}\n  FORMAT \"x(8)\"\n{places}\n")
}

fn base() -> String {
    let mut text = String::from(
        "ADD SEQUENCE \"NextOrder\"\n  INITIAL 1\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n\nADD TABLE \"Customer\"\n  AREA \"Data\"\n  LABEL \"Customer\"\n\n",
    );
    for (order, (name, kind)) in (1_u32..).zip([
        ("Code", "character"),
        ("CustNum", "integer"),
        ("Name", "character"),
        ("City", "character"),
        ("Balance", "decimal"),
    ]) {
        text.push_str(&field("Customer", name, kind, order * 10));
    }
    text.push_str("ADD INDEX \"CustNum\" ON \"Customer\"\n  AREA \"Data\"\n  UNIQUE\n  PRIMARY\n  INDEX-FIELD \"CustNum\" ASCENDING\n\n");
    text.push_str("ADD INDEX \"NameIx\" ON \"Customer\"\n  AREA \"Data\"\n  INDEX-FIELD \"Name\" ASCENDING\n\n");
    text.push_str("ADD TABLE \"Order\"\n  AREA \"Data\"\n\n");
    text.push_str(&field("Order", "OrderNum", "integer", 10));
    text.push_str(&field("Order", "Total", "decimal", 20));
    text.push_str("ADD INDEX \"OrderNum\" ON \"Order\"\n  AREA \"Data\"\n  UNIQUE\n  PRIMARY\n  INDEX-FIELD \"OrderNum\" ASCENDING\n\n");
    text.push_str(".\nPSC\ncpstream=UTF-8\n.\n0000000000\n");
    text
}

fn name(kind: ObjectKind, table: Option<&str>, name: &str) -> ObjectName {
    ObjectName {
        kind,
        table: table.map(str::to_owned),
        name: name.into(),
    }
}

fn start() -> Client {
    let world = MemoryWorld::new();
    world.put("base.df", base().as_bytes());
    let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
    let create = Command::CreateProject {
        path: "base.oxs".into(),
        df: Some("base.df".into()),
    };
    client.call(create).must();
    client
}

/// The directives of a table, with the lines that tell cases apart.
fn outline(df: &str) -> String {
    let keep = |line: &&str| {
        let line = line.trim_start();
        ["ADD ", "LABEL", "UNIQUE", "INDEX-FIELD", "INCREMENT"]
            .iter()
            .any(|start| line.starts_with(start))
    };
    let lines: Vec<&str> = df.lines().filter(keep).collect();
    format!("{}\n", lines.join("\n"))
}

fn table_df(client: &Client, table: &str) -> String {
    let command = Command::Table {
        version: VersionRef::Draft,
        name: table.into(),
    };
    match client.call(command) {
        Ok(Reply::Table(view)) => outline(&view.df),
        Ok(other) => panic!("{other:?}"),
        Err(failure) => format!("({})", failure.message),
    }
}

fn remaining(client: &Client, renames: &[RenameHint]) -> String {
    let compare = Command::Compare {
        from: VersionRef::Head,
        to: VersionRef::Draft,
        renames: renames.to_vec(),
    };
    let Reply::Changes(changes) = client.call(compare).must() else {
        panic!("changes")
    };
    let mut text = String::new();
    for top in &changes.objects {
        puts!(text, "{:?} {}", top.kind, top.object.name);
        for member in &top.members {
            puts!(
                text,
                " [{:?} {:?} {}]",
                member.kind,
                member.object.kind,
                member.object.name
            );
        }
        text.push_str("; ");
    }
    if text.is_empty() {
        text.push_str("no change");
    }
    text
}

struct Case {
    title: &'static str,
    edits: Vec<Edit>,
    discard: ObjectName,
    renames: Vec<RenameHint>,
    show: &'static [&'static str],
}

fn case(
    title: &'static str,
    edits: Vec<Edit>,
    discard: ObjectName,
    show: &'static [&'static str],
) -> Case {
    Case {
        title,
        edits,
        discard,
        renames: Vec::new(),
        show,
    }
}

fn set(object: ObjectName, keyword: &str, value: &str) -> Edit {
    Edit::Set {
        object,
        attribute: AttributeEdit {
            keyword: keyword.into(),
            value: Some(value.into()),
        },
    }
}

fn flag(object: ObjectName, keyword: &str) -> Edit {
    Edit::Set {
        object,
        attribute: AttributeEdit {
            keyword: keyword.into(),
            value: None,
        },
    }
}

fn remove(object: ObjectName) -> Edit {
    Edit::Remove { object }
}

fn rename(object: ObjectName, new_name: &str) -> Edit {
    Edit::Rename {
        object,
        new_name: new_name.into(),
    }
}

fn f(table: &str, field: &str) -> ObjectName {
    name(ObjectKind::Field, Some(table), field)
}

fn i(table: &str, index: &str) -> ObjectName {
    name(ObjectKind::Index, Some(table), index)
}

fn t(table: &str) -> ObjectName {
    name(ObjectKind::Table, None, table)
}

fn sequence_name(sequence: &str) -> ObjectName {
    name(ObjectKind::Sequence, None, sequence)
}

const CUSTOMER: &[&str] = &["Customer"];
const ADDED_FIELD: &str =
    "ADD FIELD \"Extra\" OF \"Customer\" AS character\n  FORMAT \"x(8)\"\n  \n";
const ADDED_INDEX: &str =
    "ADD INDEX \"CityIx\" ON \"Customer\"\n  AREA \"Data\"\n  INDEX-FIELD \"City\" ASCENDING\n\n";
const SEQUENCE: &str =
    "ADD SEQUENCE \"NextBill\"\n  INITIAL 1\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n\n";
const TABLE: &str = "ADD TABLE \"Memo\"\n  AREA \"Data\"\n\nADD FIELD \"Text\" OF \"Memo\" AS character\n  FORMAT \"x(8)\"\n  POSITION 2\n  ORDER 10\n\n";

fn field_cases() -> Vec<Case> {
    vec![
        case(
            "a field that was added",
            vec![Edit::Add {
                df: ADDED_FIELD.into(),
            }],
            f("Customer", "Extra"),
            CUSTOMER,
        ),
        case(
            "a field that was removed, between two others",
            vec![remove(f("Customer", "City"))],
            f("Customer", "City"),
            CUSTOMER,
        ),
        case(
            "the first field that was removed",
            vec![remove(f("Customer", "Code"))],
            f("Customer", "Code"),
            CUSTOMER,
        ),
        case(
            "the last field that was removed",
            vec![remove(f("Customer", "Balance"))],
            f("Customer", "Balance"),
            CUSTOMER,
        ),
        case(
            "a field that changed",
            vec![set(f("Customer", "Name"), "LABEL", "Who")],
            f("Customer", "Name"),
            CUSTOMER,
        ),
        case(
            "a field that was renamed",
            vec![rename(f("Customer", "Name"), "Who")],
            f("Customer", "Who"),
            CUSTOMER,
        ),
        case(
            "a change that is not there",
            vec![set(f("Customer", "Name"), "LABEL", "Who")],
            f("Customer", "City"),
            CUSTOMER,
        ),
    ]
}

fn index_cases() -> Vec<Case> {
    vec![
        case(
            "an index that was added",
            vec![Edit::Add {
                df: ADDED_INDEX.into(),
            }],
            i("Customer", "CityIx"),
            CUSTOMER,
        ),
        case(
            "an index that was removed",
            vec![remove(i("Customer", "NameIx"))],
            i("Customer", "NameIx"),
            CUSTOMER,
        ),
        case(
            "an index that changed",
            vec![flag(i("Customer", "NameIx"), "UNIQUE")],
            i("Customer", "NameIx"),
            CUSTOMER,
        ),
        case(
            "an index back that names a removed field",
            vec![
                remove(i("Customer", "NameIx")),
                remove(f("Customer", "Name")),
            ],
            i("Customer", "NameIx"),
            CUSTOMER,
        ),
        case(
            "a field back that an index of the draft needs",
            vec![
                remove(i("Customer", "NameIx")),
                remove(f("Customer", "Name")),
            ],
            f("Customer", "Name"),
            CUSTOMER,
        ),
    ]
}

fn object_cases() -> Vec<Case> {
    vec![
        case(
            "a table that was added",
            vec![Edit::Add { df: TABLE.into() }],
            t("Memo"),
            &[],
        ),
        case(
            "a field of a table that was added",
            vec![Edit::Add { df: TABLE.into() }],
            f("Memo", "Text"),
            &[],
        ),
        case(
            "a table that was removed",
            vec![remove(t("Order"))],
            t("Order"),
            &["Order"],
        ),
        case(
            "a field of a table that was removed",
            vec![remove(t("Order"))],
            f("Order", "Total"),
            &[],
        ),
        case(
            "a table that was changed",
            vec![set(t("Order"), "LABEL", "Sales")],
            t("Order"),
            &["Order"],
        ),
        case(
            "a sequence that was added",
            vec![Edit::Add {
                df: SEQUENCE.into(),
            }],
            sequence_name("NextBill"),
            &[],
        ),
        case(
            "a sequence that was removed",
            vec![remove(sequence_name("NextOrder"))],
            sequence_name("NextOrder"),
            &[],
        ),
        case(
            "a sequence that changed",
            vec![set(sequence_name("NextOrder"), "INCREMENT", "5")],
            sequence_name("NextOrder"),
            &[],
        ),
        case(
            "a name that no table has",
            vec![set(t("Order"), "LABEL", "Sales")],
            t("Nowhere"),
            &[],
        ),
        case(
            "a field of a table that is not changed",
            vec![set(t("Order"), "LABEL", "Sales")],
            f("Customer", "Name"),
            &[],
        ),
    ]
}

fn renamed_cases() -> Vec<Case> {
    vec![
        case(
            "a table that was renamed",
            vec![rename(t("Order"), "Sale")],
            t("Sale"),
            &["Order", "Sale"],
        ),
        case(
            "a field of a renamed table that was removed",
            vec![rename(t("Customer"), "Client"), remove(f("Client", "Code"))],
            f("Client", "Code"),
            &["Client"],
        ),
        case(
            "a field of a renamed table that was removed in the middle",
            vec![rename(t("Customer"), "Client"), remove(f("Client", "City"))],
            f("Client", "City"),
            &["Client"],
        ),
    ]
}

fn cases() -> Vec<Case> {
    let mut list = field_cases();
    list.extend(index_cases());
    list.extend(object_cases());
    list.extend(renamed_cases());
    let hint = |found: &mut Case, old: &str, new: &str| {
        found.renames = vec![RenameHint {
            object: t(old),
            new_name: new.into(),
        }];
    };
    for found in &mut list {
        match found.title {
            "a table that was renamed" => hint(found, "Order", "Sale"),
            title if title.contains("renamed table") => hint(found, "Customer", "Client"),
            _ => {}
        }
    }
    let mut hinted = case(
        "a renamed field, told by a hint",
        vec![rename(f("Customer", "City"), "Town")],
        f("Customer", "Town"),
        CUSTOMER,
    );
    hinted.renames = vec![RenameHint {
        object: f("Customer", "City"),
        new_name: "Town".into(),
    }];
    list.push(hinted);
    list
}

#[test]
fn a_discard_gives_back_what_a_person_expects() {
    let mut out = String::new();
    for case in cases() {
        let client = start();
        client.call(Command::Edit { edits: case.edits }).must();
        let before = remaining(&client, &case.renames);
        let discard = Command::DiscardChange {
            object: case.discard.clone(),
            renames: case.renames.clone(),
        };
        let answer = match client.call(discard) {
            Ok(reply) => format!("{reply:?}"),
            Err(failure) => format!("{:?}: {}", failure.kind, failure.message),
        };
        put!(
            out,
            "=== {} ===\nbefore: {before}\nanswer: {answer}\nafter: {}",
            case.title,
            remaining(&client, &case.renames)
        );
        for table in case.show {
            put!(out, "{table}:\n{}", table_df(&client, table));
        }
    }
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/discard.txt");
    if std::env::var_os("OXS_BLESS").is_some() {
        std::fs::write(&path, &out).must();
    }
    let golden = std::fs::read_to_string(&path).unwrap_or_default();
    if out != golden {
        let actual = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("discard.actual.txt");
        std::fs::write(&actual, &out).must();
        panic!("read {}, then OXS_BLESS=1", actual.display());
    }
}
