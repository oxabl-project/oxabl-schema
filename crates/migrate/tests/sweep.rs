//! Every mix of a few kinds of change, planned, loaded in order and read back, against
//! `tests/golden/sweep.txt`, which a person read. `OXS_BLESS=1` writes it again after a change that
//! is meant.

mod common;

use std::fmt::Write as _;
use std::path::PathBuf;

use common::{check_down, check_scripts, check_sections, load, plan_of, rename};
use oxabl_schema_api::{Migration, ObjectKind, RenameHint};
use oxabl_schema_image::Image;

macro_rules! put {
    ($out:expr, $($arg:tt)*) => {
        assert!(writeln!($out, $($arg)*).is_ok(), "text goes to memory")
    };
}

const TYPES: [&str; 8] = [
    "character",
    "integer",
    "int64",
    "decimal",
    "logical",
    "date",
    "datetime",
    "datetime-tz",
];

#[derive(Clone)]
struct Field {
    name: &'static str,
    kind: &'static str,
    extent: Option<u32>,
    mandatory: bool,
    initial: Option<&'static str>,
    case_sensitive: bool,
    order: u32,
}

#[derive(Clone)]
struct Index {
    name: &'static str,
    parts: Vec<(&'static str, bool)>,
    unique: bool,
    primary: bool,
    word: bool,
    inactive: bool,
}

#[derive(Clone)]
struct Table {
    fields: Vec<Field>,
    indexes: Vec<Index>,
}

fn field(name: &'static str, kind: &'static str, order: u32) -> Field {
    Field {
        name,
        kind,
        extent: None,
        mandatory: false,
        initial: None,
        case_sensitive: false,
        order,
    }
}

fn index(name: &'static str, parts: &[&'static str]) -> Index {
    Index {
        name,
        parts: parts.iter().map(|part| (*part, true)).collect(),
        unique: false,
        primary: false,
        word: false,
        inactive: false,
    }
}

fn base() -> Table {
    let mut pk = index("Pk", &["Id"]);
    pk.unique = true;
    pk.primary = true;
    Table {
        fields: vec![
            field("Id", "integer", 10),
            field("Code", "character", 20),
            field("Name", "character", 30),
            field("Price", "decimal", 40),
            field("Since", "date", 50),
        ],
        indexes: vec![pk, index("ByCode", &["Code"])],
    }
}

fn format_of(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "character" => ("x(20)", "\"\""),
        "integer" | "int64" => ("->,>>>,>>9", "\"0\""),
        "decimal" => ("->>,>>9.99", "\"0\""),
        "logical" => ("yes/no", "\"no\""),
        "date" => ("99/99/99", "?"),
        "datetime" => ("99/99/9999 HH:MM:SS.SSS", "?"),
        _ => ("99/99/9999 HH:MM:SS.SSS+HH:MM", "?"),
    }
}

fn df(table: &Table) -> String {
    let mut text = String::from("ADD TABLE \"Item\"\n  AREA \"Data\"\n\n");
    for (at, field) in table.fields.iter().enumerate() {
        let (format, initial) = format_of(field.kind);
        let initial = field
            .initial
            .map_or(initial.to_string(), |value| format!("\"{value}\""));
        text.push_str(&format!(
            "ADD FIELD \"{}\" OF \"Item\" AS {}\n  FORMAT \"{format}\"\n  INITIAL {initial}\n  POSITION {}\n",
            field.name,
            field.kind,
            at + 2
        ));
        if field.kind == "decimal" {
            text.push_str("  DECIMALS 2\n");
        }
        if let Some(extent) = field.extent {
            text.push_str(&format!("  EXTENT {extent}\n"));
        }
        if field.case_sensitive {
            text.push_str("  CASE-SENSITIVE\n");
        }
        if field.mandatory {
            text.push_str("  MANDATORY\n");
        }
        text.push_str(&format!("  ORDER {}\n\n", field.order));
    }
    for index in &table.indexes {
        text.push_str(&format!(
            "ADD INDEX \"{}\" ON \"Item\"\n  AREA \"Index\"\n",
            index.name
        ));
        for (flag, word) in [
            (index.unique, "UNIQUE"),
            (index.inactive, "INACTIVE"),
            (index.primary, "PRIMARY"),
            (index.word, "WORD"),
        ] {
            if flag {
                text.push_str(&format!("  {word}\n"));
            }
        }
        for (part, ascending) in &index.parts {
            let way = if *ascending {
                "ASCENDING"
            } else {
                "DESCENDING"
            };
            text.push_str(&format!("  INDEX-FIELD \"{part}\" {way}\n"));
        }
        text.push('\n');
    }
    text.push_str(".\nPSC\ncpstream=UTF-8\n.\n0000000000\n");
    text
}

struct Sweep {
    out: String,
    failures: Vec<String>,
}

