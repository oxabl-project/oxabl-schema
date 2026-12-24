use oxabl_schema::{Field, Index, SchemaType, Table, parse_display_format, redundant_to};
use oxabl_schema_api::{Edit, Finding};

use crate::rule::{
    IX001, IX002, IX003, IX004, IX005, IX006, IX007, IX008, IX009, IX010, index_object,
    table_object,
};

const INDEXES_MAX: usize = 12;
const COMPONENTS_MAX: usize = 16;
const ENTRY_BYTES_WARN: u64 = 1_600;
const COMPONENT_OVERHEAD_BYTES: u64 = 2;

pub(crate) fn check(table: &Table, out: &mut Vec<Finding>) {
    repeated(table, out);
    too_many(table, out);
    logical_first(table, out);
    no_index(table, out);
    no_unique(table, out);
    primary_not_unique(table, out);
    inactive(table, out);
    too_wide(table, out);
}

fn is_default(index: &Index) -> bool {
    index.display_name.eq_ignore_ascii_case("default")
}

fn has_real_index(table: &Table) -> bool {
    table.indexes.iter().any(|index| !is_default(index))
}

fn repeated(table: &Table, out: &mut Vec<Finding>) {
    for index in &table.indexes {
        let Some((other, _)) = redundant_to(table, index) else {
            continue;
        };
        let note = format!("{} covers it.", other.display_name);
        let object = index_object(&table.display_name, &index.display_name);
        let mut finding = IX001.finding(Some(object.clone()), Some(note));
        finding.fix = vec![Edit::Remove { object }];
        out.push(finding);
    }
}

fn too_many(table: &Table, out: &mut Vec<Finding>) {
    let count = table.indexes.iter().filter(|i| !is_default(i)).count();
    if count > INDEXES_MAX {
        let note = format!("It has {count}.");
        out.push(IX002.finding(Some(table_object(&table.display_name)), Some(note)));
    }
}

fn logical_first(table: &Table, out: &mut Vec<Finding>) {
    for index in table.indexes.iter().filter(|index| !index.word) {
        let first = index
            .fields
            .first()
            .and_then(|part| table.get_field(&part.name));
        if first.is_some_and(|field| field.data_type == SchemaType::Logical) {
            let object = index_object(&table.display_name, &index.display_name);
            out.push(IX003.finding(Some(object), None));
        }
    }
}

fn no_index(table: &Table, out: &mut Vec<Finding>) {
    if !has_real_index(table) {
        out.push(IX006.finding(Some(table_object(&table.display_name)), None));
    }
}

fn no_unique(table: &Table, out: &mut Vec<Finding>) {
    if !has_real_index(table) {
        return;
    }
    let unique = table
        .indexes
        .iter()
        .any(|index| index.unique && !index.inactive);
    if !unique {
        out.push(IX004.finding(Some(table_object(&table.display_name)), None));
    }
}

fn primary_not_unique(table: &Table, out: &mut Vec<Finding>) {
    if !table
        .indexes
        .iter()
        .any(|index| index.unique && !index.inactive)
    {
        return;
    }
    for index in table
        .indexes
        .iter()
        .filter(|i| i.primary && !i.unique && !is_default(i))
    {
        let object = index_object(&table.display_name, &index.display_name);
        out.push(IX005.finding(Some(object), None));
    }
}

fn inactive(table: &Table, out: &mut Vec<Finding>) {
    for index in table.indexes.iter().filter(|index| index.inactive) {
        let rule = if index.primary { IX008 } else { IX007 };
        let object = index_object(&table.display_name, &index.display_name);
        out.push(rule.finding(Some(object), None));
    }
}

fn too_wide(table: &Table, out: &mut Vec<Finding>) {
    for index in table.indexes.iter().filter(|index| !index.word) {
        let object = index_object(&table.display_name, &index.display_name);
        if index.fields.len() > COMPONENTS_MAX {
            let note = format!("It has {} fields.", index.fields.len());
            out.push(IX009.finding(Some(object.clone()), Some(note)));
        }
        let bytes = entry_bytes(table, index);
        if bytes >= ENTRY_BYTES_WARN {
            let note = format!("An entry may reach {bytes} bytes.");
            out.push(IX010.finding(Some(object), Some(note)));
        }
    }
}

fn entry_bytes(table: &Table, index: &Index) -> u64 {
    index
        .fields
        .iter()
        .filter_map(|part| table.get_field(&part.name))
        .map(|field| field_bytes(field) + COMPONENT_OVERHEAD_BYTES)
        .sum()
}

fn field_bytes(field: &Field) -> u64 {
    match field.data_type {
        SchemaType::Integer => 5,
        SchemaType::Int64 | SchemaType::Recid | SchemaType::Rowid | SchemaType::Datetime => 9,
        SchemaType::Decimal => 10,
        SchemaType::Date => 5,
        SchemaType::DatetimeTz => 13,
        SchemaType::Logical => 2,
        SchemaType::Character | SchemaType::Longchar => text_bytes(field),
        _ => 8,
    }
}

fn text_bytes(field: &Field) -> u64 {
    if let Some(max) = field.max_width {
        return u64::from(max);
    }
    field
        .format
        .as_deref()
        .and_then(|format| parse_display_format(format, &field.data_type).ok())
        .map_or(8, |format| u64::from(format.width))
}
