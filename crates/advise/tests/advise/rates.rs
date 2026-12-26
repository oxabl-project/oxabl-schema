//! Each measured rule at its limit: one step below it says nothing, the limit itself speaks.

use oxabl_schema_advise::{Evidence, RATE_SPAN_MIN_S, UNUSED_INDEX_SPAN_MIN_S, findings};
use oxabl_schema_api::{
    AreaSize, DatabaseFacts, Finding, IndexActivity, LockWait, TableActivity, TableSize, Telemetry,
};
use oxabl_schema_image::Image;

use crate::common::Df;

const INT: &str = "  FORMAT \"->,>>>,>>9\"\n  INITIAL \"0\"\n  MAX-WIDTH 4";

/// `Hot` has a primary, a plain and a unique index, `Solo` its primary only, and `Prim` a primary
/// index that is not unique.
fn shop() -> Image {
    let mut df = Df::default();
    df.sequence(
        "NextHotNum",
        "  INITIAL 1\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n  MIN-VAL 1",
    );
    for table in ["Hot", "Solo", "Prim"] {
        df.table(table, "  AREA \"Data\"");
        df.field(table, "Id", "integer", INT);
        df.field(table, "Other", "integer", INT);
        let unique = if table == "Prim" { "" } else { "\n  UNIQUE" };
        df.index(
            table,
            "Pk",
            &format!("  AREA \"Idx\"{unique}\n  PRIMARY"),
            &["Id"],
        );
    }
    df.index("Hot", "ByOther", "  AREA \"Idx\"", &["Other"]);
    df.index("Hot", "ByTwo", "  AREA \"Idx\"\n  UNIQUE", &["Other", "Id"]);
    df.image()
}

fn sample(at_s: u64) -> Telemetry {
    Telemetry {
        taken_ms: i64::try_from(at_s * 1_000).unwrap_or(0),
        uptime_s: 1_000 + at_s,
        ..Telemetry::default()
    }
}

/// The findings with `code` for a history, on the shop schema.
fn raised(history: &[Telemetry], code: &str) -> Vec<Finding> {
    let facts = None;
    judged(&shop(), facts, history, code)
}

fn judged(
    image: &Image,
    facts: Option<&DatabaseFacts>,
    history: &[Telemetry],
    code: &str,
) -> Vec<Finding> {
    let found = findings(Evidence {
        image,
        facts,
        history,
    });
    found
        .into_iter()
        .filter(|finding| finding.code == code)
        .collect()
}

fn advice(found: &[Finding]) -> Vec<&str> {
    found
        .iter()
        .map(|finding| finding.advice.as_str())
        .collect()
}

/// A start and an end `span_s` apart, changed by `edit`.
fn between(span_s: u64, edit: impl Fn(&mut Telemetry, &mut Telemetry)) -> Vec<Telemetry> {
    let (mut start, mut end) = (sample(0), sample(span_s));
    edit(&mut start, &mut end);
    vec![start, end]
}

fn index(table: &str, name: &str, reads: u64) -> IndexActivity {
    IndexActivity {
        table: table.into(),
        index: name.into(),
        reads: Some(reads),
        creates: Some(0),
        deletes: Some(0),
        splits: Some(0),
    }
}

fn splitting(table: &str, name: &str, splits: u64, creates: u64) -> IndexActivity {
    IndexActivity {
        creates: Some(creates),
        splits: Some(splits),
        ..index(table, name, 0)
    }
}

fn table(name: &str, reads: u64) -> TableActivity {
    TableActivity {
        table: name.into(),
        reads: Some(reads),
        creates: Some(0),
        ..TableActivity::default()
    }
}

