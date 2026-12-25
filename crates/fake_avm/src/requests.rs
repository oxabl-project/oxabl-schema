//! The answers to rows, search and measure.

use std::io::Write;

use oxabl_schema::{Index, Table};

use crate::data::{Column, Database, Record, cell, columns, ordered};
use crate::filter::{self, Filter};
use crate::wire::{Out, Request, encode, value};

const ROWS_MAX: usize = 500;
const HIT_CHARS_MAX: usize = 200;

fn rowid(id: u64) -> String {
    format!("0x{id:016x}")
}

fn order_index<'t>(table: &'t Table, name: &str) -> Result<Option<&'t Index>, String> {
    if name.is_empty() {
        return Ok(table
            .indexes
            .iter()
            .find(|index| index.primary)
            .or_else(|| {
                table
                    .indexes
                    .iter()
                    .find(|index| !index.word && !index.inactive)
            }));
    }
    table
        .indexes
        .iter()
        .find(|index| {
            index.display_name.eq_ignore_ascii_case(name) && !index.word && !index.inactive
        })
        .map(Some)
        .ok_or_else(|| format!("There is no active index {name} to order the rows."))
}

fn chosen(table: &Table, fields: &str) -> Result<Vec<Column>, String> {
    let all = columns(table);
    if fields.is_empty() {
        return Ok(all);
    }
    let mut picked = Vec::new();
    for name in fields.split(',') {
        if table.field(name).is_none() {
            return Err(format!("There is no field {name}."));
        }
        let prefix = format!("{}[", name.to_lowercase());
        picked.extend(
            all.iter()
                .filter(|column| {
                    let lower = column.name.to_lowercase();
                    lower == name.to_lowercase() || lower.starts_with(&prefix)
                })
                .map(|column| Column {
                    name: column.name.clone(),
                    data_type: column.data_type.clone(),
                }),
        );
    }
    Ok(picked)
}

/// The rows of a page, and the cursors after and before it.
fn page<'r>(
    sorted: &[&'r Record],
    cursor: &str,
    back: bool,
    limit: usize,
) -> Result<(Vec<&'r Record>, String, String), String> {
    let at = if cursor.is_empty() {
        None
    } else {
        let id = u64::from_str_radix(cursor.trim_start_matches("0x"), 16).ok();
        let found = sorted.iter().position(|record| Some(record.id) == id);
        Some(found.ok_or("That row is gone. Go back to the first page.")?)
    };
    let (start, end) = match (back, at) {
        (false, None) => (0, limit.min(sorted.len())),
        (false, Some(at)) => (at + 1, (at + 1 + limit).min(sorted.len())),
        (true, None) => (sorted.len().saturating_sub(limit), sorted.len()),
        (true, Some(at)) => (at.saturating_sub(limit), at),
    };
    let rows: Vec<&Record> = sorted[start..end].to_vec();
    let first = rows
        .first()
        .map(|record| rowid(record.id))
        .unwrap_or_default();
    let last = rows
        .last()
        .map(|record| rowid(record.id))
        .unwrap_or_default();
    let (next, previous) = if back {
        (
            if at.is_some() { last } else { String::new() },
            if start > 0 { first } else { String::new() },
        )
    } else {
        (
            if end < sorted.len() {
                last
            } else {
                String::new()
            },
            if at.is_some() { first } else { String::new() },
        )
    };
    Ok((rows, next, previous))
}

/// The index that a page is read by: the order, or with `--index-by-filter`
/// and no order, the index of a filtered field.
fn read_index<'t>(
    database: &Database,
    (table, ordered): (&'t Table, Option<&'t Index>),
    request: &Request,
    filters: &[filter::Filter],
) -> Option<&'t Index> {
    if database.index_by_filter && request.field(1).is_empty() {
        filter::led_by(table, filters).or(ordered)
    } else {
        ordered
    }
}

