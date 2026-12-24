use oxabl_schema::{AttrChange, AttrText, DfEdit, ObjectChange, ObjectRef};
use oxabl_schema_image::{Compared, Image};

/// The most moves of one plan.
const MOVES_MAX: usize = 10_000;

/// A table or an index that goes to another area. OpenEdge keeps the area
/// of an existing object when a `.df` names another one, so `proutil` moves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Move {
    pub table: String,
    pub index: Option<String>,
    /// A LOB field, whose area no `.df` and no `tablemove` changes.
    pub field: Option<String>,
    /// The area before, as the `.df` writes it, or `None` for no `AREA`.
    pub old: Option<String>,
    /// The area after, as the `.df` writes it.
    pub new: String,
}

fn area_change(changes: &[AttrChange]) -> Option<&AttrChange> {
    changes
        .iter()
        .find(|c| matches!(c.keyword.as_str(), "AREA" | "LOB-AREA") && c.new.is_some())
}

fn exists(change: &ObjectChange) -> bool {
    !matches!(change, ObjectChange::Added | ObjectChange::Removed)
}

/// The tables and indexes of `compared` that keep their name or are
/// renamed, and whose area changes.
pub(crate) fn moves(compared: &Compared) -> Vec<Move> {
    let mut out = Vec::new();
    for table in compared.diff.tables.iter().filter(|t| exists(&t.change)) {
        if let Some(change) = area_change(&table.attributes) {
            out.push(Move {
                table: table.name.clone(),
                index: None,
                field: None,
                old: change.old.clone(),
                new: change.new.clone().unwrap_or_default(),
            });
        }
        for field in table.fields.iter().filter(|f| exists(&f.change)) {
            if let Some(change) = area_change(&field.attributes) {
                out.push(Move {
                    table: table.name.clone(),
                    index: None,
                    field: Some(field.name.clone()),
                    old: change.old.clone(),
                    new: change.new.clone().unwrap_or_default(),
                });
            }
        }
        for index in table.indexes.iter().filter(|i| exists(&i.change)) {
            if let Some(change) = area_change(&index.attributes) {
                out.push(Move {
                    table: table.name.clone(),
                    index: Some(index.name.clone()),
                    field: None,
                    old: change.old.clone(),
                    new: change.new.clone().unwrap_or_default(),
                });
            }
        }
        if out.len() >= MOVES_MAX {
            break;
        }
    }
    out
}

/// `to` with the areas of `from` on the objects that move.
pub(crate) fn kept(to: &Image, moves: &[Move]) -> Option<Image> {
    if moves.is_empty() {
        return None;
    }
    let edits: Vec<DfEdit> = moves
        .iter()
        .map(|m| {
            let (object, keyword) = match (&m.index, &m.field) {
                (Some(index), _) => (ObjectRef::index(&m.table, index), "AREA"),
                (None, Some(field)) => (ObjectRef::field(&m.table, field), "LOB-AREA"),
                (None, None) => (ObjectRef::table(&m.table), "AREA"),
            };
            match &m.old {
                Some(old) => DfEdit::SetAttribute {
                    object,
                    attribute: AttrText {
                        keyword: keyword.to_string(),
                        value: Some(old.clone()),
                    },
                },
                None => DfEdit::RemoveAttribute {
                    object,
                    keyword: keyword.to_string(),
                },
            }
        })
        .collect();
    to.edit(&edits).ok()
}

/// A word of a `proutil` line: an area name in quotes when it has a space.
fn word(text: &str) -> String {
    let name = text.trim_matches('"');
    if name.contains(' ') {
        format!("\"{name}\"")
    } else {
        name.to_string()
    }
}

/// The `proutil` line that moves a table, or an index when `index` is set.
pub(crate) fn command(table: &str, index: Option<&str>, area: &str) -> String {
    match index {
        Some(index) => format!("proutil <db> -C idxmove {table}.{index} {}", word(area)),
        None => format!("proutil <db> -C tablemove {table} {}", word(area)),
    }
}