#[test]
fn an_index_is_unused_only_after_a_week_and_only_when_it_is_neither_primary_nor_unique() {
    let quiet = |span| {
        between(span, |start, end| {
            let indexes = || {
                vec![
                    index("Hot", "Pk", 0),
                    index("Hot", "ByOther", 0),
                    index("Hot", "ByTwo", 0),
                    index("Solo", "Pk", 0),
                    index("Prim", "Pk", 0),
                ]
            };
            start.indexes = indexes();
            end.indexes = indexes();
        })
    };
    assert!(raised(&quiet(UNUSED_INDEX_SPAN_MIN_S - 1), "US001").is_empty());
    let found = raised(&quiet(UNUSED_INDEX_SPAN_MIN_S), "US001");
    assert_eq!(advice(&found).len(), 1);
    assert!(found[0].advice.starts_with("None in 7 days."));
    assert_eq!(
        found[0].object.as_ref().map(|o| o.name.as_str()),
        Some("ByOther")
    );
}

#[test]
fn an_index_that_was_read_is_not_unused_whatever_the_others_did() {
    let history = between(UNUSED_INDEX_SPAN_MIN_S, |start, end| {
        start.indexes = vec![index("Hot", "ByOther", 10), index("Solo", "Pk", 0)];
        end.indexes = vec![index("Hot", "ByOther", 11), index("Solo", "Pk", 0)];
    });
    assert!(raised(&history, "US001").is_empty());
    let history = between(UNUSED_INDEX_SPAN_MIN_S, |start, end| {
        start.indexes = vec![index("Hot", "ByOther", 10), index("Solo", "Pk", 5)];
        end.indexes = vec![index("Hot", "ByOther", 10), index("Solo", "Pk", 9)];
    });
    assert_eq!(raised(&history, "US001").len(), 1);
}

fn busy_scan(reads: u64, primary: u64, other: u64, records: Option<u64>) -> Vec<Telemetry> {
    between(RATE_SPAN_MIN_S, |start, end| {
        start.tables = vec![table("Hot", 0)];
        end.tables = vec![table("Hot", reads)];
        start.indexes = vec![index("Hot", "Pk", 0), index("Hot", "ByOther", 0)];
        end.indexes = vec![index("Hot", "Pk", primary), index("Hot", "ByOther", other)];
        end.sizes = vec![TableSize {
            table: "Hot".into(),
            area: Some("Data".into()),
            records,
        }];
    })
}

#[test]
fn a_table_is_scanned_when_nearly_every_read_uses_the_primary_index() {
    let fires = |history: Vec<Telemetry>| raised(&history, "US004").len();
    assert_eq!(fires(busy_scan(100_000, 90, 10, None)), 1);
    assert_eq!(fires(busy_scan(99_999, 90, 10, None)), 0);
    assert_eq!(fires(busy_scan(100_000, 89, 11, None)), 0);
    assert_eq!(fires(busy_scan(100_000, 0, 0, None)), 0);
    assert_eq!(fires(busy_scan(100_000, 90, 10, Some(100_000))), 1);
    assert_eq!(fires(busy_scan(100_000, 90, 10, Some(100_001))), 0);
    let found = raised(&busy_scan(100_000, 90, 10, None), "US004");
    assert_eq!(advice(&found)[0].lines().count(), 1);
    assert!(
        found[0]
            .advice
            .starts_with("100000 reads, and 90% use the primary index."),
        "{}",
        found[0].advice
    );
}

#[test]
fn a_table_with_one_index_is_never_scanned() {
    let history = between(RATE_SPAN_MIN_S, |start, end| {
        start.tables = vec![table("Solo", 0)];
        end.tables = vec![table("Solo", 500_000)];
        start.indexes = vec![index("Solo", "Pk", 0)];
        end.indexes = vec![index("Solo", "Pk", 500_000)];
    });
    assert!(raised(&history, "US004").is_empty());
}

fn splits(split: u64, created: u64) -> Vec<Telemetry> {
    between(RATE_SPAN_MIN_S, |start, end| {
        start.indexes = vec![splitting("Hot", "ByOther", 0, 0)];
        end.indexes = vec![splitting("Hot", "ByOther", split, created)];
    })
}