pub fn rows<W: Write>(
    database: &mut Database,
    request: &Request,
    out: &mut Out<W>,
) -> Result<(), ()> {
    let Some(table) = database.table(request.field(0)) else {
        return out.refuse(&format!("There is no table {}.", request.field(0)));
    };
    let limit = request
        .field(5)
        .parse::<usize>()
        .unwrap_or(1)
        .clamp(1, ROWS_MAX);
    let picked = match order_index(table, request.field(1))
        .and_then(|index| Ok((index, chosen(table, request.field(2))?)))
    {
        Ok(picked) => picked,
        Err(text) => return out.refuse(&text),
    };
    let (index, columns) = picked;
    let filters = match filter::read(table, request) {
        Ok(filters) => filters,
        Err(text) => return out.refuse(&text),
    };
    let index = read_index(database, (table, index), request, &filters);
    let by = encode(index.map_or("", |index| index.display_name.as_str()));
    let scan = !filter::indexed(table, index, !request.field(1).is_empty(), &filters);
    let key = table.display_name.to_lowercase();
    let records = database.records.get(&key).map_or(&[][..], Vec::as_slice);
    let sorted = ordered(table, index, records);
    let walk = Walk {
        cursor: request.field(3),
        start: request.field(6),
        back: request.field(4) == "previous",
        limit,
        reads: request
            .field(7)
            .parse::<usize>()
            .unwrap_or(SCAN_READS_MAX)
            .clamp(1, SCAN_READS_MAX),
    };
    let paged = if scan {
        scan_page(&sorted, &filters, &walk)
    } else {
        let kept: Vec<&Record> = sorted
            .iter()
            .copied()
            .filter(|record| filter::holds(&filters, record))
            .collect();
        indexed_page(&kept, &walk)
    };
    let (found, next, previous, partial) = match paged {
        Ok(paged) => paged,
        Err(text) => return out.refuse(&text),
    };
    for column in &columns {
        out.send("FIELD", &[&encode(&column.name)])?;
    }
    for record in &found {
        out.send("ROW", &[&rowid(record.id)])?;
        for column in &columns {
            let stored = record
                .values
                .get(&column.name.to_lowercase())
                .and_then(Option::as_ref);
            out.send("V", &[&value(cell(column, stored).as_deref())])?;
        }
    }
    let reads = u64::try_from(found.len()).unwrap_or(u64::MAX);
    database.count_read(&key, reads);
    let scan = if scan { "scan" } else { "" };
    let partial = if partial { "partial" } else { "" };
    out.send("OK", &[&next, &previous, scan, partial, &by])
}

/// The most records that a scan reads for one page.
const SCAN_READS_MAX: usize = 100_000;

struct Walk<'a> {
    cursor: &'a str,
    start: &'a str,
    back: bool,
    limit: usize,
    reads: usize,
}

type Paged<'r> = Result<(Vec<&'r Record>, String, String, bool), String>;

fn position(rows: &[&Record], cursor: &str) -> Result<usize, String> {
    let id = u64::from_str_radix(cursor.trim_start_matches("0x"), 16).ok();
    rows.iter()
        .position(|record| Some(record.id) == id)
        .ok_or_else(|| "That row is gone. Go back to the first page.".to_string())
}

fn indexed_page<'r>(kept: &[&'r Record], walk: &Walk<'_>) -> Paged<'r> {
    if walk.cursor.is_empty() && !walk.start.is_empty() && !walk.back {
        let at = position(kept, walk.start)?;
        let before = if at == 0 {
            String::new()
        } else {
            rowid(kept[at - 1].id)
        };
        let (rows, next, _) = page(kept, &before, false, walk.limit)?;
        return Ok((rows, next, walk.start.to_string(), false));
    }
    let (rows, next, previous) = page(kept, walk.cursor, walk.back, walk.limit)?;
    Ok((rows, next, previous, false))
}

