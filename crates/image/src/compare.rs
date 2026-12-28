use std::collections::{BTreeMap, BTreeSet};

use oxabl_schema::{NameHint, RenameHints, Schema, SchemaDiff, Table, diff};

use crate::{Image, ObjectKey, schema_of, stored};

/// The difference of two images, with the two schemas that it was made of.
///
/// The schemas hold only the objects that differ and those that a chain of renames names, as
/// a database stores them. A change that a database would not see is not in `diff`, and `to` has
/// the value of `from` there.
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
        changed.extend(passed_on(&hints.tables, ObjectKey::table, self, other));
        changed.extend(passed_on(
            &hints.sequences,
            ObjectKey::sequence,
            self,
            other,
        ));
        let from = self.schema_of_keys(&changed);
        let to = other.schema_of_keys(&changed);
        let not_stored = not_stored(&from, &to);
        let from = stored::stored_schema(from);
        let to = stored::stored_schema(to);
        let mut diff = diff(&from, &to, hints);
        let to = stored::settle(&mut diff, &from, to);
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

/// The names that hints pass on from one object of `from` to another of `to`, as a chain does. An
/// object that takes the name of an equal one is the same text under that name, and still not the
/// same object. A chain whose first name stays and whose last name was there is one that ran before.
/// Names in a ring never ran, as no `.df` file can do that, so the planner must hear of them.
fn passed_on(
    hints: &[NameHint],
    key: fn(&str) -> ObjectKey,
    from: &Image,
    to: &Image,
) -> Vec<ObjectKey> {
    let mut next = BTreeMap::new();
    let mut taken = BTreeSet::new();
    for hint in hints {
        let (old, new) = (key(&hint.old), key(&hint.new));
        let there = from.objects.contains_key(&old) && to.objects.contains_key(&new);
        if there && !next.contains_key(&old) && taken.insert(new.clone()) {
            next.insert(old, new);
        }
    }
    let mut found = Vec::new();
    let mut ring: BTreeSet<&ObjectKey> = next.keys().collect();
    // No two names lead to one, so a walk from a name that nothing leads to ends.
    for first in next.keys().filter(|old| !taken.contains(old)) {
        let chain: Vec<&ObjectKey> = std::iter::successors(Some(first), |name| next.get(name))
            .take(next.len() + 1)
            .collect();
        for name in &chain {
            ring.remove(name);
        }
        let last = chain.last().copied().unwrap_or(first);
        if !(to.objects.contains_key(first) && from.objects.contains_key(last)) {
            found.extend(chain.into_iter().cloned());
        }
    }
    found.extend(ring.into_iter().cloned());
    found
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
        let (gone, new) = (stored::dropped(field), stored::dropped(other));
        let mut keywords: Vec<&str> = (gone.iter().chain(&new))
            .filter(|dropped| !(gone.contains(dropped) && new.contains(dropped)))
            .map(|(keyword, _)| *keyword)
            .collect();
        keywords.sort_unstable();
        keywords.dedup();
        found.extend(keywords.into_iter().map(|keyword| NotStored {
            object: format!("{}.{}", old.display_name, field.display_name),
            keyword: keyword.to_ascii_uppercase(),
        }));
    }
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
