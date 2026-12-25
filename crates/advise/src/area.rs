use oxabl_schema::{Field, Index, Table};
use oxabl_schema_api::Finding;

use crate::rule::{AR001, AR002, AR003, table_object};
use crate::text::{counted, some_of};

const SCHEMA_AREA: &str = "Schema Area";

pub(crate) fn check(table: &Table, out: &mut Vec<Finding>) {
    in_schema_area(table, out);
}

fn in_schema_area_name(area: Option<&str>) -> bool {
    area.is_none_or(|area| area.eq_ignore_ascii_case(SCHEMA_AREA))
}

fn real_indexes(table: &Table) -> impl Iterator<Item = &Index> {
    table
        .indexes
        .iter()
        .filter(|index| !index.display_name.eq_ignore_ascii_case("default"))
}

fn lob_area(field: &Field) -> Option<&str> {
    field.details.as_ref()?.lob_area.as_deref()
}

fn in_schema_area(table: &Table, out: &mut Vec<Finding>) {
    let table_in = in_schema_area_name(table.area.as_deref());
    let indexes = real_indexes(table)
        .filter(|index| in_schema_area_name(index.area.as_deref()))
        .count();
    let lobs = table
        .fields
        .iter()
        .filter(|field| lob_area(field).is_some_and(|area| in_schema_area_name(Some(area))))
        .count();
    if !table_in && indexes == 0 && lobs == 0 {
        return;
    }
    let mut parts = Vec::new();
    if table_in {
        parts.push("The table".to_string());
    }
    if indexes > 0 {
        parts.push(counted(indexes, "index", "indexes"));
    }
    if lobs > 0 {
        parts.push(counted(lobs, "large object", "large objects"));
    }
    let one = usize::from(table_in) + indexes + lobs == 1;
    let verb = if one { "is" } else { "are" };
    let note = format!("{} {verb} there.", join_and(&parts));
    let object = Some(table_object(&table.display_name));
    out.push(AR001.finding(object, Some(note)));
}

fn shares_with_indexes(table: &Table) -> bool {
    let Some(area) = table.area.as_deref() else {
        return false;
    };
    if in_schema_area_name(Some(area)) {
        return false;
    }
    let mut indexes = real_indexes(table).peekable();
    if indexes.peek().is_none() {
        return false;
    }
    indexes.all(|index| {
        index
            .area
            .as_deref()
            .is_some_and(|other| other.eq_ignore_ascii_case(area))
    })
}

fn lob_shares_area(table: &Table) -> bool {
    let Some(area) = table.area.as_deref() else {
        return false;
    };
    !in_schema_area_name(Some(area))
        && table
            .fields
            .iter()
            .any(|field| lob_area(field).is_some_and(|lob| lob.eq_ignore_ascii_case(area)))
}

pub(crate) fn check_all(tables: &[&Table], out: &mut Vec<Finding>) {
    let names = |wanted: fn(&Table) -> bool| -> Vec<String> {
        tables
            .iter()
            .filter(|table| wanted(table))
            .map(|table| table.display_name.clone())
            .collect()
    };
    let shared = names(shares_with_indexes);
    if !shared.is_empty() {
        let note = format!("{}.", some_of(&shared, tables.len(), "tables"));
        out.push(AR002.finding(None, Some(note)));
    }
    let lobs = names(lob_shares_area);
    if !lobs.is_empty() {
        let note = format!("{}.", some_of(&lobs, tables.len(), "tables"));
        out.push(AR003.finding(None, Some(note)));
    }
}

fn join_and(parts: &[String]) -> String {
    match parts.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}