#[test]
fn an_index_splits_often_from_1000_splits_and_5_percent_of_its_new_entries() {
    let fires = |split, created| raised(&splits(split, created), "US005").len();
    assert_eq!(fires(1_000, 20_000), 1);
    assert_eq!(fires(999, 19_000), 0);
    assert_eq!(fires(1_000, 20_001), 0);
    assert_eq!(fires(1_000, 0), 0);
    assert_eq!(fires(10, 100), 0);
    let found = raised(&splits(1_000, 20_000), "US005");
    assert_eq!(advice(&found)[0].lines().count(), 1);
    assert!(
        found[0]
            .advice
            .starts_with("1000 splits for 20000 new entries.")
    );
}

#[test]
fn another_index_does_not_stand_for_this_one() {
    let history = between(RATE_SPAN_MIN_S, |start, end| {
        start.indexes = vec![
            splitting("Hot", "Pk", 0, 0),
            splitting("Hot", "ByOther", 0, 0),
        ];
        end.indexes = vec![
            splitting("Hot", "Pk", 5_000, 10_000),
            splitting("Hot", "ByOther", 1, 1_000_000),
        ];
    });
    let found = raised(&history, "US005");
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].object.as_ref().map(|o| o.name.as_str()),
        Some("Pk")
    );
}

fn reads(logical: u64, disk: u64) -> Vec<Telemetry> {
    between(RATE_SPAN_MIN_S, |start, end| {
        start.activity.logical_reads = 5;
        start.activity.disk_reads = 3;
        end.activity.logical_reads = 5 + logical;
        end.activity.disk_reads = 3 + disk;
    })
}

#[test]
fn the_buffer_hit_ratio_is_low_below_95_percent_of_at_least_100000_reads() {
    let note = |logical, disk| advice(&raised(&reads(logical, disk), "US006")).join("|");
    assert_eq!(
        note(100_000, 5_001),
        "It is 94.9%. Raise the buffer pool or look for table scans."
    );
    assert_eq!(note(100_000, 5_000), "");
    assert_eq!(note(99_999, 99_999), "");
    assert!(note(100_000, 100_000).starts_with("It is 0.0%."));
    assert!(note(200_000, 150_000).starts_with("It is 25.0%."));
}

fn locks(waits: u64, taken: u64) -> Vec<Telemetry> {
    between(RATE_SPAN_MIN_S, |start, end| {
        start.activity.record_waits = 7;
        start.activity.record_locks = 9;
        end.activity.record_waits = 7 + waits;
        end.activity.record_locks = 9 + taken;
    })
}

#[test]
fn record_lock_waits_are_high_from_100_waits_and_1_percent_of_the_locks() {
    let fires = |waits, taken| raised(&locks(waits, taken), "US013").len();
    assert_eq!(fires(100, 10_000), 1);
    assert_eq!(fires(99, 5_000), 0);
    assert_eq!(fires(100, 10_001), 0);
    assert_eq!(fires(100, 0), 0);
    assert_eq!(fires(10, 100), 0);
    let found = raised(&locks(100, 10_000), "US013");
    assert!(found[0].advice.starts_with("100 waits for 10000 locks."));
}

fn area(name: &str, number: u32, used: u64, per_block: u32, cluster: u32) -> AreaSize {
    AreaSize {
        name: name.into(),
        number,
        total_blocks: 1_000,
        used_blocks: used,
        block_bytes: 8_192,
        records_per_block: per_block,
        cluster_blocks: cluster,
        grows: Some(false),
    }
}

fn now(area: AreaSize, sizes: Vec<TableSize>) -> Vec<Telemetry> {
    let mut last = sample(10);
    last.areas = vec![area];
    last.sizes = sizes;
    vec![last]
}

fn held(table: &str, area: &str, records: Option<u64>) -> TableSize {
    TableSize {
        table: table.into(),
        area: Some(area.into()),
        records,
    }
}

