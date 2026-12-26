//! A small database in memory: a schema and the rows of its tables.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use oxabl_common::{FileId, Severity};
use oxabl_schema::{
    Field, Index, LineEnd, PrintOptions, SCHEMA0020, Schema, SchemaLoader, SchemaType, Table,
    print_schema,
};

use crate::storage;
use crate::wire::decode;

/// The most records of the fake.
pub const RECORDS_MAX: usize = 1_000_000;
const TEXT_CHARS_MAX: usize = 1_000;
const MESSAGES_MAX: usize = 20;

pub struct Record {
    pub id: u64,
    /// By column name in lower case. `None` is the unknown value.
    pub values: BTreeMap<String, Option<String>>,
}

#[derive(Debug, Clone, Default)]
pub struct Counts {
    pub reads: u64,
    pub creates: u64,
}

pub struct Database {
    pub name: String,
    pub schema: Schema,
    pub records: BTreeMap<String, Vec<Record>>,
    next_id: u64,
    loads: u32,
    pub commits: u64,
    pub counts: BTreeMap<String, Counts>,
    pub started: Instant,
    /// Whether a page with filters and no order is read by the index of a
    /// filtered field, as the runtime does, and not by the primary index.
    pub index_by_filter: bool,
}

/// One column: a field, or one element of an array field.
pub struct Column {
    pub name: String,
    pub data_type: SchemaType,
}

pub fn columns(table: &Table) -> Vec<Column> {
    let mut columns = Vec::with_capacity(table.fields.len());
    for field in &table.fields {
        match field.extent {
            Some(extent) if extent > 0 => {
                for element in 1..=extent {
                    columns.push(Column {
                        name: format!("{}[{element}]", field.display_name),
                        data_type: field.data_type.clone(),
                    });
                }
            }
            _ => columns.push(Column {
                name: field.display_name.clone(),
                data_type: field.data_type.clone(),
            }),
        }
    }
    columns
}

/// The text of a column as the agent sends it.
pub fn cell(column: &Column, stored: Option<&String>) -> Option<String> {
    let text = stored?;
    match column.data_type {
        SchemaType::Character | SchemaType::Longchar => {
            Some(text.chars().take(TEXT_CHARS_MAX).collect())
        }
        SchemaType::Blob => Some(format!("{} bytes", text.len())),
        SchemaType::Clob => Some(format!("{} characters", text.chars().count())),
        _ => Some(text.clone()),
    }
}

fn initial(field: &Field) -> Option<String> {
    let text = field.initial.as_deref()?.trim_matches('"');
    if text == "?" || matches!(field.data_type, SchemaType::Blob | SchemaType::Clob) {
        return None;
    }
    Some(text.to_string())
}

pub fn compare(data_type: &SchemaType, left: Option<&String>, right: Option<&String>) -> Ordering {
    let numeric = matches!(
        data_type,
        SchemaType::Integer | SchemaType::Int64 | SchemaType::Decimal | SchemaType::Recid
    );
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(left), Some(right)) if numeric => {
            let left: f64 = left.parse().unwrap_or(0.0);
            let right: f64 = right.parse().unwrap_or(0.0);
            left.total_cmp(&right)
        }
        (Some(left), Some(right)) => left.to_lowercase().cmp(&right.to_lowercase()),
    }
}

/// The rows of `table` in the order of `index`.
pub fn ordered<'r>(table: &Table, index: Option<&Index>, records: &'r [Record]) -> Vec<&'r Record> {
    let mut sorted: Vec<&Record> = records.iter().collect();
    let keys: Vec<(String, SchemaType)> = index
        .map(|index| {
            index
                .fields
                .iter()
                .filter_map(|key| {
                    let field = table.field(&key.display_name)?;
                    Some((field.display_name.to_lowercase(), field.data_type.clone()))
                })
                .collect()
        })
        .unwrap_or_default();
    sorted.sort_by(|left, right| {
        keys.iter()
            .map(|(name, data_type)| {
                compare(
                    data_type,
                    left.values.get(name).and_then(Option::as_ref),
                    right.values.get(name).and_then(Option::as_ref),
                )
            })
            .find(|order| order.is_ne())
            .unwrap_or_else(|| left.id.cmp(&right.id))
    });
    sorted
}

impl Database {
    pub fn new(name: &str, schema: Schema) -> Database {
        Database {
            name: name.to_string(),
            schema,
            records: BTreeMap::new(),
            next_id: 1,
            loads: 0,
            commits: 0,
            counts: BTreeMap::new(),
            started: Instant::now(),
            index_by_filter: false,
        }
    }

