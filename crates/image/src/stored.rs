//! What a database stores of a `.df`, as OpenEdge 12.8 loads and dumps it.
//!
//! A load leaves out what an object cannot have, turns some values into others and fills in what
//! the text does not say. After one load and one dump a text stays as it is, so two schemas are
//! the same to a database when they are the same here.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use oxabl_schema::{
    AttrChange, Field, FieldDetails, FieldDiff, Index, ObjectChange, Schema, SchemaDiff,
    SchemaType, Table, TableDiff, parse_display_format, print_sequence, print_table,
};

use crate::{Image, Object, ObjectKey, schema_of};

/// The `LOB-BYTES` of a large object field that sets none.
const LOB_BYTES_DEFAULT: &str = "104857600";
const AREA_DEFAULT: &str = "\"Schema Area\"";
/// The extras of a field that a database never stores, folded.
const EXTRAS_NEVER: [&str; 2] = ["can-read", "can-write"];
const SQL_WIDTH: &str = "sql-width";
const LENGTH: &str = "length";

pub(crate) fn is_lob(field: &Field) -> bool {
    matches!(field.data_type, SchemaType::Blob | SchemaType::Clob)
}

/// The attributes that a field sets and a database does not store, with their values.
pub(crate) fn dropped(field: &Field) -> Vec<(&'static str, String)> {
    let mut found = Vec::new();
    for keyword in EXTRAS_NEVER {
        found.extend(extra(field, keyword).map(|value| (keyword, value.to_owned())));
    }
    if field.data_type != SchemaType::Character {
        found.extend(extra(field, LENGTH).map(|value| (LENGTH, value.to_owned())));
    }
    if field.data_type != SchemaType::Decimal {
        found.extend(field.decimals.map(|value| ("decimals", value.to_string())));
    }
    if let Some(details) = field.details.as_deref().filter(|_| !is_lob(field)) {
        found.extend(details.lob_area.clone().map(|value| ("lob-area", value)));
        found.extend(details.lob_size.clone().map(|value| ("lob-size", value)));
    }
    found
}

fn extra<'f>(field: &'f Field, keyword: &'f str) -> impl Iterator<Item = &'f str> {
    (field.extras.iter())
        .filter(move |(key, _)| &**key == keyword)
        .map(|(_, value)| value.as_str())
}

/// Whether the text is the unknown value. The loader reads a bare `?` as this text too.
fn is_unknown(text: &str) -> bool {
    text == "?" || text == "\"?\""
}

fn clear_if(text: &mut Option<String>, none: fn(&str) -> bool) -> bool {
    let clears = text.as_deref().is_some_and(none);
    if clears {
        *text = None;
    }
    clears
}

/// Clears the texts of a table that are the unknown value, and says whether there was one.
/// OpenEdge reads `LABEL ?` as no label, so an export must not write a label of one `?`.
fn clear_unknown(table: &mut Table) -> bool {
    let mut cleared = false;
    for field in &mut table.fields {
        let texts = [
            &mut field.format,
            &mut field.label,
            &mut field.column_label,
            &mut field.description,
            &mut field.help,
            &mut field.valexp,
            &mut field.valmsg,
        ];
        for text in texts {
            cleared |= clear_if(text, is_unknown);
        }
        let before = field.extras.len();
        (field.extras).retain(|(key, value)| &**key != "view-as" || !is_unknown(value));
        cleared |= field.extras.len() != before;
    }
    cleared
}

/// The text of a table with no text that is the unknown value.
pub(crate) fn print_known(table: &Table) -> String {
    let text = print_table(table);
    if !text.contains(" \"?\"") {
        return text;
    }
    let mut table = table.clone();
    match clear_unknown(&mut table) {
        true => print_table(&table),
        false => text,
    }
}

/// The table as a database stores it.
fn stored_table(table: &Table) -> Table {
    let mut table = table.clone();
    clear_unknown(&mut table);
    for text in [&mut table.label, &mut table.valexp, &mut table.valmsg] {
        clear_if(text, str::is_empty);
    }
    clear_if(&mut table.description, is_blank);
    table.fields.iter_mut().for_each(store_field);
    table.indexes.iter_mut().for_each(store_index);
    table
}

fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

fn store_index(index: &mut Index) {
    clear_if(&mut index.description, is_blank);
    for part in &mut index.fields {
        part.ascending |= part.unsorted;
        part.unsorted = false;
    }
}

