//! The `.df` text of new objects and of attribute values.

use std::fmt::Write as _;

use oxabl_schema_api::{IndexView, ObjectKind, ObjectName};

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

/// The most fields that one paste adds.
pub const PASTE_FIELDS_MAX: usize = 500;

/// The `ADD FIELD` text of rows pasted from a spreadsheet: name, then
/// optionally type, format and label, split by tabs. A name in `taken` gets a
/// number.
///
/// # Errors
///
/// A sentence that names the first row that is not a field.
pub fn pasted_fields(
    table: &str,
    text: &str,
    first_order: u32,
    taken: &[String],
) -> Result<Vec<String>, String> {
    let rows: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    if rows.len() > PASTE_FIELDS_MAX {
        return Err(format!(
            "Paste at most {PASTE_FIELDS_MAX} fields at a time."
        ));
    }
    let mut fields = Vec::with_capacity(rows.len());
    let mut names: Vec<String> = taken.to_vec();
    let mut order = first_order;
    for (at, row) in rows.iter().enumerate() {
        let cells: Vec<&str> = row.split('\t').map(str::trim).collect();
        let name = cells.first().copied().unwrap_or_default();
        let valid = !name.is_empty() && !name.contains(char::is_whitespace);
        let data_type = cells
            .get(1)
            .copied()
            .filter(|t| !t.is_empty())
            .unwrap_or("character");
        let data_type = data_type.to_ascii_lowercase();
        if !valid || !TYPES.contains(&data_type.as_str()) {
            return Err(format!(
                "Row {} is not a field: give a name, then a type such as character.",
                at + 1
            ));
        }
        let name = fresh_name(name, names.iter().map(String::as_str));
        let (format, initial) = defaults(&data_type);
        let format = cells
            .get(2)
            .copied()
            .filter(|f| !f.is_empty())
            .unwrap_or(format);
        let mut text = format!(
            "ADD FIELD {} OF {} AS {data_type}\n  FORMAT {}\n  INITIAL {}\n",
            quote(&name),
            quote(table),
            quote(format),
            quote(initial)
        );
        names.push(name);
        if let Some(label) = cells.get(3).copied().filter(|l| !l.is_empty()) {
            writeln!(text, "  LABEL {}", quote(label)).ok();
        }
        writeln!(text, "  ORDER {order}\n").ok();
        order = order.saturating_add(10);
        fields.push(text);
    }
    Ok(fields)
}

/// The `.df` text of a table under another name, with its fields and indexes.
#[must_use]
pub fn renamed_table(df: &str, from: &str, to: &str) -> String {
    let old = quote(from);
    let new = quote(to);
    let mut text = String::with_capacity(df.len() + 64);
    for line in df.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let replaced = if trimmed.starts_with("ADD TABLE ") {
            line.replacen(&format!("ADD TABLE {old}"), &format!("ADD TABLE {new}"), 1)
        } else if trimmed.starts_with("ADD FIELD ") {
            line.replacen(&format!(" OF {old}"), &format!(" OF {new}"), 1)
        } else if trimmed.starts_with("ADD INDEX ") {
            line.replacen(&format!(" ON {old}"), &format!(" ON {new}"), 1)
        } else if trimmed.starts_with("DUMP-NAME ") {
            format!("  DUMP-NAME {}\n", quote(&to.to_lowercase()))
        } else {
            line.to_string()
        };
        text.push_str(&replaced);
    }
    text
}

/// The table as an ABL temp-table, for a program that holds its rows.
#[must_use]
pub fn temp_table(view: &oxabl_schema_api::TableView) -> String {
    let name: String = view
        .name
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let mut text = format!("DEFINE TEMP-TABLE tt{name} NO-UNDO\n");
    for field in &view.fields {
        write!(
            text,
            "  FIELD {} AS {}",
            field.name,
            field.data_type.to_uppercase()
        )
        .ok();
        if let Some(extent) = field.extent.filter(|e| *e > 0) {
            write!(text, " EXTENT {extent}").ok();
        }
        if let Some(format) = &field.format {
            write!(text, " FORMAT {}", quote(format)).ok();
        }
        if let Some(label) = &field.label {
            write!(text, " LABEL {}", quote(label)).ok();
        }
        text.push('\n');
    }
    for index in view.indexes.iter().filter(|i| !i.word) {
        write!(text, "  INDEX {}", index.name).ok();
        if index.primary {
            text.push_str(" IS PRIMARY");
            if index.unique {
                text.push_str(" UNIQUE");
            }
        } else if index.unique {
            text.push_str(" IS UNIQUE");
        }
        for part in &index.fields {
            write!(text, " {}", part.name).ok();
            if !part.ascending {
                text.push_str(" DESCENDING");
            }
        }
        text.push('\n');
    }
    text.push_str("  .\n");
    text
}
