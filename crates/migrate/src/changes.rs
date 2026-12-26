use std::collections::BTreeSet;

use oxabl_schema::{
    AttrChange, AttrClass, Field, Index, ObjectChange as Change, RenameHints, Sequence, Table,
    TableDiff,
};
use oxabl_schema_api::{
    AttributeChange, ChangeKind, ObjectChange, ObjectKind, ObjectName, RenameHint, SchemaChanges,
};
use oxabl_schema_image::{Compared, Image, ObjectKey, not_stored_sentence};

use crate::hints::rename_hints;
use crate::names::fold;
use crate::width;

/// The most pairs of a removed and an added object that one search scores.
const PAIRS_MAX: usize = 100_000;
/// The lowest score, from 0 to 1000, of a likely rename.
const SCORE_MIN: u32 = 700;

pub(crate) fn changes(from: &Image, to: &Image, renames: &[RenameHint]) -> SchemaChanges {
    let compared = from.compare(to, &rename_hints(renames));
    let mut objects =
        Vec::with_capacity(compared.diff.tables.len() + compared.diff.sequences.len());
    for diff in &compared.diff.tables {
        let (kind, old_name) = kind_of(&diff.change);
        let old = old_name.as_deref().unwrap_or(&diff.name);
        let members = table_members(&compared, diff);
        let only_widths = members.is_empty() && diff.attributes.is_empty();
        if only_widths && matches!(diff.change, Change::Changed | Change::Same) {
            continue;
        }
        objects.push(ObjectChange {
            object: top(ObjectKind::Table, &diff.name),
            kind,
            old_name: old_name.clone(),
            attributes: attributes(&diff.attributes),
            members,
            old_df: text_of(from, &ObjectKey::table(old), diff.change != Change::Added),
            new_df: text_of(
                to,
                &ObjectKey::table(&diff.name),
                diff.change != Change::Removed,
            ),
        });
    }
    for diff in &compared.diff.sequences {
        let (kind, old_name) = kind_of(&diff.change);
        let old = old_name.as_deref().unwrap_or(&diff.name);
        objects.push(ObjectChange {
            object: top(ObjectKind::Sequence, &diff.name),
            kind,
            old_name: old_name.clone(),
            attributes: attributes(&diff.attributes),
            members: Vec::new(),
            old_df: text_of(
                from,
                &ObjectKey::sequence(old),
                diff.change != Change::Added,
            ),
            new_df: text_of(
                to,
                &ObjectKey::sequence(&diff.name),
                diff.change != Change::Removed,
            ),
        });
    }
    let likely = likely_renames(from, to)
        .into_iter()
        .filter(|hint| !renames.iter().any(|r| r.object == hint.object))
        .collect();
    SchemaChanges {
        objects,
        problems: compared.diff.hint_problems,
        likely_renames: likely,
        not_kept: None,
        not_stored: not_stored_sentence(&compared.not_stored),
    }
}

/// The changes of the fields and indexes of a table. A field whose only
/// change spells out the width that OpenEdge gives it is not changed.
fn table_members(compared: &Compared, diff: &TableDiff) -> Vec<ObjectChange> {
    let mut members = Vec::with_capacity(diff.fields.len() + diff.indexes.len());
    for field in &diff.fields {
        let (a, b) = width::pair(compared, diff, field);
        let kept: Vec<AttrChange> = (field.attributes.iter())
            .filter(|c| !width::same_width(c, a, b))
            .cloned()
            .collect();
        if kept.is_empty() && field.change == Change::Changed {
            continue;
        }
        let object = member(ObjectKind::Field, &diff.name, &field.name);
        members.push(leaf(object, &field.change, &kept));
    }
    for index in &diff.indexes {
        let object = member(ObjectKind::Index, &diff.name, &index.name);
        members.push(leaf(object, &index.change, &index.attributes));
    }
    members
}

fn kind_of(change: &Change) -> (Option<ChangeKind>, Option<String>) {
    match change {
        Change::Added => (Some(ChangeKind::Added), None),
        Change::Removed => (Some(ChangeKind::Removed), None),
        Change::Renamed { from } => (Some(ChangeKind::Renamed), Some(from.clone())),
        Change::Changed => (Some(ChangeKind::Changed), None),
        Change::Same => (None, None),
    }
}

fn top(kind: ObjectKind, name: &str) -> ObjectName {
    ObjectName {
        kind,
        table: None,
        name: name.to_string(),
    }
}

fn member(kind: ObjectKind, table: &str, name: &str) -> ObjectName {
    ObjectName {
        kind,
        table: Some(table.to_string()),
        name: name.to_string(),
    }
}

fn leaf(object: ObjectName, change: &Change, list: &[AttrChange]) -> ObjectChange {
    let (kind, old_name) = kind_of(change);
    ObjectChange {
        object,
        kind,
        old_name,
        attributes: attributes(list),
        members: Vec::new(),
        old_df: None,
        new_df: None,
    }
}

fn attributes(list: &[AttrChange]) -> Vec<AttributeChange> {
    list.iter()
        .map(|change| AttributeChange {
            keyword: change.keyword.clone(),
            old: change.old.clone(),
            new: change.new.clone(),
            physical: change.class == AttrClass::Physical,
        })
        .collect()
}

fn text_of(image: &Image, key: &ObjectKey, there: bool) -> Option<String> {
    let object = image.object(key).filter(|_| there)?;
    Some(object.text().to_string())
}