fn store_field(field: &mut Field) {
    for text in [&mut field.help, &mut field.valexp, &mut field.valmsg] {
        clear_if(text, str::is_empty);
    }
    clear_if(&mut field.description, is_blank);
    field.extent = field.extent.filter(|extent| *extent > 0);
    if field.initial.as_deref() == Some("") {
        field.initial = initial_default(&field.data_type).map(str::to_owned);
    }
    if field.data_type != SchemaType::Decimal {
        field.decimals = None;
    }
    let has_length = field.data_type == SchemaType::Character;
    store_width(field);
    field.extras.retain(|(key, _)| {
        !EXTRAS_NEVER.contains(&&**key) && &**key != SQL_WIDTH && (has_length || &**key != LENGTH)
    });
    let lob = is_lob(field);
    if let Some(details) = field.details.as_deref_mut() {
        store_details(details, lob);
    }
}

fn store_details(details: &mut FieldDetails, lob: bool) {
    let texts = [
        &mut details.label_sa,
        &mut details.column_label_sa,
        &mut details.format_sa,
        &mut details.initial_sa,
        &mut details.help_sa,
        &mut details.valmsg_sa,
    ];
    for text in texts {
        clear_if(text, str::is_empty);
    }
    if !lob {
        details.lob_area = None;
        details.lob_size = None;
    }
}

/// `LOB-BYTES` and `MAX-WIDTH` set one value of the database, and a `.df` that the app writes
/// has `LOB-BYTES` last. A large object keeps it as the first, any other field as the second.
fn store_width(field: &mut Field) {
    let width = field.stored_max_width();
    let bytes = field.details.as_ref().and_then(|details| details.lob_bytes);
    if is_lob(field) {
        field.max_width = None;
        if let (None, Some(width)) = (bytes, width) {
            let details = field.details.get_or_insert_default();
            details.lob_bytes = Some(u64::from(width));
        }
        return;
    }
    let width = bytes
        .map(|bytes| u32::try_from(bytes).unwrap_or(u32::MAX))
        .or(width);
    field.max_width = width.filter(|width| *width > 0);
    if let Some(details) = field.details.as_deref_mut() {
        details.lob_bytes = None;
    }
}

impl Image {
    /// This image and `other` as a database stores them, where the two differ. Objects that are
    /// equal stay as they are.
    #[must_use]
    pub fn as_stored(&self, other: &Image) -> (Image, Image) {
        let (mut from, mut to) = (self.clone(), other.clone());
        for key in self.changed_keys(other) {
            for image in [&mut from, &mut to] {
                let object = image.objects.get(&key).and_then(|o| stored_object(&key, o));
                if let Some(object) = object {
                    image.objects.insert(key.clone(), Arc::new(object));
                }
            }
        }
        (from, to)
    }
}

/// The object as a database stores it, or `None` when it is stored as it is.
fn stored_object(key: &ObjectKey, object: &Object) -> Option<Object> {
    if !key.is_table() {
        return None;
    }
    let schema = schema_of(std::iter::once(object.text()));
    let text = print_table(&stored_table(schema.table(key.name())?));
    (text != object.text()).then(|| Object::new(key.clone(), text))
}

/// `schema` as a database stores it.
pub(crate) fn stored_schema(schema: Schema) -> Schema {
    let tables: Vec<(&Table, Table)> = (schema.tables())
        .map(|(_, table)| (table, stored_table(table)))
        .collect();
    if tables.iter().all(|(table, stored)| *table == stored) {
        return schema;
    }
    let sequences = schema.sequences().map(print_sequence);
    let texts: Vec<String> = sequences
        .chain(tables.iter().map(|(_, stored)| print_table(stored)))
        .collect();
    schema_of(texts.iter().map(String::as_str))
}

/// The `INITIAL` that OpenEdge gives a field that sets none or an empty one.
fn initial_default(data_type: &SchemaType) -> Option<&'static str> {
    Some(match data_type {
        SchemaType::Character | SchemaType::Raw => "",
        SchemaType::Integer | SchemaType::Int64 | SchemaType::Decimal => "0",
        SchemaType::Logical => "no",
        SchemaType::Date
        | SchemaType::Datetime
        | SchemaType::DatetimeTz
        | SchemaType::Recid
        | SchemaType::Blob
        | SchemaType::Clob => "?",
        _ => return None,
    })
}

