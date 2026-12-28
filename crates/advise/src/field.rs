use std::collections::BTreeMap;

use oxabl_schema::{Field, SchemaType, Table, parse_display_format};
use oxabl_schema_api::{AttributeEdit, Edit, Finding};

use crate::rule::{
    FD001, FD002, FD003, FD004, FD005, FD006, FD007, FD008, FD009, FD010, FD011, FD012, FD013,
    FD014, field_object, table_object,
};
use crate::text::{DATE, NUMBER_TYPE, TEXT, list, name_bits, noun};

const FIELDS_MAX: usize = 1_000;
const FIELDS_SQL_MAX: usize = 500;
const NAME_BYTES_MAX: usize = 32;
const WORD_INDEX_WIDTH_MIN: u32 = 60;
const WORD_INDEXES_PER_TABLE_MAX: usize = 8;
const DEFAULT_FORMAT: &str = "x(8)";

pub(crate) fn check(table: &Table, out: &mut Vec<Finding>) {
    too_many(table, out);
    mandatory_unknown(table, out);
    trigger_without_crc(table, out);
    no_width(table, out);
    width_cut(table, out);
    large_object_settings(table, out);
    text_as_data(table, out);
    word_index_missing(table, out);
}

pub(crate) fn check_all(tables: &[&Table], out: &mut Vec<Finding>) {
    no_labels(tables, out);
    no_field_descriptions(tables, out);
    no_table_descriptions(tables, out);
    no_dump_names(tables, out);
    dump_name_twice(tables, out);
}

fn character_width(field: &Field) -> Option<u32> {
    if field.data_type != SchemaType::Character {
        return None;
    }
    let format = field.format.as_deref()?;
    simple_width(format).or_else(|| {
        parse_display_format(format, &field.data_type)
            .ok()
            .map(|format| format.width)
    })
}

/// The width of a format that is `x(N)`.
fn simple_width(format: &str) -> Option<u32> {
    let digits = format
        .strip_prefix(['x', 'X'])?
        .strip_prefix('(')?
        .strip_suffix(')')?;
    if digits.is_empty() || digits.len() > 5 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|width| *width > 0)
}

fn too_many(table: &Table, out: &mut Vec<Finding>) {
    let count = table.fields.len();
    let object = Some(table_object(&table.display_name));
    if count > FIELDS_MAX {
        out.push(FD001.finding(object, Some(format!("It has {count}."))));
    } else if count > FIELDS_SQL_MAX {
        out.push(FD002.finding(object, Some(format!("It has {count}."))));
    }
}

fn mandatory_unknown(table: &Table, out: &mut Vec<Finding>) {
    for field in &table.fields {
        if field.mandatory && field.initial_is_unknown() {
            let object = field_object(&table.display_name, &field.display_name);
            out.push(FD003.finding(Some(object), None));
        }
    }
}

fn trigger_without_crc(table: &Table, out: &mut Vec<Finding>) {
    let table_triggers = table.triggers.iter();
    let field_triggers = table.fields.iter().flat_map(|field| field.triggers());
    let count = table_triggers
        .chain(field_triggers)
        .filter(|trigger| trigger.crc.is_none())
        .count();
    if count > 0 {
        let note = format!("{} without one.", noun(count, "trigger", "triggers"));
        out.push(FD004.finding(Some(table_object(&table.display_name)), Some(note)));
    }
}

fn no_width(table: &Table, out: &mut Vec<Finding>) {
    let names: Vec<String> = table
        .fields
        .iter()
        .filter(|field| field.data_type == SchemaType::Character)
        .filter(|field| match field.format.as_deref() {
            None => true,
            Some(format) => {
                character_width(field).is_none()
                    || (format.eq_ignore_ascii_case(DEFAULT_FORMAT) && field.max_width.is_none())
            }
        })
        .map(|field| field.display_name.clone())
        .collect();
    if !names.is_empty() {
        let note = format!("Default width: {}.", list(&names));
        out.push(FD005.finding(Some(table_object(&table.display_name)), Some(note)));
    }
}

