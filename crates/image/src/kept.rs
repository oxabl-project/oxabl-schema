use std::collections::{BTreeMap, BTreeSet};

use oxabl_schema::{Attribute, DfTree, Directive, ObjectKind, Verb, parse_df_tree};

use crate::{DF_BYTES_MAX, FILE, attribute, scan};

/// The most object names that one [`NotKept`] holds.
pub const NAMES_SHOWN_MAX: usize = 3;

/// An attribute that a load read in the text of a `.df` and did not keep, or an object of a kind
/// that it does not keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotKept {
    pub kind: ObjectKind,
    /// The attribute keyword in upper case, and empty for a whole object.
    pub keyword: String,
    /// How many objects of the kind have it.
    pub objects: usize,
    /// The first names of those objects, in the order of the text: `Customer` for a table,
    /// `Customer.Name` for a field or an index.
    pub names: Vec<String>,
}

type Key = (ObjectKind, String, String);

/// The attributes of `text` that `kept` does not hold, a delta or a whole schema alike.
///
/// An attribute is kept when the text of its object in `kept` has its keyword. The value that
/// a database holds when none is set, `"*"` for a `CAN-` attribute, is not counted.
pub(crate) fn not_kept(text: &str, kept: &str) -> Vec<NotKept> {
    if text.len() > DF_BYTES_MAX {
        return Vec::new();
    }
    if scan::all_held(text, kept) == Some(true) {
        return Vec::new();
    }
    listed(text, kept)
}

/// [`not_kept`] from a reading of the whole syntax tree of both texts.
pub(crate) fn listed(text: &str, kept: &str) -> Vec<NotKept> {
    let source = parse_df_tree(text, FILE);
    let after = keywords_of(&parse_df_tree(kept, FILE));
    let mut found: BTreeMap<(ObjectKind, String), Found> = BTreeMap::new();
    for directive in source.directives() {
        let Some((key, shown)) = object_of(&source, directive) else {
            if let Some((key, shown)) = constraint_of(&source, directive) {
                let whole = (key.0, String::new());
                found.entry(whole).or_default().add(&key, &shown);
            }
            continue;
        };
        let none = BTreeSet::new();
        let held = match key.0 {
            ObjectKind::Database => &none,
            _ => match after.get(&key) {
                Some(held) => held,
                None => continue,
            },
        };
        for attribute in &directive.attributes {
            let keyword = attribute.name(&source).to_ascii_uppercase();
            let is_word = keyword.starts_with(|c: char| c.is_ascii_alphabetic());
            if !is_word || held.contains(&keyword) || is_default(&keyword, attribute, &source) {
                continue;
            }
            found.entry((key.0, keyword)).or_default().add(&key, &shown);
        }
    }
    found
        .into_iter()
        .map(|((kind, keyword), found)| NotKept {
            kind,
            keyword,
            objects: found.keys.len(),
            names: found.names,
        })
        .collect()
}

#[derive(Default)]
struct Found {
    keys: BTreeSet<Key>,
    names: Vec<String>,
}

impl Found {
    fn add(&mut self, key: &Key, shown: &str) {
        if self.keys.insert(key.clone()) && self.names.len() < NAMES_SHOWN_MAX {
            self.names.push(shown.to_owned());
        }
    }
}

/// Whether the attribute says what an object has when it says nothing: the unknown value `?`,
/// or `"*"` for a `CAN-` attribute.
fn is_default(keyword: &str, attribute: &Attribute, tree: &DfTree) -> bool {
    let value = tree.attribute_text(attribute)[attribute.name(tree).len()..].trim();
    value == "?" || (keyword.starts_with("CAN-") && value == "\"*\"")
}

/// The keywords of each object of the `ADD` directives of a tree.
fn keywords_of(tree: &DfTree) -> BTreeMap<Key, BTreeSet<String>> {
    let mut map: BTreeMap<Key, BTreeSet<String>> = BTreeMap::new();
    for directive in tree.directives() {
        let Some((key, _)) = object_of(tree, directive) else {
            continue;
        };
        let words = map.entry(key).or_default();
        for attribute in &directive.attributes {
            words.insert(attribute.name(tree).to_ascii_uppercase());
        }
    }
    map
}

/// The key of the object that an `ADD` or `UPDATE` directive names, and its name for a person.
fn object_of(tree: &DfTree, directive: &Directive) -> Option<(Key, String)> {
    if !matches!(directive.verb, Verb::Add | Verb::Update) {
        return None;
    }
    let name = |position: usize| name_of(tree, directive, position);
    let (first, parent) = match directive.object {
        ObjectKind::Table | ObjectKind::Sequence => (name(0)?, None),
        ObjectKind::Field | ObjectKind::Index => (name(0)?, Some(name(1)?)),
        ObjectKind::Database => (name(0).unwrap_or_default(), None),
        _ => return None,
    };
    let owner = parent.clone().unwrap_or_default().to_ascii_lowercase();
    let shown = match &parent {
        Some(parent) => format!("{parent}.{first}"),
        None => first.clone(),
    };
    Some(((directive.object, owner, first.to_ascii_lowercase()), shown))
}

/// The key of the constraint that an `ADD` or `UPDATE` directive names, and its name for a person.
fn constraint_of(tree: &DfTree, directive: &Directive) -> Option<(Key, String)> {
    let written = matches!(directive.verb, Verb::Add | Verb::Update);
    if !written || directive.object != ObjectKind::Constraint {
        return None;
    }
    let shown = name_of(tree, directive, 0)?;
    let folded = shown.to_ascii_lowercase();
    Some(((directive.object, String::new(), folded), shown))
}

fn name_of(tree: &DfTree, directive: &Directive, position: usize) -> Option<String> {
    let index = *directive.names.get(position)?;
    Some(attribute::unquote(tree.token_text(index)))
}

fn plural(kind: ObjectKind, count: usize) -> &'static str {
    match (kind, count) {
        (ObjectKind::Table, 1) => "table",
        (ObjectKind::Table, _) => "tables",
        (ObjectKind::Field, 1) => "field",
        (ObjectKind::Field, _) => "fields",
        (ObjectKind::Index, 1) => "index",
        (ObjectKind::Index, _) => "indexes",
        (ObjectKind::Constraint, 1) => "constraint",
        (ObjectKind::Constraint, _) => "constraints",
        (ObjectKind::Sequence, 1) => "sequence",
        _ => "sequences",
    }
}

/// One plain sentence that says what a load did not keep, or `None` when it kept all.
#[must_use]
pub fn not_kept_sentence(list: &[NotKept]) -> Option<String> {
    if list.is_empty() {
        return None;
    }
    let parts: Vec<String> = list
        .iter()
        .map(|entry| {
            let more = entry.objects.saturating_sub(entry.names.len());
            let mut names = entry.names.join(", ");
            if more > 0 {
                names.push_str(&format!(" and {more} more"));
            }
            let objects = plural(entry.kind, entry.objects);
            match entry.kind {
                ObjectKind::Database => format!("{} of the database", entry.keyword),
                ObjectKind::Constraint => format!("{} {objects} ({names})", entry.objects),
                _ => format!("{} on {} {objects} ({names})", entry.keyword, entry.objects),
            }
        })
        .collect();
    Some(format!(
        "Not kept: {}. An export leaves them out.",
        parts.join(", ")
    ))
}