/// The `FORMAT` that OpenEdge gives a field that sets none.
fn format_default(data_type: &SchemaType) -> Option<&'static str> {
    Some(match data_type {
        SchemaType::Character | SchemaType::Raw => "x(8)",
        SchemaType::Integer | SchemaType::Int64 => "->,>>>,>>9",
        SchemaType::Decimal => "->>,>>9.99",
        SchemaType::Logical => "yes/no",
        SchemaType::Date => "99/99/99",
        SchemaType::Datetime => "99/99/9999 HH:MM:SS.SSS",
        SchemaType::DatetimeTz => "99/99/9999 HH:MM:SS.SSS+HH:MM",
        SchemaType::Recid => ">>>>>>9",
        _ => return None,
    })
}

/// The `MAX-WIDTH` that OpenEdge 12.8 gives a field whose `.df` sets none.
/// `None` for a type that has no width, such as `BLOB`.
#[must_use]
pub fn default_max_width(field: &Field) -> Option<u32> {
    let text = || {
        let format = field.format.as_deref();
        let format = format.or_else(|| format_default(&field.data_type))?;
        let format = parse_display_format(format, &field.data_type).ok()?;
        Some(format.width.saturating_mul(2))
    };
    let Some(extent) = field.extent.filter(|extent| *extent > 0) else {
        return Some(match field.data_type {
            SchemaType::Character | SchemaType::Raw => text()?,
            SchemaType::Date | SchemaType::Integer => 4,
            SchemaType::Int64 | SchemaType::Datetime | SchemaType::Recid => 8,
            SchemaType::Logical => 1,
            SchemaType::Decimal => 15 + field.decimals.unwrap_or(0),
            SchemaType::DatetimeTz => 12,
            _ => return None,
        });
    };
    let element = match field.data_type {
        SchemaType::Datetime => 10,
        SchemaType::DatetimeTz => 14,
        _ => {
            format_default(&field.data_type)?;
            text()?.saturating_add(2)
        }
    };
    Some(element.saturating_mul(extent))
}

/// The value, as a `.df` writes it, that a database fills in for an attribute that is not set.
fn filled_in(keyword: &str, field: &Field) -> Option<Cow<'static, str>> {
    let quoted = |text: &str| Cow::Owned(format!("\"{text}\""));
    match keyword {
        "FORMAT" => format_default(&field.data_type).map(quoted),
        "INITIAL" => initial_default(&field.data_type).map(|value| match value {
            "?" => Cow::Borrowed("?"),
            _ => quoted(value),
        }),
        "MAX-WIDTH" => default_max_width(field).map(|width| Cow::Owned(width.to_string())),
        "LOB-BYTES" if is_lob(field) => Some(Cow::Borrowed(LOB_BYTES_DEFAULT)),
        _ => None,
    }
}

/// Whether the two sides of a change have one value in a database: one side leaves out what
/// OpenEdge fills in, or the value is one that OpenEdge sets itself.
fn same_in_database(change: &AttrChange, from: &Field, to: &Field) -> bool {
    if change.keyword == "CLOB-TYPE" {
        let pages = |field: &Field| {
            let details = field.details.as_deref()?;
            Some((
                details.clob_codepage.clone(),
                details.clob_collation.clone(),
            ))
        };
        return pages(from) == pages(to);
    }
    if change.keyword == "POSITION" {
        return change.old.is_none() || change.new.is_none();
    }
    let value = |set: &Option<String>, field: &Field| match set {
        Some(value) => Some(Cow::Owned(value.clone())),
        None => filled_in(&change.keyword, field),
    };
    let old = value(&change.old, from);
    old.is_some() && old == value(&change.new, to)
}