#[test]
fn an_area_is_nearly_full_from_90_percent_unless_it_grows() {
    let full = |used, grows| {
        let mut data = area("Data", 7, used, 64, 8);
        data.grows = grows;
        raised(&now(data, Vec::new()), "US007").len()
    };
    assert_eq!(full(900, Some(false)), 1);
    assert_eq!(full(899, Some(false)), 0);
    assert_eq!(full(900, Some(true)), 0);
    assert_eq!(full(1_000, None), 1);
    let mut empty = area("Data", 7, 0, 64, 8);
    empty.total_blocks = 0;
    assert!(raised(&now(empty, Vec::new()), "US007").is_empty());
}

#[test]
fn clusters_of_one_block_matter_in_areas_of_the_person_only() {
    let one = |number| raised(&now(area("Data", number, 10, 64, 1), Vec::new()), "US010").len();
    assert_eq!(one(7), 1);
    assert_eq!(one(6), 0);
    let wide = raised(&now(area("Data", 7, 10, 64, 8), Vec::new()), "US010");
    assert!(wide.is_empty());
}

/// An area of `used` blocks that holds `records`, whose blocks take `per_block` records.
fn crowd(used: u64, per_block: u32, records: u64) -> Vec<Telemetry> {
    now(
        area("Data", 7, used, per_block, 8),
        vec![held("Hot", "Data", Some(records))],
    )
}

fn per_block(history: &[Telemetry]) -> String {
    let mut found = raised(history, "US008");
    found.extend(raised(history, "US009"));
    found
        .iter()
        .map(|finding| format!("{} {}", finding.code, finding.advice))
        .collect::<Vec<_>>()
        .join("|")
}

#[test]
fn records_per_block_are_too_few_or_too_many_at_their_limits() {
    let fills = per_block_of;
    assert!(fills(64, 16).starts_with("US008 Data holds 16 of 64."));
    assert_eq!(fills(64, 17), "");
    assert_eq!(fills(63, 15), "");
    assert!(fills(128, 32).starts_with("US008"));
    assert!(fills(32, 31).starts_with("US009 Data holds 31 of 32."));
    assert_eq!(fills(32, 30), "");
    assert!(fills(128, 122).starts_with("US009 Data holds 122 of 128."));
    assert_eq!(fills(128, 121), "");
    assert_eq!(fills(129, 129), "");
    assert_eq!(fills(0, 50), "");
}

fn per_block_of(set: u32, actual: u64) -> String {
    per_block(&crowd(1_000, set, actual * 1_000))
}

#[test]
fn records_per_block_need_100_blocks_and_10000_records_that_are_all_known() {
    assert!(per_block(&crowd(100, 100, 10_000)).starts_with("US009"));
    assert_eq!(per_block(&crowd(99, 100, 10_000)), "");
    assert_eq!(per_block(&crowd(100, 100, 9_999)), "");
    let unknown = now(
        area("Data", 7, 1_000, 100, 8),
        vec![
            held("Hot", "Data", Some(500_000)),
            held("Solo", "Data", None),
        ],
    );
    assert_eq!(per_block(&unknown), "");
    let split = now(
        area("Data", 7, 1_000, 100, 8),
        vec![
            held("Hot", "Data", Some(50_000)),
            held("Solo", "Data", Some(50_000)),
        ],
    );
    assert!(per_block(&split).starts_with("US009 Data holds 100 of 100."));
    let elsewhere = now(
        area("Data", 7, 1_000, 100, 8),
        vec![held("Hot", "Other", Some(100_000))],
    );
    assert_eq!(per_block(&elsewhere), "");
}

fn sequence_at(df: &Df, value: i64) -> Vec<Finding> {
    let mut last = sample(10);
    last.sequences = vec![("Counter".into(), value)];
    judged(&df.image(), None, &[last], "US011")
}

fn counter(attributes: &str) -> Df {
    let mut df = Df::default();
    df.sequence("Counter", attributes);
    df
}