fn width_cut(table: &Table, out: &mut Vec<Finding>) {
    let mut names = Vec::new();
    let mut edits = Vec::new();
    for field in &table.fields {
        let (Some(width), Some(max)) = (character_width(field), field.max_width) else {
            continue;
        };
        let Some(wanted) = width.checked_mul(2).filter(|_| max < width) else {
            continue;
        };
        names.push(field.display_name.clone());
        edits.push(Edit::Set {
            object: field_object(&table.display_name, &field.display_name),
            attribute: AttributeEdit {
                keyword: "MAX-WIDTH".to_string(),
                value: Some(wanted.to_string()),
            },
        });
    }
    if !names.is_empty() {
        let note = format!("May cut values: {}.", list(&names));
        let mut finding = FD006.finding(Some(table_object(&table.display_name)), Some(note));
        finding.fix = edits;
        out.push(finding);
    }
}

/// The settings of a `BLOB` or a `CLOB` that a field of another type has, by keyword.
fn large_object_keywords(field: &Field) -> Vec<&'static str> {
    let Some(details) = field.details.as_deref() else {
        return Vec::new();
    };
    if matches!(field.data_type, SchemaType::Blob | SchemaType::Clob) {
        return Vec::new();
    }
    let set = [
        ("LOB-AREA", details.lob_area.is_some()),
        ("LOB-BYTES", details.lob_bytes.is_some()),
        ("LOB-SIZE", details.lob_size.is_some()),
    ];
    (set.into_iter())
        .filter_map(|(keyword, is_set)| is_set.then_some(keyword))
        .collect()
}

fn large_object_settings(table: &Table, out: &mut Vec<Finding>) {
    let mut names = Vec::new();
    let mut edits = Vec::new();
    for field in &table.fields {
        let keywords = large_object_keywords(field);
        if keywords.is_empty() {
            continue;
        }
        let bytes = field.details.as_ref().and_then(|details| details.lob_bytes);
        names.push(match bytes {
            Some(bytes) => format!("{} with a width of {bytes}", field.display_name),
            None => field.display_name.clone(),
        });
        edits.extend(keywords.into_iter().map(|keyword| Edit::Unset {
            object: field_object(&table.display_name, &field.display_name),
            keyword: keyword.to_string(),
        }));
    }
    if !names.is_empty() {
        let note = format!("Not a BLOB or CLOB: {}.", list(&names));
        let mut finding = FD014.finding(Some(table_object(&table.display_name)), Some(note));
        finding.fix = edits;
        out.push(finding);
    }
}

fn count_note(count: usize, total: usize, what: &str) -> String {
    format!("{count} of {total} {what}.")
}

fn no_labels(tables: &[&Table], out: &mut Vec<Finding>) {
    let total: usize = tables.iter().map(|table| table.fields.len()).sum();
    let count: usize = tables
        .iter()
        .map(|table| table.fields.iter().filter(|f| f.label.is_none()).count())
        .sum();
    if count > 0 {
        let note = count_note(count, total, "fields have none");
        out.push(FD007.finding(None, Some(note)));
    }
}

fn no_field_descriptions(tables: &[&Table], out: &mut Vec<Finding>) {
    let total: usize = tables.iter().map(|table| table.fields.len()).sum();
    let count: usize = tables
        .iter()
        .map(|table| {
            table
                .fields
                .iter()
                .filter(|f| f.description.is_none())
                .count()
        })
        .sum();
    if count > 0 {
        let note = count_note(count, total, "fields have none");
        out.push(FD008.finding(None, Some(note)));
    }
}

fn no_table_descriptions(tables: &[&Table], out: &mut Vec<Finding>) {
    let count = tables.iter().filter(|t| t.description.is_none()).count();
    if count > 0 {
        let note = count_note(count, tables.len(), "tables have none");
        out.push(FD009.finding(None, Some(note)));
    }
}

fn no_dump_names(tables: &[&Table], out: &mut Vec<Finding>) {
    let count = tables.iter().filter(|t| t.dump_name.is_none()).count();
    if count > 0 {
        let note = count_note(count, tables.len(), "tables have none");
        out.push(FD010.finding(None, Some(note)));
    }
}

