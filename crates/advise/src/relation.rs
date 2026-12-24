use std::collections::HashMap;

use oxabl_schema::{EffectiveTable, Index, SchemaType, Table, of_join_fields};
use oxabl_schema_api::Relation;

use crate::text::squash;

/// The most relations that are returned.
pub const RELATIONS_MAX: usize = 10_000;

const SHARED_BY_MAX: usize = 256;
const COMMON_PREFIX_MIN: usize = 3;
const CONFIDENCE_MAX: u32 = 1_000;
const CONFIDENCE_MIN: u32 = 250;
const CROWD_FREE: usize = 10;
const CROWD_PENALTY: u32 = 25;

type Posting = Vec<(u32, u32)>;

struct Found {
    parent: u32,
    child: u32,
    fields: Vec<String>,
    confidence: u32,
}

pub(crate) fn relations(tables: &[&Table]) -> Vec<Relation> {
    let posting = posting_lists(tables);
    let mut found: Vec<Found> = Vec::new();
    for (parent_at, parent) in tables.iter().enumerate() {
        let Ok(parent_at) = u32::try_from(parent_at) else {
            break;
        };
        for index in parent.indexes.iter().filter(|index| is_key(index)) {
            found.extend(children_of(tables, &posting, parent_at, index));
        }
        if found.len() > RELATIONS_MAX * 2 {
            trim(&mut found);
        }
    }
    trim(&mut found);
    agree_with_of(tables, &mut found);
    found.retain(|relation| relation.confidence >= CONFIDENCE_MIN);
    found.sort_by(order);
    found
        .into_iter()
        .filter_map(|relation| {
            Some(Relation {
                parent: tables.get(relation.parent as usize)?.display_name.clone(),
                child: tables.get(relation.child as usize)?.display_name.clone(),
                fields: relation.fields,
                confidence: relation.confidence,
            })
        })
        .collect()
}

fn is_key(index: &Index) -> bool {
    index.unique && !index.inactive && !index.word && !index.fields.is_empty()
}

fn order(a: &Found, b: &Found) -> std::cmp::Ordering {
    b.confidence
        .cmp(&a.confidence)
        .then_with(|| a.parent.cmp(&b.parent))
        .then_with(|| a.child.cmp(&b.child))
        .then_with(|| a.fields.cmp(&b.fields))
}

fn trim(found: &mut Vec<Found>) {
    found.retain(|relation| relation.confidence >= CONFIDENCE_MIN);
    found.sort_by(order);
    found.dedup_by(|a, b| a.parent == b.parent && a.child == b.child && a.fields == b.fields);
    found.truncate(RELATIONS_MAX);
}

fn posting_lists<'t>(tables: &[&'t Table]) -> HashMap<&'t str, Posting> {
    let mut posting: HashMap<&str, Posting> = HashMap::new();
    for (table_at, table) in tables.iter().enumerate() {
        for (field_at, field) in table.fields.iter().enumerate() {
            let (Ok(table_at), Ok(field_at)) = (u32::try_from(table_at), u32::try_from(field_at))
            else {
                continue;
            };
            posting
                .entry(field.name.as_str())
                .or_default()
                .push((table_at, field_at));
        }
    }
    posting
}

fn same_kind(a: &SchemaType, b: &SchemaType) -> bool {
    let number = |kind: &SchemaType| matches!(kind, SchemaType::Integer | SchemaType::Int64);
    a == b || (number(a) && number(b))
}

fn children_of(
    tables: &[&Table],
    posting: &HashMap<&str, Posting>,
    parent_at: u32,
    index: &Index,
) -> Vec<Found> {
    let lists: Option<Vec<&Posting>> = index
        .fields
        .iter()
        .map(|part| posting.get(part.name.as_str()))
        .collect();
    let Some(lists) = lists else {
        return Vec::new();
    };
    let Some(rarest) = lists.iter().min_by_key(|list| list.len()) else {
        return Vec::new();
    };
    if rarest.len() > SHARED_BY_MAX {
        return Vec::new();
    }
    let Some(parent) = tables.get(parent_at as usize) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (child_at, _) in rarest.iter().filter(|(at, _)| *at != parent_at) {
        let Some(child) = tables.get(*child_at as usize) else {
            continue;
        };
        let has_all = lists
            .iter()
            .all(|list| list.binary_search_by_key(child_at, |(at, _)| *at).is_ok());
        if has_all && types_agree(parent, child, index) {
            found.push(Found {
                parent: parent_at,
                child: *child_at,
                fields: index
                    .fields
                    .iter()
                    .map(|p| p.display_name.clone())
                    .collect(),
                confidence: confidence(parent, child, index, rarest.len()),
            });
        }
    }
    found
}

fn types_agree(parent: &Table, child: &Table, index: &Index) -> bool {
    index.fields.iter().all(|part| {
        match (parent.get_field(&part.name), child.get_field(&part.name)) {
            (Some(a), Some(b)) => same_kind(&a.data_type, &b.data_type),
            _ => false,
        }
    })
}

fn confidence(parent: &Table, child: &Table, index: &Index, shared_by: usize) -> u32 {
    let parts = u32::try_from(index.fields.len().min(4)).unwrap_or(4);
    let mut score = 300 + 150 * (parts - 1);
    if child_indexed(child, index) {
        score += 150;
    }
    if names_alike(parent, index) {
        score += 100;
    }
    let crowd = u32::try_from(shared_by.saturating_sub(CROWD_FREE)).unwrap_or(u32::MAX);
    score
        .saturating_sub(crowd.saturating_mul(CROWD_PENALTY))
        .min(CONFIDENCE_MAX)
}

fn child_indexed(child: &Table, key: &Index) -> bool {
    child.indexes.iter().any(|index| {
        index.fields.len() >= key.fields.len()
            && key
                .fields
                .iter()
                .zip(&index.fields)
                .all(|(a, b)| a.name == b.name)
    })
}

fn names_alike(parent: &Table, key: &Index) -> bool {
    let table = squash(&parent.display_name);
    key.fields.first().is_some_and(|part| {
        let field = squash(&part.display_name);
        let common = table
            .chars()
            .zip(field.chars())
            .take_while(|(a, b)| a == b)
            .count();
        common >= COMMON_PREFIX_MIN
    })
}

fn agree_with_of(tables: &[&Table], found: &mut [Found]) {
    let mut effective: HashMap<u32, EffectiveTable> = HashMap::new();
    for relation in found.iter() {
        for at in [relation.parent, relation.child] {
            if let Some(table) = tables.get(at as usize) {
                effective
                    .entry(at)
                    .or_insert_with(|| EffectiveTable::from_schema(table));
            }
        }
    }
    for relation in found.iter_mut() {
        let (Some(parent), Some(child)) = (
            effective.get(&relation.parent),
            effective.get(&relation.child),
        ) else {
            continue;
        };
        let joined = of_join_fields(child, parent);
        let same = joined.is_some_and(|fields| {
            fields.len() == relation.fields.len()
                && fields
                    .iter()
                    .all(|f| relation.fields.iter().any(|r| r.eq_ignore_ascii_case(f)))
        });
        if same {
            relation.confidence = relation.confidence.saturating_add(100).min(CONFIDENCE_MAX);
        }
    }
}
