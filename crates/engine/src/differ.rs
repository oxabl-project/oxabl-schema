//! Where the schema of a database is not the one of a version.

use oxabl_schema_api::{AttributeChange, ChangeKind, ObjectChange};
use oxabl_schema_image::Image;

/// The most objects, and the most attributes of each, that one message names.
const OBJECTS_MAX: usize = 5;
const ATTRIBUTES_MAX: usize = 3;
/// The most characters of a value that one message shows.
const VALUE_CHARS_MAX: usize = 40;

/// One place where a database is not at a version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Difference {
    /// `Customer` for a table, `Customer.Name` for a field or an index.
    name: String,
    what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum What {
    /// The object is not in the database.
    Missing,
    /// The object is only in the database.
    Extra,
    /// The attribute, with the value of the database as the old one.
    Attribute(AttributeChange),
}

/// Whether a database sets the attribute itself: the place of a field in a
/// record, and the order, the SQL width or the storage that a `.df` file leaves out.
fn assigned(attribute: &AttributeChange) -> bool {
    match attribute.keyword.as_str() {
        "POSITION" => true,
        "MAX-WIDTH" | "ORDER" => attribute.new.is_none(),
        _ => attribute.physical && attribute.new.is_none(),
    }
}

fn add(change: &ObjectChange, out: &mut Vec<Difference>) {
    let name = match &change.object.table {
        Some(table) => format!("{table}.{}", change.object.name),
        None => change.object.name.clone(),
    };
    let whole = match change.kind {
        Some(ChangeKind::Added) => Some(What::Missing),
        Some(ChangeKind::Removed) => Some(What::Extra),
        _ => None,
    };
    if let Some(what) = whole {
        out.push(Difference { name, what });
        return;
    }
    let attributes = change.attributes.iter().filter(|a| !assigned(a));
    out.extend(attributes.map(|attribute| Difference {
        name: name.clone(),
        what: What::Attribute(attribute.clone()),
    }));
}

/// Where the schema of a database is not `wanted`, other than in what the database fills in.
pub(crate) fn differences(found: &Image, wanted: &Image) -> Vec<Difference> {
    let changes = oxabl_schema_migrate::changes(found, wanted, &[]);
    let mut out = Vec::new();
    for change in &changes.objects {
        add(change, &mut out);
        change
            .members
            .iter()
            .for_each(|member| add(member, &mut out));
    }
    out
}

/// `Ok` when the schema of a database has no difference from `wanted`.
pub(crate) fn differ(found: &Image, wanted: &Image) -> Result<(), String> {
    let list = differences(found, wanted);
    if list.is_empty() {
        return Ok(());
    }
    Err(sentence(&list))
}

/// [`differ`] for a database that had the differences `before` from the start. An attribute
/// that still has them, with the same two values, is no fault of what ran since: it is in the
/// note that comes back.
pub(crate) fn differ_since(
    found: &Image,
    wanted: &Image,
    before: &[Difference],
) -> Result<Option<String>, String> {
    let is_old = |one: &Difference| matches!(one.what, What::Attribute(_)) && before.contains(one);
    let (old, new): (Vec<_>, Vec<_>) = differences(found, wanted).into_iter().partition(is_old);
    if !new.is_empty() {
        return Err(sentence(&new));
    }
    if old.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!(
        "{} They differed before the migration too, and it does not change them.",
        sentence(&old)
    )))
}

/// The note of a load that a database did not store as it was written.
pub(crate) fn note_before(before: &[Difference]) -> Option<String> {
    if before.is_empty() {
        return None;
    }
    Some(format!(
        "OpenEdge did not store all of the old version as the version has it. {} Apply compares \
         them too: commit an import from the database to make them equal.",
        sentence(before)
    ))
}

fn sentence(list: &[Difference]) -> String {
    let objects: Vec<&[Difference]> = list.chunk_by(|a, b| a.name == b.name).collect();
    let mut shown: Vec<String> = objects
        .iter()
        .take(OBJECTS_MAX)
        .map(|o| object(o))
        .collect();
    if objects.len() > OBJECTS_MAX {
        shown.push(format!("and {} more", objects.len() - OBJECTS_MAX));
    }
    format!("These differ: {}.", shown.join(", "))
}

/// One object with its differences, as `Item.Name (LABEL is "A" in the database and "B" in the
/// version)`.
fn object(list: &[Difference]) -> String {
    let mut parts: Vec<String> = (list.iter().take(ATTRIBUTES_MAX))
        .map(|one| match &one.what {
            What::Missing => "not in the database".to_string(),
            What::Extra => "only in the database".to_string(),
            What::Attribute(change) => format!(
                "{} is {} in the database and {} in the version",
                change.keyword,
                value(change.old.as_deref()),
                value(change.new.as_deref())
            ),
        })
        .collect();
    if list.len() > ATTRIBUTES_MAX {
        parts.push(format!("{} more", list.len() - ATTRIBUTES_MAX));
    }
    let name = list.first().map_or("", |one| one.name.as_str());
    format!("{name} ({})", parts.join(", "))
}

fn value(text: Option<&str>) -> String {
    let Some(text) = text else {
        return "not set".to_string();
    };
    let flat = text.replace(['\n', '\r'], " ");
    if flat.chars().count() <= VALUE_CHARS_MAX {
        return flat;
    }
    let start: String = flat.chars().take(VALUE_CHARS_MAX).collect();
    format!("{start}...")
}
