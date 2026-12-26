use std::collections::HashMap;

use oxabl_schema::{Sequence, Table};
use oxabl_schema_api::{
    AreaSize, DatabaseFacts, Finding, IndexActivity, ObjectKind, ObjectName, TableActivity,
    Telemetry,
};

use crate::rule::{
    US001, US002, US003, US004, US005, US006, US007, US008, US009, US010, US011, US012, US013,
    US014, US015, US016, index_object, sequence_object, table_object,
};
use crate::sequence::feeds;
use crate::series::{Window, delta, recent, window};
use crate::text::percent;

/// The shortest run of measurements that tells an index is unused.
pub const UNUSED_INDEX_SPAN_MIN_S: u64 = 7 * 24 * 3_600;

/// The shortest run of measurements that the rates and shares read.
pub const RATE_SPAN_MIN_S: u64 = 3_600;

const READS_MIN: u64 = 100_000;
const HOT_SHARE_PERCENT: u64 = 60;
const HOT_READS_TOTAL_MIN: u64 = 1_000_000;
const READS_PER_CREATE: u64 = 10_000;
const PRIMARY_ONLY_PERCENT: u64 = 90;
const SPLITS_MIN: u64 = 1_000;
const SPLIT_PERCENT: u64 = 5;
const HIT_PERCENT_MIN: u64 = 95;
const AREA_FULL_PERCENT: u64 = 90;
const BLOCKS_MIN: u64 = 100;
const RECORDS_MIN: u64 = 10_000;
const RECORDS_PER_BLOCK_HIGH_MIN: u32 = 64;
const RECORDS_PER_BLOCK_LOW_MAX: u32 = 128;
const RESERVED_AREAS_MAX: u32 = 6;
const SEQUENCE_NEAR_PERCENT: i128 = 80;
const TRANSACTION_LONG_S: u64 = 300;
const WAITS_MIN: u64 = 100;
const WAIT_PERCENT_MIN: u64 = 1;
const RANGE_HEADROOM_STEP: u32 = 50;

pub(crate) struct Evidence<'a> {
    pub tables: &'a [&'a Table],
    pub sequences: &'a [&'a Sequence],
    pub facts: Option<&'a DatabaseFacts>,
    pub history: &'a [Telemetry],
}

pub(crate) fn check(evidence: &Evidence<'_>, out: &mut Vec<Finding>) {
    if let Some(last) = recent(evidence.history).last() {
        areas(last, out);
        sequences(evidence, last, out);
        transactions(last, out);
        lock_waits_now(last, out);
    }
    if let Some(window) = window(evidence.history) {
        windowed(evidence, &window, out);
    }
    if let Some(facts) = evidence.facts {
        statistics_range(evidence.tables, facts, out);
    }
}

fn windowed(evidence: &Evidence<'_>, window: &Window<'_>, out: &mut Vec<Finding>) {
    let lookup = Lookup::new(evidence.tables);
    if window.span_s >= UNUSED_INDEX_SPAN_MIN_S {
        unused_indexes(&lookup, window, out);
    }
    if window.span_s >= RATE_SPAN_MIN_S {
        hot_tables(window, out);
        scans(&lookup, window, out);
        splits(window, out);
        hit_ratio(window, out);
        lock_waits(window, out);
    }
}

struct Lookup<'a> {
    tables: HashMap<String, &'a Table>,
}

