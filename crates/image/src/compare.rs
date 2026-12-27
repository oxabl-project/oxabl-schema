use std::collections::BTreeSet;

use oxabl_schema::{Field, RenameHints, Schema, SchemaDiff, Table, diff};

use crate::{Image, ObjectKey, schema_of};

/// The difference of two images, with the two schemas that it was made of.
///
/// The schemas hold only the objects that differ and those that a rename names.
#[derive(Debug, Clone)]
pub struct Compared {
    pub from: Schema,
    pub to: Schema,
    pub diff: SchemaDiff,
    /// Changes of attributes that a `.df` holds and a database does not store, which `diff`
    /// leaves out.
    pub not_stored: Vec<NotStored>,
}

/// An attribute of a table or a field that differs and that a database does not store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotStored {
    /// `Customer` for a table, `Customer.Name` for a field.
    pub object: String,
    /// The attribute keyword in upper case.
    pub keyword: String,
}

/// The most changes that [`not_stored_sentence`] names.
const NAMES_MAX: usize = 5;

/// The keys of the extras of a field that a database does not store, folded.
const FIELD_KEYWORDS: [&str; 2] = ["can-read", "can-write"];

impl Image {
    /// The objects that are not equal in `other`, in the order of keys.
    #[must_use]
    pub fn changed_keys(&self, other: &Image) -> Vec<ObjectKey> {
        let keys: BTreeSet<&ObjectKey> = self.objects.keys().chain(other.objects.keys()).collect();
        keys.into_iter()
            .filter(|key| {
                let from = self.objects.get(*key).map(|object| object.digest());
                let to = other.objects.get(*key).map(|object| object.digest());
                from != to
            })
            .cloned()
            .collect()
    }

    /// The changes that turn this image into `other`.
    #[must_use]
    pub fn compare(&self, other: &Image, hints: &RenameHints) -> Compared {
        let mut changed: BTreeSet<ObjectKey> = self.changed_keys(other).into_iter().collect();
        changed.extend(renamed_keys(hints));
        let from = self.schema_of_keys(&changed);
        let to = other.schema_of_keys(&changed);
        let diff = diff(&from, &to, hints);
        let not_stored = not_stored(&from, &to);
        Compared {
            from,
            to,
            diff,
            not_stored,
        }
    }

    fn schema_of_keys(&self, keys: &BTreeSet<ObjectKey>) -> Schema {
        schema_of(
            keys.iter()
                .filter_map(|key| self.objects.get(key))
                .map(|object| object.text()),
        )
    }
}

/// The objects that the hints name on both sides. One that takes the name of an equal object is
/// the same text under that name, and still not the same object.
fn renamed_keys(hints: &RenameHints) -> impl Iterator<Item = ObjectKey> {
    let tables = (hints.tables.iter())
        .flat_map(|hint| [&hint.old, &hint.new])
        .map(|name| ObjectKey::table(name));
    let sequences = (hints.sequences.iter())
        .flat_map(|hint| [&hint.old, &hint.new])
        .map(|name| ObjectKey::sequence(name));
    tables.chain(sequences)
}

fn not_stored(from: &Schema, to: &Schema) -> Vec<NotStored> {
    let mut found = Vec::new();
    for (_, old) in from.tables() {
        let Some(new) = to.table(&old.name) else {
            continue;
        };
        if old.category != new.category {
            found.push(NotStored {
                object: old.display_name.clone(),
                keyword: "CATEGORY".to_owned(),
            });
        }
        fields_not_stored(old, new, &mut found);
    }
    found
}

fn fields_not_stored(old: &Table, new: &Table, found: &mut Vec<NotStored>) {
    for field in &old.fields {
        let Some(other) = new
            .fields
            .iter()
            .find(|other| other.display_name.eq_ignore_ascii_case(&field.display_name))
        else {
            continue;
        };
        for keyword in FIELD_KEYWORDS {
            if extra(field, keyword) != extra(other, keyword) {
                found.push(NotStored {
                    object: format!("{}.{}", old.display_name, field.display_name),
                    keyword: keyword.to_ascii_uppercase(),
                });
            }
        }
    }
}

fn extra(field: &Field, keyword: &str) -> Vec<String> {
    (field.extras.iter())
        .filter(|(key, _)| &**key == keyword)
        .map(|(_, value)| value.clone())
        .collect()
}

/// One plain sentence that says which changes a database would not keep, or `None` when there
/// are none.
#[must_use]
pub fn not_stored_sentence(list: &[NotStored]) -> Option<String> {
    if list.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = (list.iter().take(NAMES_MAX))
        .map(|change| format!("{} of {}", change.keyword, change.object))
        .collect();
    if list.len() > NAMES_MAX {
        parts.push(format!("{} more", list.len() - NAMES_MAX));
    }
    Some(format!("A database does not store: {}.", parts.join(", ")))
}
