use std::collections::HashMap;

use oxabl_schema::Sequence;
use oxabl_schema_api::{Forecast, ForecastPoint, ObjectKind, ObjectName, Telemetry};

use crate::sequence::feeds;
use crate::series::recent;
use crate::usage::Evidence;

/// The fewest measurements that a forecast needs.
pub const FORECAST_SAMPLES_MIN: usize = 5;

/// The shortest time between the first and the last measurement that a forecast needs.
pub const FORECAST_SPAN_MIN_MS: i64 = 3 * 24 * 3_600 * 1_000;

const POINTS_MAX: usize = 500;
const FORECASTS_MAX: usize = 200;
const CREATE_SERIES_MAX: usize = 10;
const MINUTE_MS: i64 = 60_000;
const HORIZON_MINUTES: i128 = 100 * 365 * 24 * 60;

type Series = Vec<(i64, u64)>;

pub(crate) fn forecasts(evidence: &Evidence<'_>) -> Vec<Forecast> {
    let history = recent(evidence.history);
    let mut found = Vec::new();
    found.extend(areas(history));
    found.extend(sequences(evidence, history));
    found.extend(creates(history));
    found.sort_by(|a, b| {
        let key = |f: &Forecast| (f.limit_at_ms.is_none(), f.limit_at_ms, f.title.clone());
        key(a).cmp(&key(b))
    });
    found.truncate(FORECASTS_MAX);
    found
}

fn object(kind: ObjectKind, name: &str) -> ObjectName {
    ObjectName {
        kind,
        table: None,
        name: name.to_string(),
    }
}

fn areas(history: &[Telemetry]) -> Vec<Forecast> {
    let Some(last) = history.last() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for area in &last.areas {
        let series: Series = history
            .iter()
            .filter_map(|sample| {
                let area = sample.areas.iter().find(|a| a.name == area.name)?;
                Some((sample.taken_ms, area.used_blocks))
            })
            .collect();
        if area.grows == Some(true) {
            let title = format!("Area {} grows", area.name);
            found.extend(forecast(title, None, &series, None));
        } else {
            let title = format!("Area {} fills up", area.name);
            found.extend(forecast(title, None, &series, Some(area.total_blocks)));
        }
    }
    found
}

fn sequences(evidence: &Evidence<'_>, history: &[Telemetry]) -> Vec<Forecast> {
    let Some(last) = history.last() else {
        return Vec::new();
    };
    let fed = feeds(evidence.tables, evidence.sequences);
    let mut found = Vec::new();
    for (name, _) in &last.sequences {
        let Some(sequence) = find_sequence(evidence.sequences, name) else {
            continue;
        };
        if sequence.increment.unwrap_or(1) <= 0 {
            continue;
        }
        let feeds_integer = fed.iter().any(|feed| std::ptr::eq(feed.sequence, sequence));
        let integer_limit = feeds_integer.then_some(i64::from(i32::MAX));
        let limit = match (sequence.max_val, integer_limit) {
            (Some(max), Some(integer)) => Some(max.min(integer)),
            (max, integer) => max.or(integer),
        }
        .and_then(|limit| u64::try_from(limit).ok());
        let series: Series = history
            .iter()
            .filter_map(|sample| {
                let (_, value) = sample.sequences.iter().find(|(n, _)| n == name)?;
                Some((sample.taken_ms, u64::try_from(*value).ok()?))
            })
            .collect();
        let title = format!("Sequence {} runs out", sequence.display_name);
        let subject = Some(object(ObjectKind::Sequence, &sequence.display_name));
        found.extend(forecast(title, subject, &series, limit));
    }
    found
}

fn find_sequence<'a>(sequences: &[&'a Sequence], name: &str) -> Option<&'a Sequence> {
    sequences
        .iter()
        .find(|sequence| sequence.display_name.eq_ignore_ascii_case(name))
        .copied()
}

