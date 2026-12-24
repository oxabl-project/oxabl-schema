//! Gives one object of the working copy back its state in the newest version.

use oxabl_common::FileId;
use oxabl_schema::{ObjectKind as DfKind, parse_df_tree};
use oxabl_schema_api::{
    ChangeKind, Edit, Event, Failure, FailureKind, ObjectChange, ObjectKind, ObjectName, Origin,
    RenameHint, Reply,
};

use oxabl_schema_image::{Image, ObjectKey};

use crate::edits::apply;
use crate::schema::{Answer, SchemaSide};

/// The most directives of one table that a discard reads.
const DIRECTIVES_MAX: usize = 100_000;

fn invalid(message: impl Into<String>) -> Failure {
    Failure::new(FailureKind::Invalid, message)
}

fn not_changed(object: &ObjectName) -> Failure {
    Failure::new(
        FailureKind::NotFound,
        format!("{} has no change to discard.", object.name),
    )
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl SchemaSide {
    pub fn discard_change(
        &mut self,
        object: &ObjectName,
        renames: &[RenameHint],
        events: &mut Vec<Event>,
    ) -> Answer {
        let work = self.work()?;
        let draft = work.draft.clone();
        let changes = oxabl_schema_migrate::changes(&work.head_image, &draft, renames);
        let image = match object.kind {
            ObjectKind::Table | ObjectKind::Sequence => {
                let top = (changes.objects.iter())
                    .find(|o| o.object.kind == object.kind && named(o, &object.name))
                    .ok_or_else(|| not_changed(object))?;
                let mut image = draft;
                for edit in &whole(top) {
                    image = apply(&image, edit)?;
                }
                image
            }
            ObjectKind::Field | ObjectKind::Index => {
                let table = object.table.as_deref().unwrap_or_default();
                let top = (changes.objects.iter())
                    .find(|o| o.object.kind == ObjectKind::Table && named(o, table))
                    .ok_or_else(|| not_changed(object))?;
                let member = (top.members.iter())
                    .find(|m| m.object.kind == object.kind && named(m, &object.name))
                    .ok_or_else(|| not_changed(object))?;
                discard_member(&draft, top, member)?
            }
        };
        self.replace_draft(image, Origin::Edit, events)?;
        Ok(Reply::Done)
    }
}

/// Whether the change is of the object of this name, new or old.
fn named(change: &ObjectChange, name: &str) -> bool {
    same(&change.object.name, name)
        || change
            .old_name
            .as_deref()
            .is_some_and(|old| same(old, name))
}

/// The edits that give a table or a sequence back as a whole.
fn whole(top: &ObjectChange) -> Vec<Edit> {
    let object = top.object.clone();
    match (top.kind, &top.old_df, &top.old_name) {
        (Some(ChangeKind::Added), _, _) => vec![Edit::Remove { object }],
        (Some(ChangeKind::Removed), Some(df), _) => vec![Edit::Add { df: df.clone() }],
        (Some(ChangeKind::Renamed), Some(df), Some(old)) => {
            let back = ObjectName {
                name: old.clone(),
                ..object.clone()
            };
            vec![
                Edit::Rename {
                    object,
                    new_name: old.clone(),
                },
                Edit::Replace {
                    object: back,
                    df: df.clone(),
                },
            ]
        }
        (_, Some(df), _) => vec![Edit::Replace {
            object,
            df: df.clone(),
        }],
        _ => Vec::new(),
    }
}

/// One directive of the text of a table: a field, an index or the table.
struct Block {
    kind: DfKind,
    name: String,
    text: String,
}

/// The directives of the text of a table, in order, with the table of each
/// field and index written as `table`.
fn blocks(text: &str, table: &str) -> Result<Vec<Block>, Failure> {
    let tree = parse_df_tree(text, FileId::new(1));
    let directives = tree.directives();
    if directives.len() > DIRECTIVES_MAX {
        return Err(invalid("The table is too large to discard a part of it."));
    }
    let mut out = Vec::with_capacity(directives.len());
    for directive in directives {
        let start = directive.span.start as usize;
        let end = directive.span.end as usize;
        let name = (directive.names.first())
            .map(|n| unquote(tree.token_text(*n)))
            .unwrap_or_default();
        let mut block = text[start..end].to_string();
        let owner = directive
            .names
            .get(1)
            .filter(|_| directive.object != DfKind::Table);
        if let Some(owner) = owner {
            let span = tree.tokens()[*owner as usize].span;
            let (at, to) = (span.start as usize - start, span.end as usize - start);
            block.replace_range(at..to, &quote(table));
        }
        out.push(Block {
            kind: directive.object,
            name,
            text: block,
        });
    }
    Ok(out)
}

fn unquote(text: &str) -> String {
    let inner = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(text);
    inner.replace("\"\"", "\"")
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn df_kind(kind: ObjectKind) -> DfKind {
    match kind {
        ObjectKind::Field => DfKind::Field,
        ObjectKind::Index => DfKind::Index,
        ObjectKind::Table => DfKind::Table,
        ObjectKind::Sequence => DfKind::Sequence,
    }
}

/// The working copy with one field or index of a table as it was.
///
/// A renamed member is first renamed back, so that the indexes that name a
/// field name it as they did.
fn discard_member(
    draft: &Image,
    top: &ObjectChange,
    member: &ObjectChange,
) -> Result<Image, Failure> {
    let (Some(old_text), Some(_)) = (&top.old_df, &top.new_df) else {
        return Err(invalid(
            "The table is new or removed as a whole. Discard the table instead.",
        ));
    };
    let mut image = draft.clone();
    let mut member = member.clone();
    if let (Some(ChangeKind::Renamed), Some(old)) = (member.kind, member.old_name.clone()) {
        let back = Edit::Rename {
            object: member.object.clone(),
            new_name: old.clone(),
        };
        image = apply(&image, &back)?;
        member.object.name = old;
        member.old_name = None;
        member.kind = Some(ChangeKind::Changed);
    }
    let table = &top.object.name;
    let new_text = (image.object(&ObjectKey::table(table)))
        .map(|o| o.text().to_string())
        .ok_or_else(|| not_changed(&top.object))?;
    let edit = member_edit(table, old_text, &new_text, &member)?;
    let image = apply(&image, &edit)?;
    check_indexes(&image, table)?;
    Ok(image)
}

/// Refuses a table whose index names a field that it does not have.
fn check_indexes(image: &Image, table: &str) -> Result<(), Failure> {
    let Some(found) = image.table(table) else {
        return Ok(());
    };
    for index in &found.indexes {
        for part in &index.fields {
            if found.get_field(&part.name).is_none() {
                return Err(invalid(format!(
                    "Index {} uses {}. Discard the index first.",
                    index.display_name, part.display_name
                )));
            }
        }
    }
    Ok(())
}

/// The edit that gives one field or index of a table its old text.
fn member_edit(
    table: &str,
    old_text: &str,
    new_text: &str,
    member: &ObjectChange,
) -> Result<Edit, Failure> {
    let old = blocks(old_text, table)?;
    let mut new = blocks(new_text, table)?;
    let kind = df_kind(member.object.kind);
    let new_name = &member.object.name;
    let old_name = member.old_name.as_ref().unwrap_or(new_name);
    let find = |list: &[Block], name: &str| {
        list.iter()
            .position(|b| b.kind == kind && same(&b.name, name))
    };
    let now = find(&new, new_name).filter(|_| member.kind != Some(ChangeKind::Removed));
    let was = find(&old, old_name).filter(|_| member.kind != Some(ChangeKind::Added));
    match (now, was) {
        (Some(at), Some(from)) => new[at] = clone_block(&old[from]),
        (Some(at), None) => {
            new.remove(at);
        }
        (None, Some(from)) => {
            let at = insert_at(&old, &new, from);
            new.insert(at, clone_block(&old[from]));
        }
        (None, None) => return Err(not_changed(&member.object)),
    }
    let df: String = new.iter().map(|b| format!("{}\n\n", b.text)).collect();
    Ok(Edit::Replace {
        object: ObjectName {
            kind: ObjectKind::Table,
            table: None,
            name: table.to_string(),
        },
        df,
    })
}

fn clone_block(block: &Block) -> Block {
    Block {
        kind: block.kind,
        name: block.name.clone(),
        text: block.text.clone(),
    }
}

/// Where a removed directive goes back: after the nearest one before it
/// that is still there, or first among its kind.
fn insert_at(old: &[Block], new: &[Block], from: usize) -> usize {
    let kind = old[from].kind;
    for before in old[..from].iter().rev() {
        let found = new
            .iter()
            .position(|b| b.kind == before.kind && same(&b.name, &before.name));
        if let Some(at) = found {
            return at + 1;
        }
    }
    let first = new.iter().position(|b| b.kind == kind);
    first.unwrap_or_else(|| {
        let table = new.iter().position(|b| b.kind == DfKind::Table);
        table.map_or(0, |at| at + 1)
    })
}
