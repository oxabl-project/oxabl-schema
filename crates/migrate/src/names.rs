use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use oxabl_schema::{ObjectChange, SchemaType, Table};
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

/// A name that OpenEdge allows, so that it can go into a program. The
/// generators take no other name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Name<'n>(&'n str);

impl<'n> Name<'n> {
    pub fn new(name: &'n str) -> Option<Name<'n>> {
        is_object_name(name).then_some(Name(name))
    }

    pub fn text(self) -> &'n str {
        self.0
    }
}

impl fmt::Display for Name<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// The name of an object before a change that names it `name` after.
fn name_before<'n>(change: &'n ObjectChange, name: &'n str) -> &'n str {
    match change {
        ObjectChange::Renamed { from } => from,
        _ => name,
    }
}

/// The most names of a ring that a blocker shows.
const RING_NAMES_MAX: usize = 3;

/// A blocker for each ring of tables or sequences that trade names. The sections would lose such a
/// rename when the objects are equal but for their names.
pub(crate) fn traded(compared: &Compared) -> Vec<String> {
    let tables = compared.diff.tables.iter().map(|d| (&d.change, &d.name));
    let sequences = (compared.diff.sequences.iter()).map(|d| (&d.change, &d.name));
    let mut out = rings("tables", tables);
    out.extend(rings("sequences", sequences));
    out
}

fn rings<'n>(
    kind: &str,
    changes: impl Iterator<Item = (&'n ObjectChange, &'n String)>,
) -> Vec<String> {
    let mut next: BTreeMap<String, &str> = changes
        .filter_map(|(change, name)| match change {
            ObjectChange::Renamed { from } => Some((from.to_ascii_lowercase(), name.as_str())),
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    // Each step takes one entry away. A walk that comes back to its start is a ring.
    while let Some((first, mut name)) = next.pop_first() {
        let mut names = vec![name];
        while let Some(after) = next.remove(&name.to_ascii_lowercase()) {
            name = after;
            names.push(name);
        }
        if name.eq_ignore_ascii_case(&first) {
            names.truncate(RING_NAMES_MAX);
            out.push(format!(
                "The {kind} {} trade names, and no .df file can do that. Give one of them another name first.",
                names.join(" and ")
            ));
        }
    }
    out.truncate(BAD_NAMES_MAX);
    out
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

/// A blocker for each name of either side that a script or a step of the plan
/// would name and that OpenEdge does not allow, so that no such name reaches code.
pub(crate) fn bad_names(compared: &Compared) -> Vec<String> {
    let mut names: Vec<&str> = Vec::new();
    for table in &compared.diff.tables {
        let before = name_before(&table.change, &table.name);
        names.extend([before, table.name.as_str()]);
        names.extend((compared.from.table(before).into_iter()).flat_map(table_names));
        names.extend((compared.to.table(&table.name).into_iter()).flat_map(table_names));
    }
    for sequence in &compared.diff.sequences {
        names.extend([
            name_before(&sequence.change, &sequence.name),
            sequence.name.as_str(),
        ]);
    }
    let bad: BTreeSet<&str> = (names.into_iter())
        .filter(|name| !is_object_name(name))
        .collect();
    bad.into_iter()
        .take(BAD_NAMES_MAX)
        .map(|name| format!("OpenEdge does not allow the name {name:?}"))
        .collect()
}