fn dump_name_twice(tables: &[&Table], out: &mut Vec<Finding>) {
    let mut by_name: BTreeMap<String, Vec<&Table>> = BTreeMap::new();
    for table in tables {
        if let Some(name) = &table.dump_name {
            // The database takes two names that differ in case, but Windows has one file for both.
            by_name
                .entry(name.to_ascii_lowercase())
                .or_default()
                .push(table);
        }
    }
    for (name, users) in by_name.iter().filter(|(_, users)| users.len() > 1) {
        let names: Vec<String> = users.iter().map(|t| t.display_name.clone()).collect();
        let note = format!("{name} is used by {}.", list(&names));
        let object = users.first().map(|table| table_object(&table.display_name));
        out.push(FD011.finding(object, Some(note)));
    }
}

fn has_bits(field: &Field, wanted: u32) -> bool {
    field.data_type == SchemaType::Character && name_bits(&field.display_name) & wanted != 0
}

fn text_as_data(table: &Table, out: &mut Vec<Finding>) {
    let names: Vec<String> = table
        .fields
        .iter()
        .filter(|field| has_bits(field, DATE | NUMBER_TYPE))
        .map(|field| field.display_name.clone())
        .collect();
    if !names.is_empty() {
        let note = format!("Names suggest dates or numbers: {}.", list(&names));
        out.push(FD012.finding(Some(table_object(&table.display_name)), Some(note)));
    }
}

fn word_index_missing(table: &Table, out: &mut Vec<Finding>) {
    let in_word_index = |field: &Field| {
        table
            .indexes
            .iter()
            .filter(|index| index.word)
            .any(|index| index.fields.iter().any(|part| part.name == field.name))
    };
    let fields: Vec<&Field> = table
        .fields
        .iter()
        .filter(|field| character_width(field).is_some_and(|w| w >= WORD_INDEX_WIDTH_MIN))
        .filter(|field| has_bits(field, TEXT) && !in_word_index(field))
        .take(WORD_INDEXES_PER_TABLE_MAX)
        .collect();
    if fields.is_empty() {
        return;
    }
    let names: Vec<String> = fields
        .iter()
        .map(|field| field.display_name.clone())
        .collect();
    let note = format!("May be searched: {}.", list(&names));
    let mut finding = FD013.finding(Some(table_object(&table.display_name)), Some(note));
    let df = word_index_text(table, &fields);
    if !df.is_empty() {
        finding.fix = vec![Edit::Add { df }];
    }
    out.push(finding);
}

fn word_index_text(table: &Table, fields: &[&Field]) -> String {
    let area = table
        .indexes
        .iter()
        .find(|index| index.primary)
        .or_else(|| table.indexes.first())
        .and_then(|index| index.area.clone())
        .or_else(|| table.area.clone());
    let mut taken: Vec<String> = table
        .indexes
        .iter()
        .map(|index| index.display_name.to_ascii_lowercase())
        .collect();
    let mut text = String::new();
    for field in fields {
        let Some(name) = free_index_name(&field.display_name, &taken) else {
            continue;
        };
        taken.push(name.to_ascii_lowercase());
        text.push_str(&format!(
            "ADD INDEX \"{name}\" ON \"{}\" \n",
            table.display_name
        ));
        if let Some(area) = &area {
            text.push_str(&format!("  AREA \"{area}\"\n"));
        }
        text.push_str("  WORD\n");
        text.push_str(&format!(
            "  INDEX-FIELD \"{}\" ASCENDING \n\n",
            field.display_name
        ));
    }
    text
}

fn free_index_name(field: &str, taken: &[String]) -> Option<String> {
    let suffix = if field.contains('-') { "-word" } else { "Word" };
    (0..10).find_map(|attempt| {
        let tail = if attempt == 0 {
            String::new()
        } else {
            attempt.to_string()
        };
        let name = format!("{field}{suffix}{tail}");
        let free = !taken.contains(&name.to_ascii_lowercase());
        (free && name.len() <= NAME_BYTES_MAX).then_some(name)
    })
}
