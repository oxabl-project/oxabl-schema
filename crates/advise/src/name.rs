use std::sync::LazyLock;

use oxabl_schema::{
    NameProblem, SCHEMA_NAME_LENGTH_MAX, SchemaNameKind, Sequence, Table, check_schema_name,
};
use oxabl_schema_api::{Edit, Finding, ObjectKind, ObjectName};

use crate::rule::{NM001, NM002, NM003, NM004, table_object};
use crate::text::{list, some_of};

/// The names that the Data Dictionary of OpenEdge 12.8 refuses for a table,
/// a field, an index and a sequence alike, in lower case and sorted. The
/// opt-in test `tests/refused.rs` makes it from the runtime.
const REFUSED_TEXT: &str = include_str!("refused.txt");

static REFUSED: LazyLock<Vec<&'static str>> = LazyLock::new(|| REFUSED_TEXT.lines().collect());

/// The most other names that a fix tries.
const SUFFIXES_MAX: u32 = 1_000;

pub(crate) fn check(table: &Table, out: &mut Vec<Finding>) {
    let fields: Vec<&str> = table
        .fields
        .iter()
        .map(|f| f.display_name.as_str())
        .collect();
    for name in &fields {
        refused(out, member(ObjectKind::Field, table, name), &fields);
    }
    let indexes: Vec<&str> = table
        .indexes
        .iter()
        .map(|i| i.display_name.as_str())
        .collect();
    for name in &indexes {
        refused(out, member(ObjectKind::Index, table, name), &indexes);
    }
    too_long(table, out);
}

pub(crate) fn check_all(tables: &[&Table], sequences: &[&Sequence], out: &mut Vec<Finding>) {
    let names: Vec<&str> = tables.iter().map(|t| t.display_name.as_str()).collect();
    for name in &names {
        refused(out, table_object(name), &names);
    }
    let names: Vec<&str> = sequences.iter().map(|s| s.display_name.as_str()).collect();
    for name in &names {
        let object = ObjectName {
            kind: ObjectKind::Sequence,
            table: None,
            name: (*name).to_string(),
        };
        refused(out, object, &names);
    }
    hyphens(tables, out);
    clashes(tables, out);
}

/// Whether OpenEdge refuses `name` as the name of a schema object.
pub(crate) fn is_refused(name: &str) -> bool {
    REFUSED
        .binary_search(&name.to_ascii_lowercase().as_str())
        .is_ok()
}

fn member(kind: ObjectKind, table: &Table, name: &str) -> ObjectName {
    ObjectName {
        kind,
        table: Some(table.display_name.clone()),
        name: name.to_string(),
    }
}

/// A finding with a rename when OpenEdge refuses the name of `object`.
/// `taken` holds the names of the objects of its kind next to it.
fn refused(out: &mut Vec<Finding>, object: ObjectName, taken: &[&str]) {
    if !is_refused(&object.name) {
        return;
    }
    let free = (1..=SUFFIXES_MAX)
        .map(|n| format!("{}{n}", object.name))
        .find(|name| !is_refused(name) && !taken.iter().any(|t| t.eq_ignore_ascii_case(name)));
    let mut finding = NM001.finding(Some(object.clone()), None);
    if let Some(new_name) = free {
        finding.fix = vec![Edit::Rename { object, new_name }];
    }
    out.push(finding);
}

fn names(table: &Table) -> impl Iterator<Item = (SchemaNameKind, &str)> {
    let fields = table
        .fields
        .iter()
        .map(|field| (SchemaNameKind::Field, field.display_name.as_str()));
    let indexes = table
        .indexes
        .iter()
        .map(|index| (SchemaNameKind::Index, index.display_name.as_str()));
    std::iter::once((SchemaNameKind::Table, table.display_name.as_str()))
        .chain(fields)
        .chain(indexes)
}

fn problem_names(table: &Table, wanted: impl Fn(NameProblem) -> bool) -> Vec<String> {
    names(table)
        .filter(|(kind, name)| check_schema_name(*kind, name).err().is_some_and(&wanted))
        .map(|(_, name)| name.to_string())
        .collect()
}

fn too_long(table: &Table, out: &mut Vec<Finding>) {
    let found = problem_names(table, |problem| {
        matches!(problem, NameProblem::TooLong { .. })
    });
    if !found.is_empty() {
        let note = format!("Over {SCHEMA_NAME_LENGTH_MAX}: {}.", list(&found));
        out.push(NM003.finding(Some(table_object(&table.display_name)), Some(note)));
    }
}

fn hyphens(tables: &[&Table], out: &mut Vec<Finding>) {
    let count: usize = tables
        .iter()
        .map(|table| names(table).filter(|(_, name)| name.contains('-')).count())
        .sum();
    if count > 0 {
        let total: usize = tables.iter().map(|table| names(table).count()).sum();
        let note = format!("{count} of {total} names have one.");
        out.push(NM002.finding(None, Some(note)));
    }
}

fn has_clash(table: &Table) -> bool {
    let mut sorted: Vec<&str> = table
        .fields
        .iter()
        .map(|field| field.name.as_str())
        .collect();
    sorted.sort_unstable();
    sorted.windows(2).any(|pair| pair[1].starts_with(pair[0]))
}

fn clashes(tables: &[&Table], out: &mut Vec<Finding>) {
    let found: Vec<String> = tables
        .iter()
        .filter(|table| has_clash(table))
        .map(|table| table.display_name.clone())
        .collect();
    if !found.is_empty() {
        let note = format!("{}.", some_of(&found, tables.len(), "tables"));
        out.push(NM004.finding(None, Some(note)));
    }
}