impl<'a> Lookup<'a> {
    fn new(tables: &[&'a Table]) -> Lookup<'a> {
        let tables = tables
            .iter()
            .map(|table| (table.display_name.to_ascii_lowercase(), *table))
            .collect();
        Lookup { tables }
    }

    fn table(&self, name: &str) -> Option<&'a Table> {
        self.tables.get(&name.to_ascii_lowercase()).copied()
    }
}

fn index_key(table: &str, index: &str) -> (String, String) {
    (table.to_ascii_lowercase(), index.to_ascii_lowercase())
}

fn index_map(sample: &Telemetry) -> HashMap<(String, String), &IndexActivity> {
    sample
        .indexes
        .iter()
        .map(|index| (index_key(&index.table, &index.index), index))
        .collect()
}

fn table_map(sample: &Telemetry) -> HashMap<String, &TableActivity> {
    sample
        .tables
        .iter()
        .map(|table| (table.table.to_ascii_lowercase(), table))
        .collect()
}

fn days(seconds: u64) -> u64 {
    seconds / 86_400
}

fn unused_indexes(lookup: &Lookup<'_>, window: &Window<'_>, out: &mut Vec<Finding>) {
    let before = index_map(window.first);
    for now in &window.last.indexes {
        let Some(then) = before.get(&index_key(&now.table, &now.index)) else {
            continue;
        };
        if delta(then.reads, now.reads) != Some(0) {
            continue;
        }
        let Some(table) = lookup.table(&now.table) else {
            continue;
        };
        let Some(index) = table.get_index(&oxabl_schema::fold_atom(&now.index)) else {
            continue;
        };
        if index.primary || index.unique {
            continue;
        }
        let note = format!("None in {} days.", days(window.span_s));
        let object = index_object(&table.display_name, &index.display_name);
        out.push(US001.finding(Some(object), Some(note)));
    }
}

fn hot_tables(window: &Window<'_>, out: &mut Vec<Finding>) {
    let before = table_map(window.first);
    let rows: Vec<(&TableActivity, u64, Option<u64>)> = window
        .last
        .tables
        .iter()
        .filter_map(|now| {
            let then = before.get(&now.table.to_ascii_lowercase())?;
            let reads = delta(then.reads, now.reads)?;
            let creates = match (then.creates, now.creates) {
                (Some(then), Some(now)) => now.checked_sub(then),
                _ => Some(0),
            };
            Some((now, reads, creates))
        })
        .collect();
    let total: u64 = rows.iter().map(|(_, reads, _)| *reads).sum();
    for (table, reads, creates) in rows {
        let object = Some(table_object(&table.table));
        let share = percent(reads, total);
        if total >= HOT_READS_TOTAL_MIN && share >= HOT_SHARE_PERCENT {
            let note = format!("It takes {share}% of record reads.");
            out.push(US002.finding(object.clone(), Some(note)));
        }
        let Some(creates) = creates else {
            continue;
        };
        let per_create = reads / creates.max(1);
        if reads >= HOT_READS_TOTAL_MIN && per_create >= READS_PER_CREATE {
            let note = format!("About {per_create} reads for each create.");
            out.push(US003.finding(object, Some(note)));
        }
    }
}

fn scans(lookup: &Lookup<'_>, window: &Window<'_>, out: &mut Vec<Finding>) {
    let before = table_map(window.first);
    let indexes_before = index_map(window.first);
    for now in &window.last.tables {
        let Some(table) = lookup.table(&now.table) else {
            continue;
        };
        let Some(then) = before.get(&now.table.to_ascii_lowercase()) else {
            continue;
        };
        let Some(reads) = delta(then.reads, now.reads).filter(|r| *r >= READS_MIN) else {
            continue;
        };
        let Some((primary, all)) = index_reads(table, window, &indexes_before) else {
            continue;
        };
        let records = window
            .last
            .sizes
            .iter()
            .find(|size| size.table.eq_ignore_ascii_case(&now.table))
            .and_then(|size| size.records);
        let enough_records = records.is_none_or(|records| reads >= records);
        if table.indexes.len() > 1
            && all > 0
            && percent(primary, all) >= PRIMARY_ONLY_PERCENT
            && enough_records
        {
            let note = format!(
                "{reads} reads, and {}% use the primary index.",
                percent(primary, all)
            );
            out.push(US004.finding(Some(table_object(&table.display_name)), Some(note)));
        }
    }
}

fn index_reads(
    table: &Table,
    window: &Window<'_>,
    before: &HashMap<(String, String), &IndexActivity>,
) -> Option<(u64, u64)> {
    let (mut primary, mut all) = (0_u64, 0_u64);
    for now in &window.last.indexes {
        if !now.table.eq_ignore_ascii_case(&table.display_name) {
            continue;
        }
        let Some(then) = before.get(&index_key(&now.table, &now.index)) else {
            continue;
        };
        let reads = match (then.reads, now.reads) {
            (Some(then), Some(now)) => now.checked_sub(then)?,
            _ => 0,
        };
        all = all.saturating_add(reads);
        let is_primary = table
            .get_index(&oxabl_schema::fold_atom(&now.index))
            .is_some_and(|index| index.primary);
        if is_primary {
            primary = primary.saturating_add(reads);
        }
    }
    Some((primary, all))
}

fn splits(window: &Window<'_>, out: &mut Vec<Finding>) {
    let before = index_map(window.first);
    for now in &window.last.indexes {
        let Some(then) = before.get(&index_key(&now.table, &now.index)) else {
            continue;
        };
        let (Some(splits), Some(creates)) = (
            delta(then.splits, now.splits),
            delta(then.creates, now.creates),
        ) else {
            continue;
        };
        if splits >= SPLITS_MIN && creates > 0 && percent(splits, creates) >= SPLIT_PERCENT {
            let note = format!("{splits} splits for {creates} new entries.");
            let object = index_object(&now.table, &now.index);
            out.push(US005.finding(Some(object), Some(note)));
        }
    }
}

fn hit_ratio(window: &Window<'_>, out: &mut Vec<Finding>) {
    let (then, now) = (&window.first.activity, &window.last.activity);
    let (Some(logical), Some(disk)) = (
        now.logical_reads.checked_sub(then.logical_reads),
        now.disk_reads.checked_sub(then.disk_reads),
    ) else {
        return;
    };
    if logical < READS_MIN {
        return;
    }
    let hits = logical.saturating_sub(disk);
    if percent(hits, logical) < HIT_PERCENT_MIN {
        let tenths = u128::from(hits) * 1_000 / u128::from(logical);
        let note = format!("It is {}.{}%.", tenths / 10, tenths % 10);
        out.push(US006.finding(None, Some(note)));
    }
}

fn lock_waits(window: &Window<'_>, out: &mut Vec<Finding>) {
    let (then, now) = (&window.first.activity, &window.last.activity);
    let (Some(waits), Some(locks)) = (
        now.record_waits.checked_sub(then.record_waits),
        now.record_locks.checked_sub(then.record_locks),
    ) else {
        return;
    };
    if waits >= WAITS_MIN && locks > 0 && percent(waits, locks) >= WAIT_PERCENT_MIN {
        let note = format!("{waits} waits for {locks} locks.");
        out.push(US013.finding(None, Some(note)));
    }
}

fn areas(last: &Telemetry, out: &mut Vec<Finding>) {
    for area in &last.areas {
        full(area, out);
        records_per_block(area, last, out);
        if area.cluster_blocks == 1 && area.number > RESERVED_AREAS_MAX {
            let note = format!("{} has clusters of one block.", area.name);
            out.push(US010.finding(None, Some(note)));
        }
    }
}

/// An area whose last extent is variable grows, so its blocks in use say nothing of room.
fn full(area: &AreaSize, out: &mut Vec<Finding>) {
    let used = percent(area.used_blocks, area.total_blocks);
    if area.total_blocks > 0 && used >= AREA_FULL_PERCENT && area.grows != Some(true) {
        let note = format!("{} is {used}% full.", area.name);
        out.push(US007.finding(None, Some(note)));
    }
}

fn records_per_block(area: &AreaSize, last: &Telemetry, out: &mut Vec<Finding>) {
    let sizes: Vec<_> = last
        .sizes
        .iter()
        .filter(|size| {
            size.area
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(&area.name))
        })
        .collect();
    if sizes.is_empty() || sizes.iter().any(|size| size.records.is_none()) {
        return;
    }
    let records: u64 = sizes.iter().filter_map(|size| size.records).sum();
    if area.used_blocks < BLOCKS_MIN || records < RECORDS_MIN || area.records_per_block == 0 {
        return;
    }
    let actual = records / area.used_blocks;
    let set = u64::from(area.records_per_block);
    if actual * 4 <= set && area.records_per_block >= RECORDS_PER_BLOCK_HIGH_MIN {
        let note = format!("{} holds {actual} of {set}.", area.name);
        out.push(US008.finding(None, Some(note)));
    } else if actual * 100 >= set * 95 && area.records_per_block <= RECORDS_PER_BLOCK_LOW_MAX {
        let note = format!("{} holds {actual} of {set}.", area.name);
        out.push(US009.finding(None, Some(note)));
    }
}