    pub fn from_df(name: &str, text: &str) -> Database {
        let schema = SchemaLoader::load_file_after(text, FileId::new(1), Schema::empty()).folded;
        Database::new(name, schema)
    }

    pub fn table(&self, name: &str) -> Option<&Table> {
        let table = self.schema.table(name)?;
        (!table.display_name.starts_with('_')).then_some(table)
    }

    pub fn user_tables(&self) -> Vec<&Table> {
        let mut tables: Vec<&Table> = self
            .schema
            .tables()
            .filter(|(id, table)| !id.is_builtin() && !table.display_name.starts_with('_'))
            .map(|(_, table)| table)
            .collect();
        tables.sort_by_key(|table| table.display_name.to_lowercase());
        tables
    }

    /// Adds a row from `field=value` words; a word with no `=` is unknown.
    pub fn insert(&mut self, table: &str, words: &[&str]) -> Result<(), String> {
        let found = self
            .table(table)
            .ok_or_else(|| format!("There is no table {table}."))?;
        let key = found.display_name.to_lowercase();
        let mut values = BTreeMap::new();
        for field in &found.fields {
            for column in columns_of(field) {
                values.insert(column.to_lowercase(), initial(field));
            }
        }
        for word in words {
            let (name, value) = match word.split_once('=') {
                Some((name, value)) => (name, Some(decode(value))),
                None => (*word, None),
            };
            let name = name.to_lowercase();
            if !values.contains_key(&name) {
                return Err(format!("There is no field {name} in {table}."));
            }
            values.insert(name, value);
        }
        if self.records.values().map(Vec::len).sum::<usize>() >= RECORDS_MAX {
            return Err("The fake database is full.".into());
        }
        let id = self.next_id;
        self.next_id += 1;
        self.records
            .entry(key.clone())
            .or_default()
            .push(Record { id, values });
        self.counts.entry(key).or_default().creates += 1;
        Ok(())
    }

    /// Reads rows from text: a table name and `field=value` words, separated by tabs.
    pub fn insert_text(&mut self, text: &str) -> Result<(), String> {
        for line in text
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        {
            let mut words = line.split('\t');
            let table = words.next().unwrap_or_default();
            let words: Vec<&str> = words.collect();
            self.insert(table, &words)?;
        }
        Ok(())
    }

    pub fn dump(&self) -> String {
        print_schema(
            &self.schema,
            &PrintOptions {
                codepage: Some("UTF-8".into()),
                line_end: LineEnd::Lf,
            },
        )
    }

    /// Applies a `.df` text; new fields of old rows get their initial value.
    pub fn load(&mut self, text: &str) -> Result<(), String> {
        self.loads += 1;
        let file = FileId::new(self.loads.saturating_add(1));
        let read = SchemaLoader::load_file_after(text, file, self.schema.clone());
        let mut problems: Vec<String> = read
            .diagnostics
            .iter()
            .filter(|diagnostic| {
                diagnostic.severity == Severity::Error || diagnostic.code.0 == SCHEMA0020
            })
            .map(|diagnostic| diagnostic.message.clone())
            .collect();
        problems.extend(
            read.skipped.iter().map(|skipped| {
                format!("The load does not know this {} directive.", skipped.keyword)
            }),
        );
        if !problems.is_empty() {
            problems.truncate(MESSAGES_MAX);
            return Err(problems.join("\n"));
        }
        let before = storage::areas(&self.schema);
        self.schema = read.folded;
        self.keep_areas(&before);
        self.rename_rows(text);
        self.fill_new_fields();
        self.commits += 1;
        Ok(())
    }

    /// OpenEdge keeps the area of an existing table or index when a `.df`
    /// names another one.
    fn keep_areas(&mut self, before: &[(String, Option<String>)]) {
        let now = storage::areas(&self.schema);
        let changed: Vec<&(String, Option<String>)> = before
            .iter()
            .filter(|(header, old)| {
                now.iter()
                    .any(|(other, area)| other.eq_ignore_ascii_case(header) && area != old)
            })
            .collect();
        if changed.is_empty() {
            return;
        }
        let mut text = self.dump();
        for (header, old) in changed {
            let word = old.as_deref().map(storage::area_word);
            text = storage::edit_block(&text, header, "AREA", word.as_deref());
        }
        self.schema = storage::schema_of(&text);
    }