fn creates(history: &[Telemetry]) -> Vec<Forecast> {
    let mut totals: HashMap<String, (u64, u64, Series)> = HashMap::new();
    let mut previous_uptime: Option<u64> = None;
    for sample in history {
        let restarted = previous_uptime.is_some_and(|before| sample.uptime_s < before);
        previous_uptime = Some(sample.uptime_s);
        for table in &sample.tables {
            let Some(count) = table.creates else {
                continue;
            };
            let entry = totals.entry(table.table.to_ascii_lowercase()).or_default();
            let (seen, total, points) = (&mut entry.0, &mut entry.1, &mut entry.2);
            let step = if restarted || count < *seen {
                count
            } else {
                count - *seen
            };
            *seen = count;
            *total = total.saturating_add(step);
            points.push((sample.taken_ms, *total));
        }
    }
    let mut grown: Vec<(String, u64, Series)> = totals
        .into_iter()
        .map(|(name, (_, total, points))| (name, total, points))
        .filter(|(_, total, _)| *total > 0)
        .collect();
    grown.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    grown.truncate(CREATE_SERIES_MAX);
    grown
        .into_iter()
        .filter_map(|(name, _, points)| {
            let title = format!("{name} gets new records");
            let subject = Some(object(ObjectKind::Table, &name));
            forecast(title, subject, &points, None)
        })
        .collect()
}

fn forecast(
    title: String,
    object: Option<ObjectName>,
    series: &Series,
    limit: Option<u64>,
) -> Option<Forecast> {
    let first = series.first()?;
    let last = series.last()?;
    let enough = series.len() >= FORECAST_SAMPLES_MIN
        && last.0.checked_sub(first.0)? >= FORECAST_SPAN_MIN_MS;
    if !enough {
        return None;
    }
    let line = Line::fit(series)?;
    let limit_at_ms = limit.and_then(|limit| line.reaches(limit, last.0));
    Some(Forecast {
        title,
        object,
        measured: thin(series),
        limit,
        limit_at_ms,
    })
}

fn thin(series: &Series) -> Vec<ForecastPoint> {
    let step = series.len().div_ceil(POINTS_MAX).max(1);
    let mut points: Vec<ForecastPoint> = series
        .iter()
        .step_by(step)
        .map(|(at_ms, value)| ForecastPoint {
            at_ms: *at_ms,
            value: *value,
        })
        .collect();
    if let Some((at_ms, value)) = series.last() {
        if points.last().is_none_or(|point| point.at_ms != *at_ms) {
            points.push(ForecastPoint {
                at_ms: *at_ms,
                value: *value,
            });
        }
    }
    points
}

/// The least-squares line of a series that grows, in whole minutes since the first point.
struct Line {
    start_ms: i64,
    start_value: i128,
    count: i128,
    sum_t: i128,
    sum_v: i128,
    num: i128,
    den: i128,
}

impl Line {
    fn fit(series: &Series) -> Option<Line> {
        let (start_ms, start_value) = *series.first()?;
        let start_value = i128::from(start_value);
        let (mut sum_t, mut sum_v, mut sum_tt, mut sum_tv) = (0_i128, 0_i128, 0_i128, 0_i128);
        for (at_ms, value) in series {
            let t = i128::from((at_ms - start_ms) / MINUTE_MS);
            let v = i128::from(*value) - start_value;
            sum_t = sum_t.checked_add(t)?;
            sum_v = sum_v.checked_add(v)?;
            sum_tt = sum_tt.checked_add(t.checked_mul(t)?)?;
            sum_tv = sum_tv.checked_add(t.checked_mul(v)?)?;
        }
        let count = i128::try_from(series.len()).ok()?;
        let num = count
            .checked_mul(sum_tv)?
            .checked_sub(sum_t.checked_mul(sum_v)?)?;
        let den = count
            .checked_mul(sum_tt)?
            .checked_sub(sum_t.checked_mul(sum_t)?)?;
        (num > 0 && den > 0).then_some(Line {
            start_ms,
            start_value,
            count,
            sum_t,
            sum_v,
            num,
            den,
        })
    }

    /// When the line meets `limit`, and not before `not_before_ms`.
    fn reaches(&self, limit: u64, not_before_ms: i64) -> Option<i64> {
        let wanted = i128::from(limit).checked_sub(self.start_value)?;
        let top = wanted
            .checked_mul(self.count)?
            .checked_mul(self.den)?
            .checked_sub(self.den.checked_mul(self.sum_v)?)?
            .checked_add(self.num.checked_mul(self.sum_t)?)?;
        let minutes = top / self.count.checked_mul(self.num)?;
        if minutes > HORIZON_MINUTES {
            return None;
        }
        let ms = i64::try_from(minutes.checked_mul(i128::from(MINUTE_MS))?).ok()?;
        let at = self.start_ms.checked_add(ms)?;
        Some(at.max(not_before_ms))
    }
}