fn sequences(evidence: &Evidence<'_>, last: &Telemetry, out: &mut Vec<Finding>) {
    let fed = feeds(evidence.tables, evidence.sequences);
    for (name, value) in &last.sequences {
        let Some(sequence) = evidence
            .sequences
            .iter()
            .find(|sequence| sequence.display_name.eq_ignore_ascii_case(name))
        else {
            continue;
        };
        let feeds_integer = fed
            .iter()
            .any(|feed| std::ptr::eq(feed.sequence, *sequence));
        let used = sequence_used_percent(sequence, *value, feeds_integer);
        if used.is_some_and(|used| used >= SEQUENCE_NEAR_PERCENT) {
            let note = format!("{} is at {}%.", sequence.display_name, used.unwrap_or(0));
            out.push(US011.finding(Some(sequence_object(&sequence.display_name)), Some(note)));
        }
    }
}

/// The share of the range of a sequence that its value has passed.
pub(crate) fn sequence_used_percent(
    sequence: &Sequence,
    value: i64,
    feeds_integer: bool,
) -> Option<i128> {
    let step = sequence.increment.unwrap_or(1);
    let (start, end) = if step >= 0 {
        let limit = sequence.max_val.unwrap_or(if feeds_integer {
            i64::from(i32::MAX)
        } else {
            i64::MAX
        });
        (sequence.min_val.or(sequence.initial).unwrap_or(0), limit)
    } else {
        let limit = sequence.min_val.unwrap_or(0);
        (
            sequence.max_val.or(sequence.initial).unwrap_or(i64::MAX),
            limit,
        )
    };
    let range = i128::from(end) - i128::from(start);
    let passed = i128::from(value) - i128::from(start);
    (range != 0).then(|| passed * 100 / range)
}