#[test]
fn a_sequence_is_near_its_limit_from_80_percent_of_its_range() {
    let up = counter("  INITIAL 1000\n  INCREMENT 1\n  MIN-VAL 1000\n  MAX-VAL 2000");
    assert_eq!(sequence_at(&up, 1_800).len(), 1);
    assert!(sequence_at(&up, 1_799).is_empty());
    assert!(sequence_at(&up, 1_500).is_empty());
    assert!(sequence_at(&up, 1_000).is_empty());
    assert!(
        sequence_at(&up, 1_900)[0]
            .advice
            .starts_with("Counter is at 90%.")
    );
    let down = counter("  INITIAL 1000\n  INCREMENT -1\n  MIN-VAL 0\n  MAX-VAL 1000");
    assert_eq!(sequence_at(&down, 200).len(), 1);
    assert!(sequence_at(&down, 201).is_empty());
    assert!(sequence_at(&down, 900).is_empty());
    assert!(
        sequence_at(&down, 100)[0]
            .advice
            .starts_with("Counter is at 90%.")
    );
    let open = counter("  INITIAL 1\n  INCREMENT 1\n  MIN-VAL 1");
    assert!(sequence_at(&open, 2_000_000_000).is_empty());
}

#[test]
fn a_sequence_that_feeds_an_integer_key_has_the_integer_limit() {
    let mut df = Df::default();
    df.sequence("Counter", "  INITIAL 1\n  INCREMENT 1\n  MIN-VAL 1");
    df.table("Item", "  AREA \"Data\"");
    df.field("Item", "Counter", "integer", INT);
    df.index(
        "Item",
        "Pk",
        "  AREA \"Idx\"\n  UNIQUE\n  PRIMARY",
        &["Counter"],
    );
    assert!(sequence_at(&df, 1_700_000_000).is_empty());
    let found = sequence_at(&df, 1_800_000_000);
    assert_eq!(found.len(), 1);
    assert!(
        found[0].advice.starts_with("Counter is at 83%."),
        "{}",
        found[0].advice
    );
}

#[test]
fn transactions_are_long_from_300_seconds() {
    use oxabl_schema_api::Session;
    let run = |seconds: Option<u64>| {
        let mut last = sample(10);
        last.sessions = vec![Session {
            number: 1,
            user: "batch".into(),
            kind: "batch".into(),
            waits_for: None,
            transaction_s: seconds,
        }];
        raised(&[last], "US012")
    };
    assert!(run(Some(299)).is_empty());
    assert!(run(None).is_empty());
    assert_eq!(
        advice(&run(Some(300)))[0],
        "1 run over 5 minutes, the longest 5 minutes. They hold locks and the before-image file."
    );
}

#[test]
fn waits_for_a_record_are_counted_for_each_table() {
    let wait = |table: &str| LockWait {
        table: table.into(),
        user: "web".into(),
        flags: "SHARE".into(),
    };
    let mut last = sample(10);
    last.lock_waits = vec![wait("Hot"), wait("hot"), wait("Solo"), wait("Hot")];
    let found = raised(&[last], "US014");
    let notes: Vec<(String, String)> = found
        .iter()
        .map(|f| {
            let name = f
                .object
                .as_ref()
                .map(|o| o.name.clone())
                .unwrap_or_default();
            (name, f.advice.clone())
        })
        .collect();
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].0, "Hot");
    assert!(notes[0].1.starts_with("3 wait now."), "{notes:?}");
    assert!(notes[1].1.starts_with("1 wait now."), "{notes:?}");
}

fn many_tables(count: usize) -> Image {
    let mut df = Df::default();
    for number in 0..count {
        let name = format!("T{number}");
        df.table(&name, "  AREA \"Data\"");
        df.field(&name, "Id", "integer", INT);
        df.index(&name, "Pk", "  AREA \"Idx\"\n  UNIQUE\n  PRIMARY", &["Id"]);
    }
    df.image()
}

