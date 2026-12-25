//! The answer to measure: counters that grow with the requests.

use std::io::Write;

use oxabl_schema::Table;

use crate::data::Database;
use crate::wire::{Out, encode, value};

const BLOCK_BYTES: u64 = 8_192;

fn count(found: Option<u64>) -> String {
    found.map_or_else(|| "?".to_string(), |number| number.to_string())
}

fn activity<W: Write>(database: &Database, out: &mut Out<W>) -> Result<(), ()> {
    let reads: u64 = database.counts.values().map(|counts| counts.reads).sum();
    let creates: u64 = database.counts.values().map(|counts| counts.creates).sum();
    out.send("UPTIME", &[&database.uptime_s().to_string()])?;
    let activity = [
        database.commits,
        0,
        reads,
        0,
        0,
        reads * 3 + creates,
        reads / 10,
        creates,
        1,
        0,
    ];
    let activity: Vec<String> = activity.iter().map(u64::to_string).collect();
    let activity: Vec<&str> = activity.iter().map(String::as_str).collect();
    out.send("ACT", &activity)
}

fn table_stats<W: Write>(
    database: &Database,
    tables: &[&Table],
    table_range: usize,
    out: &mut Out<W>,
) -> Result<(), ()> {
    for (position, table) in tables.iter().enumerate() {
        let measured = position < table_range;
        let counts = database
            .counts
            .get(&table.display_name.to_lowercase())
            .cloned()
            .unwrap_or_default();
        let found = |number: u64| count(measured.then_some(number));
        let name = encode(&table.display_name);
        out.send(
            "TSTAT",
            &[
                &name,
                &found(counts.reads),
                &found(counts.creates),
                &found(0),
                &found(0),
                &found(counts.reads / 10),
            ],
        )?;
        for index in &table.indexes {
            let index = encode(&index.display_name);
            let fields = [
                &found(counts.reads),
                &found(counts.creates),
                &found(0),
                &found(0),
            ];
            out.send(
                "ISTAT",
                &[&name, &index, fields[0], fields[1], fields[2], fields[3]],
            )?;
        }
    }
    Ok(())
}

fn sizes<W: Write>(database: &Database, tables: &[&Table], out: &mut Out<W>) -> Result<(), ()> {
    let records: usize = database.records.values().map(Vec::len).sum();
    let used = 16 + u64::try_from(records).unwrap_or(u64::MAX) / 8;
    let total = (used * 2).to_string();
    let used = used.to_string();
    let block = BLOCK_BYTES.to_string();
    out.send(
        "AREA",
        &["Schema Area", "6", &total, &used, &block, "64", "1", "no"],
    )?;
    for table in tables {
        let rows = database
            .records
            .get(&table.display_name.to_lowercase())
            .map_or(0, Vec::len);
        let area = table.area.clone().unwrap_or_else(|| "Schema Area".into());
        let name = encode(&table.display_name);
        out.send("SIZE", &[&name, &value(Some(&area)), &rows.to_string()])?;
    }
    Ok(())
}

/// `table_range` tables, by name, have counters; the others have none.
pub fn measure<W: Write>(
    database: &Database,
    table_range: usize,
    out: &mut Out<W>,
) -> Result<(), ()> {
    let tables = database.user_tables();
    activity(database, out)?;
    table_stats(database, &tables, table_range, out)?;
    sizes(database, &tables, out)?;
    out.send("SESSION", &["5", "fake", "SELF", "?", "?"])?;
    for sequence in database.schema.sequences() {
        let current = sequence.initial.unwrap_or(0);
        out.send(
            "SEQ",
            &[&encode(&sequence.display_name), &current.to_string()],
        )?;
    }
    out.send("OK", &[])
}
