use std::collections::BTreeSet;

use oxabl_schema_advise::{
    Evidence, FORECAST_SAMPLES_MIN, RATE_SPAN_MIN_S, RULES, UNUSED_INDEX_SPAN_MIN_S, findings,
    forecasts,
};
use oxabl_schema_api::{
    Activity, AreaSize, DatabaseFacts, Finding, ForecastPoint, IndexActivity, LockWait, Session,
    TableActivity, TableSize, Telemetry,
};

use crate::common::Df;
use crate::schema::{dirty, tidy};

const DAY_S: u64 = 86_400;
const DAY_MS: i64 = 86_400_000;

fn table_activity(table: &str, reads: u64, creates: u64) -> TableActivity {
    TableActivity {
        table: table.into(),
        reads: Some(reads),
        creates: Some(creates),
        ..TableActivity::default()
    }
}

fn index_activity(
    table: &str,
    index: &str,
    reads: u64,
    creates: u64,
    splits: u64,
) -> IndexActivity {
    IndexActivity {
        table: table.into(),
        index: index.into(),
        reads: Some(reads),
        creates: Some(creates),
        deletes: Some(0),
        splits: Some(splits),
    }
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

fn size(table: &str, area: &str, records: u64) -> TableSize {
    TableSize {
        table: table.into(),
        area: Some(area.into()),
        records: Some(records),
    }
}

/// A quiet database at `day`, restarted `restarted_days` ago.
pub fn calm(day: u64, restarted_days: u64) -> Telemetry {
    let up = restarted_days * DAY_S;
    let growth = day * 1_000;
    Telemetry {
        taken_ms: i64::try_from(day).unwrap_or(0) * DAY_MS,
        uptime_s: up,
        activity: Activity {
            logical_reads: growth * 1_000,
            disk_reads: growth,
            record_locks: growth,
            ..Activity::default()
        },
        tables: vec![table_activity("Customer", growth, growth)],
        indexes: vec![index_activity("Customer", "Pk", growth, growth, 0)],
        areas: vec![area("Data", 7, 100 + day, 64, 8)],
        sizes: vec![size("Customer", "Data", 1_000)],
        sequences: vec![("NextCustNum".into(), 1_000)],
        ..Telemetry::default()
    }
}

pub fn busy_end() -> Telemetry {
    let mut end = calm(10, 10);
    end.activity = Activity {
        logical_reads: 2_000_000,
        disk_reads: 200_000,
        record_locks: 10_000,
        record_waits: 500,
        ..Activity::default()
    };
    end.tables = vec![
        table_activity("Dup", 5_000_000, 10),
        table_activity("Many", 200_000, 5),
        table_activity("Memo", 1_000_000, 100_000),
    ];
    end.indexes = vec![
        index_activity("Dormant", "Old", 0, 0, 0),
        index_activity("Many", "Pk", 190_000, 5, 0),
        index_activity("Many", "ByF2", 5_000, 10_000, 2_000),
    ];
    end.areas = vec![
        area("Data", 7, 950, 64, 8),
        area("Sparse", 8, 1_000, 256, 8),
        area("Packed", 9, 1_000, 32, 8),
        area("Legacy", 10, 10, 64, 1),
    ];
    end.sizes = vec![
        size("Sparse1", "Sparse", 50_000),
        size("Packed1", "Packed", 32_000),
    ];
    end.sessions = vec![Session {
        number: 1,
        user: "batch".into(),
        kind: "batch".into(),
        waits_for: None,
        transaction_s: Some(1_200),
    }];
    end.lock_waits = vec![LockWait {
        table: "Dup".into(),
        user: "web".into(),
        flags: "SHARE".into(),
    }];
    end.sequences = vec![("NextCustNum".into(), 2_000_000_000)];
    end
}

pub fn busy_start() -> Telemetry {
    let mut start = calm(0, 10);
    start.tables = vec![
        table_activity("Dup", 0, 0),
        table_activity("Many", 0, 0),
        table_activity("Memo", 0, 0),
    ];
    start.indexes = vec![
        index_activity("Dormant", "Old", 0, 0, 0),
        index_activity("Many", "Pk", 0, 0, 0),
        index_activity("Many", "ByF2", 0, 0, 0),
    ];
    start.areas = Vec::new();
    start.sizes = Vec::new();
    start
}

fn measured_findings(history: &[Telemetry], facts: Option<&DatabaseFacts>) -> Vec<Finding> {
    findings(Evidence {
        image: &dirty(),
        facts,
        history,
    })
    .into_iter()
    .filter(|finding| finding.measured)
    .collect()
}

fn codes(found: &[Finding]) -> BTreeSet<&str> {
    found.iter().map(|finding| finding.code.as_str()).collect()
}

#[test]
fn every_measured_rule_fires_on_a_busy_database() {
    let facts = DatabaseFacts {
        table_range: Some(5),
        index_range: Some(5),
        ..DatabaseFacts::default()
    };
    let found = measured_findings(&[busy_start(), busy_end()], Some(&facts));
    let wanted: BTreeSet<&str> = RULES
        .iter()
        .filter(|rule| rule.measured)
        .map(|rule| rule.code)
        .collect();
    assert_eq!(codes(&found), wanted);
    let range = found.iter().find(|finding| finding.code == "US015");
    assert!(range.is_some_and(|finding| finding.advice.contains("-tablerangesize")));
    let unused = found.iter().find(|finding| finding.code == "US001");
    assert!(unused.is_some_and(|finding| finding.advice.contains("10 days")));
}

#[test]
fn an_area_that_grows_is_not_full_and_has_no_limit() {
    let mut end = busy_end();
    for area in &mut end.areas {
        area.grows = Some(true);
    }
    let found = measured_findings(&[busy_start(), end], None);
    assert!(!codes(&found).contains("US007"), "{:?}", codes(&found));
    let mut history = growing(6, 100, 2_000);
    for sample in &mut history {
        for area in &mut sample.areas {
            area.grows = Some(true);
        }
    }
    let forecasts = forecast_of(&history);
    let data = forecasts.iter().find(|f| f.title.contains("Data"));
    assert!(data.is_some_and(|f| f.limit.is_none() && f.limit_at_ms.is_none()));
}

#[test]
fn a_calm_database_raises_nothing() {
    let history: Vec<Telemetry> = (0..10).map(|day| calm(day, day + 1)).collect();
    let facts = DatabaseFacts {
        table_range: Some(500),
        index_range: Some(500),
        ..DatabaseFacts::default()
    };
    let found = measured_findings(&history, Some(&facts));
    assert_eq!(found, Vec::<Finding>::new());
    let tidy = findings(Evidence {
        image: &tidy(),
        facts: Some(&facts),
        history: &history,
    });
    assert_eq!(tidy, Vec::<Finding>::new());
}

#[test]
fn counters_are_read_since_the_last_restart() {
    let mut before = calm(0, 20);
    before.activity.logical_reads = 50_000_000;
    let mut restarted = calm(8, 1);
    restarted.activity.logical_reads = 0;
    restarted.activity.disk_reads = 0;
    let mut after = calm(9, 2);
    after.activity.logical_reads = 1_000_000;
    after.activity.disk_reads = 500_000;
    let found = measured_findings(&[before.clone(), restarted, after], None);
    assert!(codes(&found).contains("US006"));
    let across = measured_findings(&[before, calm(9, 1)], None);
    assert!(!codes(&across).contains("US006"));
}

#[test]
fn short_windows_say_nothing_about_rates_or_unused_indexes() {
    const { assert!(RATE_SPAN_MIN_S < UNUSED_INDEX_SPAN_MIN_S) };
    let mut start = busy_start();
    start.taken_ms = 0;
    let mut end = busy_end();
    end.taken_ms = 600_000;
    end.uptime_s = start.uptime_s + 600;
    let found = measured_findings(&[start.clone(), end.clone()], None);
    for code in [
        "US001", "US002", "US003", "US004", "US005", "US006", "US013",
    ] {
        assert!(!codes(&found).contains(code), "{code}");
    }
    end.taken_ms = 2 * 3_600_000;
    end.uptime_s = start.uptime_s + 7_200;
    let hour = measured_findings(&[start, end], None);
    assert!(codes(&hour).contains("US006"));
    assert!(!codes(&hour).contains("US001"));
}

pub fn growing(days: u64, per_day: u64, limit: u64) -> Vec<Telemetry> {
    (0..=days)
        .map(|day| {
            let mut sample = calm(day, day + 1);
            sample.areas = vec![AreaSize {
                total_blocks: limit,
                used_blocks: 500 + per_day * day,
                ..area("Data", 7, 0, 64, 8)
            }];
            sample.sequences = vec![(
                "NextCustNum".into(),
                i64::try_from(day * 100_000_000).unwrap_or(0),
            )];
            sample
        })
        .collect()
}

pub fn forecast_of(history: &[Telemetry]) -> Vec<oxabl_schema_api::Forecast> {
    forecasts(Evidence {
        image: &dirty(),
        facts: None,
        history,
    })
}

#[test]
fn a_growing_area_has_a_date_of_its_limit() {
    let history = growing(6, 100, 2_000);
    let found = forecast_of(&history);
    let area = found.iter().find(|f| f.title.contains("Data"));
    let Some(area) = area else {
        panic!("the area is forecast")
    };
    assert_eq!(area.limit, Some(2_000));
    assert_eq!(area.measured.len(), 7);
    let limit_at = area.limit_at_ms.unwrap_or(0);
    let expected = 15 * DAY_MS;
    assert!((limit_at - expected).abs() < DAY_MS / 24, "{limit_at}");
    assert_eq!(
        area.measured.last(),
        Some(&ForecastPoint {
            at_ms: 6 * DAY_MS,
            value: 1_100
        })
    );
    let creates = found.iter().find(|f| f.title.contains("customer"));
    assert!(creates.is_some_and(|f| f.limit.is_none()));
}

#[test]
fn a_sequence_that_feeds_an_integer_key_is_forecast_to_the_integer_limit() {
    let found = forecast_of(&growing(6, 100, 2_000));
    let Some(sequence) = found.iter().find(|f| f.title.contains("NextCustNum")) else {
        panic!("the sequence is forecast")
    };
    assert_eq!(sequence.limit, Some(u64::from(i32::MAX.unsigned_abs())));
    assert!(sequence.limit_at_ms.is_some_and(|at| at > 6 * DAY_MS));
}

#[test]
fn a_wide_sequence_that_feeds_an_integer_key_is_forecast_to_the_integer_limit() {
    let mut df = Df::default();
    df.sequence(
        "NextCustNum",
        "  INITIAL 1\n  INCREMENT 1\n  CYCLE-ON-LIMIT no\n  MIN-VAL 1\n  MAX-VAL 9999999999",
    );
    df.table("Customer", "  AREA \"Data\"");
    df.field(
        "Customer",
        "CustNum",
        "integer",
        "  FORMAT \"->,>>>,>>9\"\n  INITIAL \"0\"\n  MAX-WIDTH 4",
    );
    df.index(
        "Customer",
        "Pk",
        "  AREA \"Idx\"\n  UNIQUE\n  PRIMARY",
        &["CustNum"],
    );
    let found = forecasts(Evidence {
        image: &df.image(),
        facts: None,
        history: &growing(6, 100, 2_000),
    });
    let Some(sequence) = found.iter().find(|f| f.title.contains("NextCustNum")) else {
        panic!("the sequence is forecast")
    };
    assert_eq!(sequence.limit, Some(u64::from(i32::MAX.unsigned_abs())));
}

#[test]
fn a_forecast_needs_samples_and_time_and_growth() {
    let few = growing(6, 100, 2_000);
    const { assert!(FORECAST_SAMPLES_MIN > 4) };
    assert_eq!(forecast_of(&few[..4]), Vec::new());
    let mut hours: Vec<Telemetry> = growing(6, 100, 2_000);
    for (at, sample) in hours.iter_mut().enumerate() {
        sample.taken_ms = i64::try_from(at).unwrap_or(0) * 3_600_000;
    }
    assert_eq!(forecast_of(&hours), Vec::new());
    let flat = growing(6, 0, 2_000);
    let found = forecast_of(&flat);
    assert!(found.iter().all(|f| !f.title.contains("Data")));
    assert_eq!(forecast_of(&[]), Vec::new());
}