impl Sweep {
    fn run(&mut self, label: &str, from: &Table, to: &Table, renames: &[RenameHint]) -> Migration {
        for text in [df(from), df(to)] {
            let clean = Image::from_df(&text).is_ok_and(|loaded| loaded.problems.is_empty());
            if !clean {
                put!(self.out, "{label}\n  the schema does not load");
                return plan_of(&load(&df(&base())), &load(&df(&base())), &[]);
            }
        }
        let (a, b) = (load(&df(from)), load(&df(to)));
        let migration = plan_of(&a, &b, renames);
        for (what, result) in [
            ("sections", check_sections(&a, &b, &migration)),
            (
                "down",
                migration
                    .down
                    .as_ref()
                    .map_or(Ok(()), |_| check_down(&a, &b, &migration)),
            ),
            ("scripts", check_scripts(&migration)),
        ] {
            if let Err(error) = result {
                self.failures.push(format!("{label}: {what}: {error}"));
            }
        }
        let sections: Vec<String> = migration
            .sections
            .iter()
            .map(|s| format!("{:?}", s.kind))
            .collect();
        let risks: Vec<String> = migration
            .risks
            .iter()
            .map(|r| {
                let place = r
                    .object
                    .table
                    .as_deref()
                    .map_or(String::new(), |t| format!("{t}."));
                format!("{} {place}{}", r.code, r.object.name)
            })
            .collect();
        let scripts: Vec<&str> = migration.scripts.iter().map(|s| s.name.as_str()).collect();
        let steps: Vec<&str> = migration.steps.iter().map(|s| s.name.as_str()).collect();
        put!(
            self.out,
            "{label}\n  sections {sections:?}\n  risks {risks:?}\n  scripts {scripts:?}\n  steps {steps:?}"
        );
        if migration.down.is_none() {
            self.out.push_str("  no way back\n");
        }
        migration
    }

    fn scripts(&mut self, migration: &Migration) {
        for script in &migration.scripts {
            put!(self.out, "  --- {} ---\n{}", script.name, script.abl);
        }
    }
}

fn with_index(from: Index, to: Index) -> (Table, Table) {
    let mut a = base();
    let mut b = base();
    a.indexes.push(from);
    b.indexes.push(to);
    (a, b)
}

/// The states of an index that the app can write: a word index is neither unique nor primary.
fn index_states() -> Vec<(String, Index)> {
    let mut states = Vec::new();
    for bits in 0..16_u32 {
        let (unique, primary, word, inactive) =
            (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
        if word && (unique || primary) {
            continue;
        }
        let mut state = index("Ix", &["Name"]);
        (state.unique, state.primary, state.word, state.inactive) =
            (unique, primary, word, inactive);
        let label = format!(
            "{}{}{}{}",
            if unique { "unique " } else { "" },
            if primary { "primary " } else { "" },
            if word { "word " } else { "" },
            if inactive { "inactive " } else { "plain" }
        );
        states.push((label.trim().to_string(), state));
    }
    states
}

fn index_sweep(sweep: &mut Sweep) {
    let states = index_states();
    for (from_label, from) in &states {
        for (to_label, to) in &states {
            let (mut a, mut b) = with_index(from.clone(), to.clone());
            if from.primary {
                a.indexes[0].primary = false;
            }
            if to.primary {
                b.indexes[0].primary = false;
            }
            sweep.run(&format!("index {from_label} -> {to_label}"), &a, &b, &[]);
        }
    }
    for (label, from) in &states {
        let (mut a, mut b) = with_index(from.clone(), from.clone());
        b.fields[2].kind = "integer";
        b.fields[2].initial = Some("0");
        if from.primary {
            a.indexes[0].primary = false;
            b.indexes[0].primary = false;
        }
        sweep.run(
            &format!("index {label} on a field that changes type"),
            &a,
            &b,
            &[],
        );
    }
}

fn type_sweep(sweep: &mut Sweep) {
    for from in TYPES {
        for to in TYPES {
            let mut a = base();
            let mut b = base();
            a.fields[2].kind = from;
            b.fields[2].kind = to;
            sweep.run(&format!("type {from} -> {to}"), &a, &b, &[]);
        }
    }
}

fn fill_sweep(sweep: &mut Sweep) {
    for kind in TYPES {
        for initial in [None, Some("7"), Some("today"), Some("now"), Some("yes")] {
            let mut a = base();
            let mut b = base();
            let mut added = field("Extra", kind, 60);
            added.mandatory = true;
            added.initial = initial;
            b.fields.push(added);
            let label = format!("a mandatory {kind} field with initial {initial:?}");
            let migration = sweep.run(&label, &a, &b, &[]);
            sweep.scripts(&migration);
            a.fields.push(field("Extra", kind, 60));
            b.fields.pop();
            let mut now_mandatory = field("Extra", kind, 60);
            now_mandatory.mandatory = true;
            now_mandatory.initial = initial;
            b.fields.push(now_mandatory);
            let label = format!("a {kind} field that becomes mandatory with initial {initial:?}");
            let migration = sweep.run(&label, &a, &b, &[]);
            sweep.scripts(&migration);
        }
    }
}

type Move = (&'static str, fn(&mut Table), Option<RenameHint>);

fn on<'t>(table: &'t mut Table, name: &str) -> Option<&'t mut Field> {
    table.fields.iter_mut().find(|field| field.name == name)
}

