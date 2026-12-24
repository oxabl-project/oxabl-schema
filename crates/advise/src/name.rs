use oxabl_schema::{NameProblem, SCHEMA_NAME_LENGTH_MAX, SchemaNameKind, Table, check_schema_name};
use oxabl_schema_api::Finding;

use crate::rule::{NM001, NM002, NM003, NM004, table_object};
use crate::text::{list, some_of};

pub(crate) fn check(table: &Table, out: &mut Vec<Finding>) {
    reserved(table, out);
    too_long(table, out);
}

pub(crate) fn check_all(tables: &[&Table], out: &mut Vec<Finding>) {
    hyphens(tables, out);
    clashes(tables, out);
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

fn reserved(table: &Table, out: &mut Vec<Finding>) {
    let found = problem_names(table, |problem| problem == NameProblem::Reserved);
    if !found.is_empty() {
        let note = format!("Reserved: {}.", list(&found));
        out.push(NM001.finding(Some(table_object(&table.display_name)), Some(note)));
    }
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