fn transactions(last: &Telemetry, out: &mut Vec<Finding>) {
    let long: Vec<u64> = last
        .sessions
        .iter()
        .filter_map(|session| session.transaction_s)
        .filter(|seconds| *seconds >= TRANSACTION_LONG_S)
        .collect();
    let Some(longest) = long.iter().max() else {
        return;
    };
    let note = format!(
        "{} run over {} minutes, the longest {} minutes.",
        long.len(),
        TRANSACTION_LONG_S / 60,
        longest / 60
    );
    out.push(US012.finding(None, Some(note)));
}

fn lock_waits_now(last: &Telemetry, out: &mut Vec<Finding>) {
    let mut by_table: Vec<(String, usize)> = Vec::new();
    for wait in &last.lock_waits {
        match by_table
            .iter_mut()
            .find(|(table, _)| table.eq_ignore_ascii_case(&wait.table))
        {
            Some((_, count)) => *count += 1,
            None => by_table.push((wait.table.clone(), 1)),
        }
    }
    for (table, count) in by_table {
        let note = format!("{count} wait now.");
        let object = ObjectName {
            kind: ObjectKind::Table,
            table: None,
            name: table,
        };
        out.push(US014.finding(Some(object), Some(note)));
    }
}

fn next_range(count: u32) -> u32 {
    let wanted = count.saturating_add(count / 10).saturating_add(1);
    wanted
        .div_ceil(RANGE_HEADROOM_STEP)
        .saturating_mul(RANGE_HEADROOM_STEP)
}

fn statistics_range(tables: &[&Table], facts: &DatabaseFacts, out: &mut Vec<Finding>) {
    let table_count = u32::try_from(tables.len()).unwrap_or(u32::MAX);
    if facts.table_range.is_some_and(|range| table_count > range) {
        let note = format!(
            "Set -tablerangesize to {} for {table_count} tables.",
            next_range(table_count)
        );
        out.push(US015.finding(None, Some(note)));
    }
    let index_count: usize = tables
        .iter()
        .map(|table| {
            table
                .indexes
                .iter()
                .filter(|i| !i.display_name.eq_ignore_ascii_case("default"))
                .count()
        })
        .sum();
    let index_count = u32::try_from(index_count).unwrap_or(u32::MAX);
    if facts.index_range.is_some_and(|range| index_count > range) {
        let note = format!(
            "Set -indexrangesize to {} for {index_count} indexes.",
            next_range(index_count)
        );
        out.push(US016.finding(None, Some(note)));
    }
}