pub(crate) fn likely_renames(from: &Image, to: &Image) -> Vec<RenameHint> {
    let compared = from.compare(to, &RenameHints::default());
    let (a, b) = (&compared.from, &compared.to);
    let mut out = Vec::new();
    let mut removed = Vec::new();
    let mut added = Vec::new();
    for diff in &compared.diff.tables {
        match diff.change {
            Change::Removed => removed.extend(a.table(&diff.name)),
            Change::Added => added.extend(b.table(&diff.name)),
            _ => {
                if let (Some(old), Some(new)) = (a.table(&diff.name), b.table(&diff.name)) {
                    members(&mut out, old, new);
                }
            }
        }
    }
    for (old, new) in best(&removed, &added, table_score) {
        out.push(hint(
            top(ObjectKind::Table, &old.display_name),
            &new.display_name,
        ));
    }
    let gone: Vec<&Sequence> = (compared.diff.sequences.iter())
        .filter(|d| d.change == Change::Removed)
        .filter_map(|d| a.sequence(&d.name))
        .collect();
    let new: Vec<&Sequence> = (compared.diff.sequences.iter())
        .filter(|d| d.change == Change::Added)
        .filter_map(|d| b.sequence(&d.name))
        .collect();
    for (old, new) in best(&gone, &new, sequence_score) {
        out.push(hint(
            top(ObjectKind::Sequence, &old.display_name),
            &new.display_name,
        ));
    }
    out
}

fn members(out: &mut Vec<RenameHint>, old: &Table, new: &Table) {
    let table = &old.display_name;
    let gone: Vec<&Field> = (old.fields.iter())
        .filter(|f| new.get_field(&f.name).is_none())
        .collect();
    let added: Vec<&Field> = (new.fields.iter())
        .filter(|f| old.get_field(&f.name).is_none())
        .collect();
    for (a, b) in best(&gone, &added, field_score) {
        out.push(hint(
            member(ObjectKind::Field, table, &a.display_name),
            &b.display_name,
        ));
    }
    let gone: Vec<&Index> = (old.indexes.iter())
        .filter(|i| new.get_index(&i.name).is_none())
        .collect();
    let added: Vec<&Index> = (new.indexes.iter())
        .filter(|i| old.get_index(&i.name).is_none())
        .collect();
    for (a, b) in best(&gone, &added, index_score) {
        out.push(hint(
            member(ObjectKind::Index, table, &a.display_name),
            &b.display_name,
        ));
    }
}

fn hint(object: ObjectName, new_name: &str) -> RenameHint {
    RenameHint {
        object,
        new_name: new_name.to_string(),
    }
}

/// Pairs each removed object with the added object it is most like, best
/// pairs first.
fn best<'t, T>(gone: &[&'t T], added: &[&'t T], score: fn(&T, &T) -> u32) -> Vec<(&'t T, &'t T)> {
    if gone.len().saturating_mul(added.len()) > PAIRS_MAX {
        return Vec::new();
    }
    let mut scored = Vec::new();
    for (i, a) in gone.iter().enumerate() {
        for (j, b) in added.iter().enumerate() {
            let points = score(a, b);
            if points >= SCORE_MIN {
                scored.push((points, i, j));
            }
        }
    }
    scored.sort_by(|x, y| y.0.cmp(&x.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
    let (mut used_a, mut used_b) = (BTreeSet::new(), BTreeSet::new());
    let mut out = Vec::new();
    for (_, i, j) in scored {
        if used_a.contains(&i) || used_b.contains(&j) {
            continue;
        }
        used_a.insert(i);
        used_b.insert(j);
        out.push((gone[i], added[j]));
    }
    out
}

fn table_score(a: &Table, b: &Table) -> u32 {
    let shape = |t: &Table| -> BTreeSet<(String, String)> {
        (t.fields.iter())
            .map(|f| {
                (
                    f.name.as_str().to_string(),
                    crate::names::type_name(&f.data_type).to_string(),
                )
            })
            .collect()
    };
    let (x, y) = (shape(a), shape(b));
    let union = x.union(&y).count();
    if union == 0 {
        return 0;
    }
    let common = x.intersection(&y).count();
    u32::try_from(common * 1000 / union).unwrap_or(0)
}

fn field_score(a: &Field, b: &Field) -> u32 {
    if a.data_type != b.data_type || a.extent != b.extent {
        return 0;
    }
    let same = [
        a.format == b.format,
        a.label == b.label,
        a.initial == b.initial,
        a.description == b.description,
        a.help == b.help,
        a.mandatory == b.mandatory,
        a.case_sensitive == b.case_sensitive,
        a.decimals == b.decimals,
        a.column_label == b.column_label,
        a.valexp == b.valexp,
    ];
    let differ = same.iter().filter(|same| !**same).count();
    1000_u32.saturating_sub(
        u32::try_from(differ)
            .unwrap_or(u32::MAX)
            .saturating_mul(150),
    )
}

fn index_score(a: &Index, b: &Index) -> u32 {
    let parts = |i: &Index| -> Vec<(String, bool)> {
        (i.fields.iter())
            .map(|p| (fold(&p.display_name), p.ascending))
            .collect()
    };
    let same = a.unique == b.unique && a.word == b.word && parts(a) == parts(b);
    if same { 1000 } else { 0 }
}

fn sequence_score(a: &Sequence, b: &Sequence) -> u32 {
    let same = a.initial == b.initial
        && a.increment == b.increment
        && a.min_val == b.min_val
        && a.max_val == b.max_val
        && a.cycle_on_limit == b.cycle_on_limit;
    if same { 1000 } else { 0 }
}