    /// Builds an inactive index, as `proutil idxactivate` does.
    pub fn activate(&mut self, table: &str, index: &str) -> Result<(), String> {
        let found = self
            .table(table)
            .ok_or_else(|| format!("There is no table {table}."))?;
        let target = found
            .indexes
            .iter()
            .find(|i| i.display_name.eq_ignore_ascii_case(index))
            .ok_or_else(|| format!("There is no index {index} of {table}."))?;
        if !target.inactive {
            return Ok(());
        }
        let header = storage::index_header(&found.display_name, &target.display_name);
        let text = storage::edit_block(&self.dump(), &header, "INACTIVE", None);
        self.schema = storage::schema_of(&text);
        self.commits += 1;
        Ok(())
    }

    /// Moves a table, or an index, to another area, as `proutil tablemove`
    /// and `idxmove` do.
    pub fn move_to(&mut self, table: &str, index: Option<&str>, area: &str) -> Result<(), String> {
        let found = self
            .table(table)
            .ok_or_else(|| format!("There is no table {table}."))?;
        let header = match index {
            Some(index) => {
                let target = found
                    .indexes
                    .iter()
                    .find(|i| i.display_name.eq_ignore_ascii_case(index))
                    .ok_or_else(|| format!("There is no index {index} of {table}."))?;
                storage::index_header(&found.display_name, &target.display_name)
            }
            None => storage::table_header(&found.display_name),
        };
        let word = storage::area_word(area);
        let text = storage::edit_block(&self.dump(), &header, "AREA", Some(&word));
        self.schema = storage::schema_of(&text);
        self.commits += 1;
        Ok(())
    }

    /// Rows keep their values under the new name of a table or a field.
    fn rename_rows(&mut self, text: &str) {
        for line in text.lines() {
            let words: Vec<&str> = line.trim().split('"').map(str::trim).collect();
            match words.as_slice() {
                ["RENAME TABLE", old, "TO", new, ..] => {
                    if let Some(rows) = self.records.remove(&old.to_lowercase()) {
                        self.records.insert(new.to_lowercase(), rows);
                    }
                }
                ["RENAME FIELD", old, "OF", table, "TO", new, ..] => {
                    let (old, new) = (old.to_lowercase(), new.to_lowercase());
                    let rows = self.records.entry(table.to_lowercase()).or_default();
                    for record in rows {
                        let values = std::mem::take(&mut record.values);
                        record.values = (values.into_iter())
                            .map(|(name, value)| match name.strip_prefix(&old) {
                                Some(rest) if rest.is_empty() || rest.starts_with('[') => {
                                    (format!("{new}{rest}"), value)
                                }
                                _ => (name, value),
                            })
                            .collect();
                    }
                }
                _ => {}
            }
        }
    }

    fn fill_new_fields(&mut self) {
        for (key, records) in &mut self.records {
            let Some(table) = self.schema.table(key) else {
                records.clear();
                continue;
            };
            let columns: BTreeSet<String> = (table.fields.iter())
                .flat_map(columns_of)
                .map(|column| column.to_lowercase())
                .collect();
            for record in records.iter_mut() {
                record.values.retain(|name, _| columns.contains(name));
            }
            for field in &table.fields {
                for column in columns_of(field) {
                    for record in records.iter_mut() {
                        record
                            .values
                            .entry(column.to_lowercase())
                            .or_insert_with(|| initial(field));
                    }
                }
            }
        }
        self.records.retain(|_, records| !records.is_empty());
    }

    /// The rows in the text form of `--rows`.
    pub fn rows_text(&self) -> String {
        let mut text = String::new();
        for (table, records) in &self.records {
            for record in records {
                text.push_str(table);
                for (name, value) in &record.values {
                    text.push('\t');
                    text.push_str(name);
                    if let Some(value) = value {
                        text.push('=');
                        text.push_str(&crate::wire::encode(value));
                    }
                }
                text.push('\n');
            }
        }
        text
    }

    pub fn count_read(&mut self, table: &str, reads: u64) {
        self.counts.entry(table.to_lowercase()).or_default().reads += reads;
    }

    pub fn uptime_s(&self) -> u64 {
        self.started.elapsed().as_secs()
    }
}

fn columns_of(field: &Field) -> Vec<String> {
    match field.extent {
        Some(extent) if extent > 0 => (1..=extent)
            .map(|element| format!("{}[{element}]", field.display_name))
            .collect(),
        _ => vec![field.display_name.clone()],
    }
}