/// Takes the changes that a database would not see out of `diff`, and the objects that have
/// no other change. Gives `to` with the values of `from` in their place, so that the two
/// schemas differ in just what `diff` says.
pub(crate) fn settle(diff: &mut SchemaDiff, from: &Schema, to: Schema) -> Schema {
    let mut tables = BTreeMap::new();
    for table in &mut diff.tables {
        let old = from.table(old_name(&table.change, &table.name));
        if let (Some(old), Some(new)) = (old, to.table(&table.name)) {
            if let Some(settled) = settle_table(table, old, new) {
                tables.insert(settled.name.clone(), settled);
            }
        }
    }
    (diff.tables).retain(|table| {
        let own = !matches!(table.change, ObjectChange::Same);
        own || !table.fields.is_empty() || !table.indexes.is_empty()
    });
    let mut sequences = BTreeMap::new();
    for sequence in &mut diff.sequences {
        let attributes = &mut sequence.attributes;
        if take(attributes, |change| one_side_is(change, "INITIAL", "0")).is_empty() {
            continue;
        }
        let old = from.sequence(old_name(&sequence.change, &sequence.name));
        if let (Some(old), Some(new)) = (old, to.sequence(&sequence.name)) {
            let mut settled = new.clone();
            settled.initial = old.initial;
            sequences.insert(settled.name.clone(), settled);
        }
    }
    (diff.sequences).retain(|s| s.change != ObjectChange::Changed || !s.attributes.is_empty());
    if tables.is_empty() && sequences.is_empty() {
        return to;
    }
    let texts: Vec<String> = (to.sequences())
        .map(|sequence| print_sequence(sequences.get(&sequence.name).unwrap_or(sequence)))
        .chain((to.tables()).map(|(_, t)| print_table(tables.get(&t.name).unwrap_or(t))))
        .collect();
    schema_of(texts.iter().map(String::as_str))
}

/// The name of an object in the first schema.
fn old_name<'n>(change: &'n ObjectChange, name: &'n str) -> &'n str {
    match change {
        ObjectChange::Renamed { from } => from,
        _ => name,
    }
}

/// Removes the changes that `gone` picks, and gives them.
fn take(list: &mut Vec<AttrChange>, gone: impl Fn(&AttrChange) -> bool) -> Vec<AttrChange> {
    let (taken, kept) = std::mem::take(list).into_iter().partition(gone);
    *list = kept;
    taken
}

/// Settles the changes of one table, and gives the new table with the values of the old one
/// in their place, or `None` when there are none.
fn settle_table(diff: &mut TableDiff, old: &Table, new: &Table) -> Option<Table> {
    let mut settled = new.clone();
    let area = |change: &AttrChange| one_side_is(change, "AREA", AREA_DEFAULT);
    let mut any = false;
    if !take(&mut diff.attributes, area).is_empty() {
        settled.area.clone_from(&old.area);
        any = true;
    }
    if diff.attributes.is_empty() && diff.change == ObjectChange::Changed {
        diff.change = ObjectChange::Same;
    }
    for index in &mut diff.indexes {
        if take(&mut index.attributes, area).is_empty() {
            continue;
        }
        let named = |name: &str, i: &Index| i.display_name.eq_ignore_ascii_case(name);
        let before = old_name(&index.change, &index.name);
        let from = old.indexes.iter().find(|i| named(before, i));
        let to = (settled.indexes.iter_mut()).find(|i| named(&index.name, i));
        if let (Some(from), Some(to)) = (from, to) {
            to.area.clone_from(&from.area);
            any = true;
        }
    }
    (diff.indexes).retain(|i| i.change != ObjectChange::Changed || !i.attributes.is_empty());
    for field in &mut diff.fields {
        let from = old.field(old_name(&field.change, &field.name));
        let to = (settled.fields.iter_mut())
            .find(|to| to.display_name.eq_ignore_ascii_case(&field.name));
        if let (Some(from), Some(to)) = (from, to) {
            any |= settle_field(field, from, to);
        }
    }
    (diff.fields).retain(|f| f.change != ObjectChange::Changed || !f.attributes.is_empty());
    any.then_some(settled)
}

fn settle_field(diff: &mut FieldDiff, from: &Field, to: &mut Field) -> bool {
    let same = take(&mut diff.attributes, |change| {
        same_in_database(change, from, to)
    });
    for change in &same {
        match change.keyword.as_str() {
            "FORMAT" => to.format.clone_from(&from.format),
            "INITIAL" => to.initial.clone_from(&from.initial),
            "MAX-WIDTH" => to.max_width = from.max_width,
            "POSITION" => to.position = from.position,
            _ => {
                let old = from.details.as_deref().cloned().unwrap_or_default();
                let details = to.details.get_or_insert_default();
                match change.keyword.as_str() {
                    "LOB-BYTES" => details.lob_bytes = old.lob_bytes,
                    _ => details.clob_type = old.clob_type,
                }
            }
        }
    }
    !same.is_empty()
}

/// Whether one side of the change sets nothing and the other the value that OpenEdge fills in.
fn one_side_is(change: &AttrChange, keyword: &str, value: &str) -> bool {
    change.keyword == keyword
        && match (&change.old, &change.new) {
            (None, Some(set)) | (Some(set), None) => set == value,
            _ => false,
        }
}
