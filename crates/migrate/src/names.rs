use std::collections::BTreeSet;

use oxabl_schema::SchemaType;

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