/// A page read one record at a time, up to the limit of records read.
fn scan_page<'r>(sorted: &[&'r Record], filters: &[Filter], walk: &Walk<'_>) -> Paged<'r> {
    let order: Vec<&Record> = if walk.back {
        sorted.iter().rev().copied().collect()
    } else {
        sorted.to_vec()
    };
    let from = match (walk.cursor.is_empty(), walk.start.is_empty() || walk.back) {
        (false, _) => position(&order, walk.cursor)? + 1,
        (true, false) => position(&order, walk.start)?,
        (true, true) => 0,
    };
    let mut found = Vec::new();
    let mut reads = 0;
    let mut at = from;
    while at < order.len() && found.len() < walk.limit && reads < walk.reads {
        reads += 1;
        if filter::holds(filters, order[at]) {
            found.push(order[at]);
        }
        at += 1;
    }
    let more = at < order.len();
    let partial = more && found.len() < walk.limit;
    let far = match (more, partial) {
        (false, _) => String::new(),
        (true, true) => rowid(order[at - 1].id),
        (true, false) => found.last().map(|r| rowid(r.id)).unwrap_or_default(),
    };
    let near = if !walk.cursor.is_empty() {
        found.first().map(|r| rowid(r.id)).unwrap_or_default()
    } else if !walk.start.is_empty() && !walk.back {
        walk.start.to_string()
    } else {
        String::new()
    };
    if walk.back {
        found.reverse();
        return Ok((found, near, far, partial));
    }
    Ok((found, far, near, partial))
}

fn words(text: &str) -> Vec<String> {
    text.split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn snippet(text: &str) -> String {
    text.chars().take(HIT_CHARS_MAX).collect()
}

struct Limits {
    hits: usize,
    records: usize,
}

struct Found {
    hits: Vec<(String, String, String, String)>,
    read: usize,
    partial: bool,
}

fn search_table(
    table: &Table,
    records: &[Record],
    text: &str,
    limits: &Limits,
    found: &mut Found,
) -> bool {
    let wanted = words(text);
    let word_fields: Vec<String> = table
        .indexes
        .iter()
        .filter(|index| index.word)
        .filter_map(|index| index.fields.first().map(|key| key.display_name.clone()))
        .collect();
    let indexed = !word_fields.is_empty();
    let scanned: Vec<String> = columns(table)
        .into_iter()
        .filter(|column| matches!(column.data_type, oxabl_schema::SchemaType::Character))
        .map(|column| column.name)
        .collect();
    let fields = if indexed { word_fields } else { scanned };
    let needle = text.to_lowercase();
    for record in records {
        if found.hits.len() >= limits.hits || found.read >= limits.records {
            found.partial = true;
            break;
        }
        found.read += 1;
        for field in &fields {
            let Some(Some(stored)) = record.values.get(&field.to_lowercase()) else {
                continue;
            };
            let lower = stored.to_lowercase();
            let hit = if indexed {
                let have = words(&lower);
                wanted.iter().all(|word| have.contains(word))
            } else {
                lower.contains(&needle)
            };
            if hit && found.hits.len() < limits.hits {
                found.hits.push((
                    table.display_name.clone(),
                    field.clone(),
                    rowid(record.id),
                    snippet(stored),
                ));
            }
        }
    }
    indexed
}

pub fn search<W: Write>(
    database: &mut Database,
    request: &Request,
    out: &mut Out<W>,
) -> Result<(), ()> {
    let text = request.field(0).trim().to_string();
    if words(&text).is_empty() {
        return out.refuse("Type a word to search for.");
    }
    let limits = Limits {
        hits: request.field(2).parse().unwrap_or(0),
        records: request.field(3).parse().unwrap_or(0),
    };
    let tables: Vec<&Table> = if request.field(1).is_empty() {
        database.user_tables()
    } else {
        let mut tables = Vec::new();
        for name in request.field(1).split(',') {
            let Some(table) = database.table(name) else {
                return out.refuse(&format!("There is no table {name}."));
            };
            tables.push(table);
        }
        tables
    };
    let mut found = Found {
        hits: Vec::new(),
        read: 0,
        partial: false,
    };
    let mut kinds = Vec::new();
    for table in tables {
        let key = table.display_name.to_lowercase();
        let records = database.records.get(&key).map_or(&[][..], Vec::as_slice);
        let indexed = search_table(table, records, &text, &limits, &mut found);
        kinds.push((
            if indexed { "INDEXED" } else { "SCANNED" },
            table.display_name.clone(),
        ));
        if found.partial {
            break;
        }
    }
    for (table, field, rowid, text) in &found.hits {
        out.send(
            "HIT",
            &[&encode(table), &encode(field), rowid, &encode(text)],
        )?;
    }
    for (kind, table) in &kinds {
        out.send(kind, &[&encode(table)])?;
    }
    out.send("OK", &[if found.partial { "yes" } else { "no" }])
}