fn at<'t>(table: &'t mut Table, name: &str) -> Option<&'t mut Index> {
    table.indexes.iter_mut().find(|index| index.name == name)
}

fn kind(table: &mut Table, name: &str, kind: &'static str) {
    if let Some(field) = on(table, name) {
        field.kind = kind;
    }
}

fn field_moves() -> Vec<Move> {
    vec![
        (
            "add a field",
            |t| t.fields.push(field("Extra", "character", 60)),
            None,
        ),
        (
            "add a mandatory field",
            |t| {
                let mut added = field("Extra", "integer", 60);
                added.mandatory = true;
                t.fields.push(added);
            },
            None,
        ),
        (
            "drop a field",
            |t| t.fields.retain(|f| f.name != "Since"),
            None,
        ),
        (
            "rename a field",
            |t| {
                if let Some(field) = on(t, "Code") {
                    field.name = "Sku";
                }
            },
            Some(rename(ObjectKind::Field, Some("Item"), "Code", "Sku")),
        ),
        (
            "a field becomes mandatory",
            |t| {
                if let Some(field) = on(t, "Name") {
                    field.mandatory = true;
                }
            },
            None,
        ),
        (
            "a field gets an extent",
            |t| {
                if let Some(field) = on(t, "Name") {
                    field.extent = Some(3);
                }
            },
            None,
        ),
        (
            "a field becomes case sensitive",
            |t| {
                if let Some(field) = on(t, "Name") {
                    field.case_sensitive = true;
                }
            },
            None,
        ),
    ]
}

fn type_moves() -> Vec<Move> {
    vec![
        ("integer widens", |t| kind(t, "Id", "int64"), None),
        (
            "a decimal becomes text",
            |t| kind(t, "Price", "character"),
            None,
        ),
        (
            "a text becomes a number",
            |t| kind(t, "Name", "decimal"),
            None,
        ),
        (
            "a date becomes text",
            |t| kind(t, "Since", "character"),
            None,
        ),
    ]
}

fn index_moves() -> Vec<Move> {
    vec![
        (
            "add an index",
            |t| t.indexes.push(index("ByName", &["Name"])),
            None,
        ),
        (
            "drop an index",
            |t| t.indexes.retain(|i| i.name != "ByCode"),
            None,
        ),
        (
            "rename an index",
            |t| {
                if let Some(index) = at(t, "ByCode") {
                    index.name = "ByCode2";
                }
            },
            Some(rename(ObjectKind::Index, Some("Item"), "ByCode", "ByCode2")),
        ),
        (
            "an index becomes unique",
            |t| {
                if let Some(index) = at(t, "ByCode") {
                    index.unique = true;
                }
            },
            None,
        ),
        (
            "an index goes two fields wide",
            |t| {
                if let Some(index) = at(t, "ByCode") {
                    index.parts.push(("Name", true));
                }
            },
            None,
        ),
        (
            "an index goes down",
            |t| {
                if let Some(index) = at(t, "ByCode") {
                    index.parts[0].1 = false;
                }
            },
            None,
        ),
        (
            "the primary index moves",
            |t| {
                if let Some(index) = at(t, "Pk") {
                    index.primary = false;
                }
                if let Some(index) = at(t, "ByCode") {
                    index.primary = true;
                }
            },
            None,
        ),
        (
            "an index is added on a new field",
            |t| {
                t.fields.push(field("Extra", "character", 60));
                t.indexes.push(index("ByExtra", &["Extra"]));
            },
            None,
        ),
    ]
}

fn moves() -> Vec<Move> {
    let mut list = field_moves();
    list.extend(type_moves());
    list.extend(index_moves());
    list
}

fn move_sweep(sweep: &mut Sweep) {
    let list = moves();
    for (at, (first, change, hint)) in list.iter().enumerate() {
        let mut to = base();
        change(&mut to);
        let hints: Vec<RenameHint> = hint.iter().cloned().collect();
        sweep.run(first, &base(), &to, &hints);
        for (second, again, other) in &list[at + 1..] {
            let mut both = to.clone();
            again(&mut both);
            let mut hints = hints.clone();
            hints.extend(other.iter().cloned());
            sweep.run(&format!("{first}, and {second}"), &base(), &both, &hints);
        }
    }
}

#[test]
fn a_mix_of_changes_plans_as_a_person_read() {
    let mut sweep = Sweep {
        out: String::new(),
        failures: Vec::new(),
    };
    index_sweep(&mut sweep);
    type_sweep(&mut sweep);
    fill_sweep(&mut sweep);
    move_sweep(&mut sweep);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/sweep.txt");
    if std::env::var_os("OXS_BLESS").is_some() {
        std::fs::write(&path, &sweep.out).expect("a golden file");
    }
    let shown = sweep.failures.len().min(5);
    assert!(
        sweep.failures.is_empty(),
        "{} plans break the checks, for example:\n{}",
        sweep.failures.len(),
        sweep.failures[..shown].join("\n")
    );
    let golden = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(sweep.out == golden, "read the change, then OXS_BLESS=1");
}
