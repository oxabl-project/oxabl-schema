//! Replies of the runtime as data of the API.

use oxabl_schema_api::{
    Activity, AreaSize, ColumnValue, DatabaseFacts, IndexActivity, LockWait, Row, RowPage,
    SearchHit, SearchResult, Session, TableActivity, TableSize, Telemetry,
};

use crate::frame::Frame;
use crate::session::Reply;

/// A value that may be unknown: `?`, or `=` and the text.
fn value(text: &str) -> ColumnValue {
    text.strip_prefix('=').map(str::to_string)
}

fn number(text: &str) -> Option<u64> {
    text.parse().ok()
}

fn small(text: &str) -> Option<u32> {
    text.parse().ok()
}

#[must_use]
pub fn facts(reply: &Reply) -> DatabaseFacts {
    let mut facts = DatabaseFacts::default();
    for frame in reply.frames.iter().filter(|frame| frame.kind == "FACT") {
        let found = value(frame.field(1));
        match frame.field(0) {
            "logical_name" => facts.logical_name = found.unwrap_or_default(),
            "openedge_version" => facts.openedge_version = found.unwrap_or_default(),
            "block_bytes" => facts.block_bytes = found.as_deref().and_then(small),
            "codepage" => facts.codepage = found,
            "collation" => facts.collation = found,
            "table_range" => facts.table_range = found.as_deref().and_then(small),
            "index_range" => facts.index_range = found.as_deref().and_then(small),
            _ => {}
        }
    }
    facts
}

fn cursor(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_string())
}

#[must_use]
pub fn rows(reply: &Reply) -> RowPage {
    let mut page = RowPage::default();
    for frame in &reply.frames {
        match frame.kind.as_str() {
            "FIELD" => page.fields.push(frame.field(0).to_string()),
            "ROW" => page.rows.push(Row {
                rowid: frame.field(0).to_string(),
                values: Vec::with_capacity(page.fields.len()),
            }),
            "V" => {
                if let Some(row) = page.rows.last_mut() {
                    row.values.push(value(frame.field(0)));
                }
            }
            _ => {}
        }
    }
    page.next = cursor(reply.end.field(0));
    page.previous = cursor(reply.end.field(1));
    page.scan = reply.end.field(2) == "scan";
    page.partial = reply.end.field(3) == "partial";
    page.index = cursor(reply.end.field(4));
    page
}

#[must_use]
pub fn search(reply: &Reply) -> SearchResult {
    let mut result = SearchResult::default();
    for frame in &reply.frames {
        match frame.kind.as_str() {
            "HIT" => result.hits.push(SearchHit {
                table: frame.field(0).to_string(),
                field: frame.field(1).to_string(),
                rowid: frame.field(2).to_string(),
                text: frame.field(3).to_string(),
            }),
            "INDEXED" => result.indexed.push(frame.field(0).to_string()),
            "SCANNED" => result.scanned.push(frame.field(0).to_string()),
            _ => {}
        }
    }
    result.partial = reply.end.field(0) == "yes";
    result
}

fn activity(frame: &Frame) -> Activity {
    let count = |at: usize| number(frame.field(at)).unwrap_or(0);
    Activity {
        commits: count(0),
        undos: count(1),
        record_reads: count(2),
        record_locks: count(3),
        record_waits: count(4),
        logical_reads: count(5),
        disk_reads: count(6),
        disk_writes: count(7),
        checkpoints: count(8),
        buffers_flushed: count(9),
    }
}

fn area(frame: &Frame) -> AreaSize {
    AreaSize {
        name: frame.field(0).to_string(),
        number: small(frame.field(1)).unwrap_or(0),
        total_blocks: number(frame.field(2)).unwrap_or(0),
        used_blocks: number(frame.field(3)).unwrap_or(0),
        block_bytes: small(frame.field(4)).unwrap_or(0),
        records_per_block: small(frame.field(5)).unwrap_or(0),
        cluster_blocks: small(frame.field(6)).unwrap_or(1).max(1),
        grows: match frame.field(7) {
            "yes" => Some(true),
            "no" => Some(false),
            _ => None,
        },
    }
}

fn measure_frame(telemetry: &mut Telemetry, frame: &Frame) {
    let text = |at: usize| frame.field(at).to_string();
    let count = |at: usize| number(frame.field(at));
    match frame.kind.as_str() {
        "UPTIME" => telemetry.uptime_s = count(0).unwrap_or(0),
        "ACT" => telemetry.activity = activity(frame),
        "TSTAT" => telemetry.tables.push(TableActivity {
            table: text(0),
            reads: count(1),
            creates: count(2),
            updates: count(3),
            deletes: count(4),
            disk_reads: count(5),
        }),
        "ISTAT" => telemetry.indexes.push(IndexActivity {
            table: text(0),
            index: text(1),
            reads: count(2),
            creates: count(3),
            deletes: count(4),
            splits: count(5),
        }),
        "AREA" => telemetry.areas.push(area(frame)),
        "SIZE" => telemetry.sizes.push(TableSize {
            table: text(0),
            area: value(frame.field(1)),
            records: count(2),
        }),
        "SESSION" => telemetry.sessions.push(Session {
            number: small(frame.field(0)).unwrap_or(0),
            user: text(1),
            kind: text(2),
            waits_for: value(frame.field(3)),
            transaction_s: count(4),
        }),
        "LOCK" => telemetry.lock_waits.push(LockWait {
            table: text(0),
            user: text(1),
            flags: text(2),
        }),
        "SEQ" => {
            if let Ok(current) = frame.field(1).parse() {
                telemetry.sequences.push((text(0), current));
            }
        }
        _ => {}
    }
}

#[must_use]
pub fn measure(reply: &Reply, taken_ms: i64) -> Telemetry {
    let mut telemetry = Telemetry {
        taken_ms,
        ..Telemetry::default()
    };
    for frame in &reply.frames {
        measure_frame(&mut telemetry, frame);
    }
    telemetry
}

/// The text of `TEXT` lines, joined by line ends.
#[must_use]
pub fn text(reply: &Reply) -> String {
    let bytes = reply
        .frames
        .iter()
        .map(|frame| frame.field(0).len() + 1)
        .sum();
    let mut text = String::with_capacity(bytes);
    for frame in reply.frames.iter().filter(|frame| frame.kind == "TEXT") {
        text.push_str(frame.field(0));
        text.push('\n');
    }
    text
}
