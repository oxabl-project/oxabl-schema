use oxabl_schema::{Field, SchemaType, Sequence, Table, print_table};
use oxabl_schema_api::{Edit, Finding};

use crate::rule::{SQ001, table_object};
use crate::text::{list, squash};

const FEEDS_MAX: usize = 10_000;
const KEY_NAME_CHARS_MIN: usize = 4;

/// A sequence that likely gives the values of an integer key.
pub(crate) struct Feed<'a> {
    pub sequence: &'a Sequence,
    pub table: &'a Table,
    pub field: &'a Field,
}

/// Whether a sequence can pass the largest 32-bit integer.
pub(crate) fn passes_32_bits(sequence: &Sequence) -> bool {
    sequence.max_val.is_none_or(|max| max > i64::from(i32::MAX))
}

/// The single-field unique keys of type INTEGER that a sequence without a 32-bit limit likely feeds.
pub(crate) fn feeds<'a>(tables: &[&'a Table], sequences: &[&'a Sequence]) -> Vec<Feed<'a>> {
    let open: Vec<(&Sequence, String)> = sequences
        .iter()
        .filter(|sequence| passes_32_bits(sequence))
        .map(|sequence| (*sequence, squash(&sequence.display_name)))
        .collect();
    let mut feeds = Vec::new();
    if open.is_empty() {
        return feeds;
    }
    for table in tables {
        for field in key_fields(table) {
            let name = squash(&field.display_name);
            if name.len() < KEY_NAME_CHARS_MIN {
                continue;
            }
            let found = open.iter().find(|(_, sequence)| sequence.contains(&name));
            if let Some((sequence, _)) = found {
                feeds.push(Feed {
                    sequence,
                    table,
                    field,
                });
            }
            if feeds.len() == FEEDS_MAX {
                return feeds;
            }
        }
    }
    feeds
}

fn key_fields(table: &Table) -> impl Iterator<Item = &Field> {
    table
        .indexes
        .iter()
        .filter(|index| index.unique && !index.inactive && !index.word)
        .filter(|index| index.fields.len() == 1)
        .filter_map(|index| index.fields.first())
        .filter_map(|part| table.get_field(&part.name))
        .filter(|field| field.data_type == SchemaType::Integer && field.extent.is_none())
}

pub(crate) fn check_all(tables: &[&Table], sequences: &[&Sequence], out: &mut Vec<Finding>) {
    integer_key_runs_out(tables, sequences, out);
}

fn integer_key_runs_out(tables: &[&Table], sequences: &[&Sequence], out: &mut Vec<Finding>) {
    let feeds = feeds(tables, sequences);
    let mut at = 0;
    while at < feeds.len() {
        let table = feeds[at].table;
        let end = feeds[at..]
            .iter()
            .position(|feed| !std::ptr::eq(feed.table, table))
            .map_or(feeds.len(), |len| at + len);
        let group = &feeds[at..end];
        at = end;
        let names: Vec<String> = group
            .iter()
            .map(|feed| {
                format!(
                    "{} ({})",
                    feed.field.display_name, feed.sequence.display_name
                )
            })
            .collect();
        let note = format!("Fed by a sequence: {}.", list(&names));
        let object = Some(table_object(&table.display_name));
        let mut finding = SQ001.finding(object, Some(note));
        let fields: Vec<&Field> = group.iter().map(|feed| feed.field).collect();
        finding.fix = vec![Edit::Replace {
            object: table_object(&table.display_name),
            df: table_text_as_int64(table, &fields),
        }];
        out.push(finding);
    }
}

fn table_text_as_int64(table: &Table, fields: &[&Field]) -> String {
    let mut changed = table.clone();
    for field in &mut changed.fields {
        if fields.iter().any(|wanted| wanted.name == field.name) {
            field.data_type = SchemaType::Int64;
        }
    }
    print_table(&changed)
}
