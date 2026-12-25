use std::collections::BTreeSet;

use oxabl_schema::{Schema, SchemaType, Table};
use oxabl_schema_image::Compared;

/// The longest name of a schema object.
const NAME_BYTES_MAX: usize = 32;

pub(crate) fn fold(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// A name like `base` that no name of `taken` (folded) has.
pub(crate) fn temp_name(base: &str, taken: &BTreeSet<String>) -> String {
    let bound = taken.len() + 1;
    let name = (1..=bound)
        .map(|n| {
            let suffix = if n == 1 {
                "-mig".to_string()
            } else {
                format!("-mig{n}")
            };
            let keep = NAME_BYTES_MAX.saturating_sub(suffix.len());
            let stem: String = base.chars().take(keep).collect();
            format!("{stem}{suffix}")
        })
        .find(|name| !taken.contains(&fold(name)))
        .unwrap_or_default();
    assert!(!name.is_empty(), "one of n + 1 names is free");
    name
}

pub(crate) fn type_name(data_type: &SchemaType) -> &str {
    match data_type {
        SchemaType::Integer => "integer",
        SchemaType::Int64 => "int64",
        SchemaType::Decimal => "decimal",
        SchemaType::Character => "character",
        SchemaType::Longchar => "longchar",
        SchemaType::Logical => "logical",
        SchemaType::Date => "date",
        SchemaType::Datetime => "datetime",
        SchemaType::DatetimeTz => "datetime-tz",
        SchemaType::Handle => "handle",
        SchemaType::Raw => "raw",
        SchemaType::Recid => "recid",
        SchemaType::Rowid => "rowid",
        SchemaType::Blob => "blob",
        SchemaType::Clob => "clob",
        SchemaType::Unknown(atom) => atom.as_str(),
        SchemaType::Error => "?",
    }
}

/// The most names that the blockers of one plan list.
const BAD_NAMES_MAX: usize = 5;

/// Whether OpenEdge allows `name` for a table, field, index or sequence: a
/// letter, then letters, digits and `# $ % & - _`, at most 32 characters.
pub(crate) fn is_object_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    let first = bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic());
    first
        && name.len() <= NAME_BYTES_MAX
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b"#$%&-_".contains(&byte))
}

fn table_names(table: &Table) -> impl Iterator<Item = &str> {
    let fields = table.fields.iter().map(|field| field.display_name.as_str());
    let indexes = table
        .indexes
        .iter()
        .map(|index| index.display_name.as_str());
    std::iter::once(table.display_name.as_str())
        .chain(fields)
        .chain(indexes)
}

/// A blocker for each name that a script or a step of the plan would name
/// and that OpenEdge does not allow, so that no such name reaches code.
pub(crate) fn bad_names(compared: &Compared) -> Vec<String> {
    let mut bad = BTreeSet::new();
    let sides: [&Schema; 2] = [&compared.from, &compared.to];
    for table in &compared.diff.tables {
        for side in sides {
            let names = side.table(&table.name).into_iter().flat_map(table_names);
            bad.extend(
                names
                    .filter(|name| !is_object_name(name))
                    .map(str::to_string),
            );
        }
        if !is_object_name(&table.name) {
            bad.insert(table.name.clone());
        }
    }
    for sequence in &compared.diff.sequences {
        if !is_object_name(&sequence.name) {
            bad.insert(sequence.name.clone());
        }
    }
    bad.into_iter()
        .take(BAD_NAMES_MAX)
        .map(|name| format!("OpenEdge does not allow the name {name:?}"))
        .collect()
}
