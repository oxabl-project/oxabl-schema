//! The forecasts at the limits of what they need, and the arithmetic of the date they give.

use oxabl_schema_advise::{Evidence, FORECAST_SAMPLES_MIN, FORECAST_SPAN_MIN_MS, forecasts};
use oxabl_schema_api::{AreaSize, Forecast, TableActivity, Telemetry};
use oxabl_schema_image::Image;

const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 86_400_000;
/// A first measurement that is not at time zero.
const BASE_MS: i64 = 100 * DAY_MS;
/// The farthest date that a forecast gives: 100 years in minutes.
const HORIZON_MINUTES: u64 = 100 * 365 * 24 * 60;

fn area(used: u64, total: u64) -> AreaSize {
    AreaSize {
        name: "Data".into(),
        number: 7,
        total_blocks: total,
        used_blocks: used,
        block_bytes: 8_192,
        records_per_block: 64,
        cluster_blocks: 8,
        grows: Some(false),
    }
}

fn forecast_of(history: &[Telemetry]) -> Vec<Forecast> {
    let image = Image::default();
    forecasts(Evidence {
        image: &image,
        facts: None,
        history,
    })
}

/// `count` measurements `step_ms` apart from `BASE_MS`, where the area holds one block for each
/// minute that has passed.
fn minute_blocks(count: usize, step_ms: i64, total: u64) -> Vec<Telemetry> {
    (0..count)
        .map(|at| {
            let at_ms = BASE_MS + i64::try_from(at).unwrap_or(0) * step_ms;
            let minutes = u64::try_from((at_ms - BASE_MS) / MINUTE_MS).unwrap_or(0);
            Telemetry {
                taken_ms: at_ms,
                uptime_s: 1_000 + u64::try_from(at_ms - BASE_MS).unwrap_or(0) / 1_000,
                areas: vec![area(minutes, total)],
                ..Telemetry::default()
            }
        })
        .collect()
}

#[test]
fn a_forecast_needs_five_measurements_over_three_days() {
    let step = FORECAST_SPAN_MIN_MS / 4;
    let count = FORECAST_SAMPLES_MIN;
    assert_eq!(forecast_of(&minute_blocks(count, step, 1_000_000)).len(), 1);
    assert!(forecast_of(&minute_blocks(count - 1, step, 1_000_000)).is_empty());
    assert!(forecast_of(&minute_blocks(count, step - 1, 1_000_000)).is_empty());
}

#[test]
fn the_date_of_a_limit_comes_from_the_line_of_the_measurements() {
    let history = minute_blocks(5, DAY_MS, 100_000);
    let found = forecast_of(&history);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].title, "Area Data fills up");
    assert_eq!(found[0].limit, Some(100_000));
    assert_eq!(found[0].limit_at_ms, Some(BASE_MS + 100_000 * MINUTE_MS));
    assert_eq!(found[0].measured.len(), 5);
}

#[test]
fn a_limit_a_hundred_years_away_is_a_date_and_one_minute_further_is_none() {
    let at = |total| forecast_of(&minute_blocks(5, DAY_MS, total))[0].limit_at_ms;
    assert_eq!(
        at(HORIZON_MINUTES),
        Some(BASE_MS + i64::try_from(HORIZON_MINUTES).unwrap_or(0) * MINUTE_MS)
    );
    assert_eq!(at(HORIZON_MINUTES + 1), None);
}

#[test]
fn a_limit_that_the_area_has_passed_is_dated_at_the_last_measurement() {
    let history = minute_blocks(5, DAY_MS, 100);
    let found = forecast_of(&history);
    assert_eq!(found[0].limit_at_ms, Some(BASE_MS + 4 * DAY_MS));
}

fn creating(counters: &[(u64, i64, u64)]) -> Vec<Telemetry> {
    counters
        .iter()
        .map(|&(creates, at_days, uptime_days)| Telemetry {
            taken_ms: BASE_MS + at_days * DAY_MS,
            uptime_s: uptime_days * 86_400,
            tables: vec![TableActivity {
                table: "Orders".into(),
                creates: Some(creates),
                ..TableActivity::default()
            }],
            ..Telemetry::default()
        })
        .collect()
}

fn created(history: &[Telemetry]) -> Vec<u64> {
    let found = forecast_of(history);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].title, "orders gets new records");
    found[0].measured.iter().map(|point| point.value).collect()
}

#[test]
fn new_records_add_up_across_restarts_and_resets_of_a_counter() {
    let steady = creating(&[(10, 0, 5), (20, 1, 6), (20, 2, 7), (35, 3, 8), (40, 4, 9)]);
    assert_eq!(created(&steady), [10, 20, 20, 35, 40]);
    let no_uptime = creating(&[(10, 0, 0), (20, 1, 0), (30, 2, 0), (40, 3, 0), (50, 4, 0)]);
    assert_eq!(created(&no_uptime), [10, 20, 30, 40, 50]);
    let restarted_unseen = creating(&[
        (10, 0, 1),
        (20, 9, 2),
        (25, 10, 3),
        (30, 11, 4),
        (31, 12, 5),
    ]);
    assert_eq!(created(&restarted_unseen), [10, 30, 35, 40, 41]);
    let restarted = creating(&[(10, 0, 5), (20, 1, 6), (3, 2, 0), (8, 3, 1), (9, 4, 2)]);
    assert_eq!(created(&restarted), [10, 20, 23, 28, 29]);
    let restarted_high = creating(&[(10, 0, 5), (20, 1, 6), (50, 2, 0), (60, 3, 1), (70, 4, 2)]);
    assert_eq!(created(&restarted_high), [10, 20, 70, 80, 90]);
    let reset = creating(&[(10, 0, 5), (20, 1, 6), (4, 2, 7), (9, 3, 8), (12, 4, 9)]);
    assert_eq!(created(&reset), [10, 20, 24, 29, 32]);
}

#[test]
fn only_the_ten_tables_that_grow_most_are_forecast() {
    let history: Vec<Telemetry> = (0..5_i64)
        .map(|day| Telemetry {
            taken_ms: BASE_MS + day * DAY_MS,
            uptime_s: u64::try_from(day).unwrap_or(0) * 86_400 + 1,
            tables: (0..12_i64)
                .map(|table| TableActivity {
                    table: format!("T{table:02}"),
                    creates: Some(u64::try_from(day * (table + 1) * 10).unwrap_or(0)),
                    ..TableActivity::default()
                })
                .collect(),
            ..Telemetry::default()
        })
        .collect();
    let found = forecast_of(&history);
    let mut titles: Vec<&str> = found.iter().map(|f| f.title.as_str()).collect();
    titles.sort_unstable();
    assert_eq!(titles.len(), 10);
    assert_eq!(titles[0], "t02 gets new records");
    assert_eq!(titles[9], "t11 gets new records");
}
