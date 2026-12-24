//! The `.df` text of new objects and of attribute values.

use std::fmt::Write as _;

use oxabl_schema_api::{FieldView, IndexView, ObjectKind, ObjectName};

/// The data types that a new field may have.
pub const TYPES: &[&str] = &[
    "character",
    "integer",
    "int64",
    "decimal",
    "logical",
    "date",
    "datetime",
    "datetime-tz",
    "raw",
    "recid",
    "rowid",
];

/// A value as a `.df` writes it: in quotes, or `?` for the unknown value.
#[must_use]
pub fn quote(text: &str) -> String {
    if text == "?" {
        return text.to_string();
    }
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for c in text.chars() {
        if c == '"' {
            quoted.push('"');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}

#[must_use]
pub fn field(table: &str, name: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Field,
        table: Some(table.to_string()),
        name: name.to_string(),
    }
}

#[must_use]
pub fn index(table: &str, name: &str) -> ObjectName {
    ObjectName {
        kind: ObjectKind::Index,
        table: Some(table.to_string()),
        name: name.to_string(),
    }
}

/// The format and initial value that a new field of the type starts with.
#[must_use]
pub fn defaults(data_type: &str) -> (&'static str, &'static str) {
    match data_type {
        "character" => ("x(8)", ""),
        "integer" | "int64" => ("->,>>>,>>9", "0"),
        "decimal" => ("->>,>>9.99", "0"),
        "logical" => ("yes/no", "no"),
        "date" => ("99/99/99", "?"),
        "datetime" => ("99/99/9999 HH:MM:SS.SSS", "?"),
        "datetime-tz" => ("99/99/9999 HH:MM:SS.SSS+HH:MM", "?"),
        _ => ("x(8)", "?"),
    }
}

#[must_use]
pub fn new_table(name: &str) -> String {
    format!(
        "ADD TABLE {}\n  DUMP-NAME {}\n\n",
        quote(name),
        quote(&name.to_lowercase())
    )
}

#[must_use]
pub fn new_sequence(name: &str) -> String {
    format!(
        "ADD SEQUENCE {}\n  INITIAL 0\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n\n",
        quote(name)
    )
}

#[must_use]
pub fn new_field(table: &str, name: &str, order: u32) -> String {
    let (format, initial) = defaults("character");
    format!(
        "ADD FIELD {} OF {} AS character\n  FORMAT {}\n  INITIAL {}\n  ORDER {order}\n\n",
        quote(name),
        quote(table),
        quote(format),
        quote(initial)
    )
}

/// The text of a field with another data type, keeping what still fits.
#[must_use]
pub fn retyped_field(table: &str, view: &FieldView, data_type: &str) -> String {
    let (format, initial) = defaults(data_type);
    let mut text = format!(
        "ADD FIELD {} OF {} AS {data_type}\n  FORMAT {}\n  INITIAL {}\n",
        quote(&view.name),
        quote(table),
        quote(format),
        quote(initial)
    );
    let strings = [
        ("DESCRIPTION", &view.description),
        ("LABEL", &view.label),
        ("COLUMN-LABEL", &view.column_label),
        ("HELP", &view.help),
    ];
    for (keyword, value) in strings {
        if let Some(value) = value {
            writeln!(text, "  {keyword} {}", quote(value)).ok();
        }
    }
    if data_type == "decimal" {
        writeln!(text, "  DECIMALS {}", view.decimals.unwrap_or(2)).ok();
    }
    if let Some(extent) = view.extent.filter(|e| *e > 0) {
        writeln!(text, "  EXTENT {extent}").ok();
    }
    if let Some(order) = view.order {
        writeln!(text, "  ORDER {order}").ok();
    }
    if view.mandatory {
        text.push_str("  MANDATORY\n");
    }
    text.push('\n');
    text
}

/// The text of an index with the fields in the given order.
#[must_use]
pub fn index_text(table: &str, view: &IndexView) -> String {
    let mut text = format!("ADD INDEX {} ON {}\n", quote(&view.name), quote(table));
    if let Some(area) = &view.area {
        writeln!(text, "  AREA {}", quote(area)).ok();
    }
    let flags = [
        (view.unique, "UNIQUE"),
        (view.primary, "PRIMARY"),
        (view.word, "WORD"),
        (view.inactive, "INACTIVE"),
    ];
    for (on, keyword) in flags {
        if on {
            writeln!(text, "  {keyword}").ok();
        }
    }
    if let Some(description) = &view.description {
        writeln!(text, "  DESCRIPTION {}", quote(description)).ok();
    }
    for part in &view.fields {
        let direction = if part.ascending {
            "ASCENDING"
        } else {
            "DESCENDING"
        };
        let abbreviated = if part.abbreviated { " ABBREVIATED" } else { "" };
        writeln!(
            text,
            "  INDEX-FIELD {} {direction}{abbreviated}",
            quote(&part.name)
        )
        .ok();
    }
    text.push('\n');
    text
}

/// A name that is not in `taken`, from `base`, `base-2`, `base-3`…
#[must_use]
pub fn fresh_name<'a>(base: &str, taken: impl Iterator<Item = &'a str> + Clone) -> String {
    const TRIES_MAX: u32 = 10_000;
    let free = |name: &str| !taken.clone().any(|t| t.eq_ignore_ascii_case(name));
    if free(base) {
        return base.to_string();
    }
    for n in 2..TRIES_MAX {
        let name = format!("{base}-{n}");
        if free(&name) {
            return name;
        }
    }
    format!("{base}-{TRIES_MAX}")
}