#[test]
fn the_statistics_range_is_short_when_there_are_more_tables_or_indexes_than_it() {
    let facts = |range| DatabaseFacts {
        table_range: Some(range),
        index_range: Some(range),
        ..DatabaseFacts::default()
    };
    let image = many_tables(140);
    let tables = judged(&image, Some(&facts(139)), &[], "US015");
    assert_eq!(advice(&tables)[0].lines().count(), 1);
    assert!(
        tables[0]
            .advice
            .starts_with("Set -tablerangesize to 200 for 140 tables.")
    );
    assert!(judged(&image, Some(&facts(140)), &[], "US015").is_empty());
    let indexes = judged(&image, Some(&facts(139)), &[], "US016");
    assert!(
        indexes[0]
            .advice
            .starts_with("Set -indexrangesize to 200 for 140 indexes.")
    );
    assert!(judged(&image, Some(&facts(140)), &[], "US016").is_empty());
    let image = many_tables(49);
    let facts = facts(10);
    let tables = judged(&image, Some(&facts), &[], "US015");
    assert!(
        tables[0]
            .advice
            .starts_with("Set -tablerangesize to 100 for 49 tables.")
    );
    let none = DatabaseFacts::default();
    assert!(judged(&image, Some(&none), &[], "US015").is_empty());
}

#[test]
fn rates_are_read_over_the_whole_run_since_the_last_restart() {
    let mut history = reads(100_000, 50_000);
    let mut middle = sample(RATE_SPAN_MIN_S / 2);
    middle.activity.logical_reads = 5 + 50_000;
    middle.activity.disk_reads = 3;
    history.insert(1, middle);
    assert_eq!(raised(&history, "US006").len(), 1);
}

/// A restart between two measurements that came back with a longer uptime than
/// the first one had: the counters of the two runs say nothing together.
fn restarted_unseen(edit: impl Fn(&mut Telemetry, &mut Telemetry)) -> Vec<Telemetry> {
    let day_s = 86_400;
    let mut history = between(8 * day_s, edit);
    history[0].uptime_s = day_s;
    history[1].uptime_s = 2 * day_s;
    history
}

#[test]
fn a_restart_between_two_measurements_leaves_nothing_to_judge() {
    let quiet = restarted_unseen(|start, end| {
        start.indexes = vec![index("Hot", "ByOther", 0)];
        end.indexes = vec![index("Hot", "ByOther", 0)];
    });
    assert!(raised(&quiet, "US001").is_empty());
    let busy = restarted_unseen(|start, end| {
        start.tables = vec![table("Hot", 0), table("Solo", 0)];
        end.tables = vec![table("Hot", 5_000_000), table("Solo", 1)];
        start.indexes = vec![index("Hot", "Pk", 0), index("Hot", "ByOther", 0)];
        end.indexes = vec![
            splitting("Hot", "Pk", 5_000, 20_000),
            index("Hot", "ByOther", 0),
        ];
        end.indexes[0].reads = Some(5_000_000);
        end.activity.logical_reads = 1_000_000;
        end.activity.disk_reads = 900_000;
        end.activity.record_locks = 1_000;
        end.activity.record_waits = 500;
    });
    for code in ["US002", "US003", "US004", "US005", "US006", "US013"] {
        assert!(raised(&busy, code).is_empty(), "{code}");
        let mut one_run = busy.clone();
        one_run[1].uptime_s = 9 * 86_400;
        assert!(!raised(&one_run, code).is_empty(), "{code} in one run");
    }
}

#[test]
fn a_counter_that_went_down_is_not_a_quiet_counter() {
    let history = between(UNUSED_INDEX_SPAN_MIN_S, |start, end| {
        start.indexes = vec![index("Hot", "ByOther", 90_000)];
        end.indexes = vec![index("Hot", "ByOther", 60_000)];
    });
    assert!(raised(&history, "US001").is_empty());
    let history = between(RATE_SPAN_MIN_S, |start, end| {
        start.tables = vec![table("Hot", 0)];
        start.tables[0].creates = Some(9_000_000);
        end.tables = vec![table("Hot", 5_000_000)];
    });
    assert!(raised(&history, "US003").is_empty());
}
