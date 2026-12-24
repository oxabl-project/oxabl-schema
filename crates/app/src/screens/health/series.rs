//! Rates and rankings from the stored measurements. A count that the server
//! does not measure stays `None`, never 0.

use oxabl_schema_api::Telemetry;

/// The most rows of a ranking.
pub const TOP_MAX: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub at_ms: i64,
    pub value: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    Reads,
    Writes,
    HitRatio,
    Locks,
}

pub const RATES: [Rate; 4] = [Rate::Reads, Rate::Writes, Rate::HitRatio, Rate::Locks];

impl Rate {
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Rate::Reads => "Record reads per second",
            Rate::Writes => "Record writes per second",
            Rate::HitRatio => "Buffer hit ratio, %",
            Rate::Locks => "Record locks per second",
        }
    }

    #[must_use]
    pub fn short(self) -> &'static str {
        match self {
            Rate::Reads => "Reads",
            Rate::Writes => "Writes",
            Rate::HitRatio => "Hit ratio",
            Rate::Locks => "Locks",
        }
    }
}

fn writes(t: &Telemetry) -> Option<u64> {
    let mut total = None;
    for table in &t.tables {
        for count in [table.creates, table.updates, table.deletes]
            .into_iter()
            .flatten()
        {
            total = Some(total.unwrap_or(0_u64).saturating_add(count));
        }
    }
    total
}

fn grew(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    let (a, b) = (a?, b?);
    b.checked_sub(a)
}

/// The value of one interval, from the counters at its two ends.
fn interval(rate: Rate, a: &Telemetry, b: &Telemetry) -> Option<f64> {
    let seconds = (b.taken_ms - a.taken_ms) as f64 / 1000.0;
    if seconds <= 0.0 || b.uptime_s < a.uptime_s {
        return None;
    }
    let per_second = |d: u64| Some(d as f64 / seconds);
    match rate {
        Rate::Reads => per_second(grew(
            Some(a.activity.record_reads),
            Some(b.activity.record_reads),
        )?),
        Rate::Writes => per_second(grew(writes(a), writes(b))?),
        Rate::Locks => per_second(grew(
            Some(a.activity.record_locks),
            Some(b.activity.record_locks),
        )?),
        Rate::HitRatio => {
            let logical = grew(
                Some(a.activity.logical_reads),
                Some(b.activity.logical_reads),
            )?;
            let disk = grew(Some(a.activity.disk_reads), Some(b.activity.disk_reads))?;
            (logical > 0).then(|| 100.0 * (1.0 - disk.min(logical) as f64 / logical as f64))
        }
    }
}

/// One point for each interval between two measurements, oldest first.
#[must_use]
pub fn rate(history: &[Telemetry], rate: Rate) -> Vec<Point> {
    history
        .windows(2)
        .map(|pair| Point {
            at_ms: pair[1].taken_ms,
            value: interval(rate, &pair[0], &pair[1]),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ranked {
    pub name: String,
    /// `None` when the server does not measure it.
    pub value: Option<u64>,
}

/// The reads of each table over the measurements, in the order of `history`'s last one.
#[must_use]
pub fn table_reads(history: &[Telemetry]) -> Vec<Ranked> {
    let Some(last) = history.last() else {
        return Vec::new();
    };
    let first = history.first().unwrap_or(last);
    last.tables
        .iter()
        .map(|table| {
            let before = first
                .tables
                .iter()
                .find(|t| t.table == table.table)
                .and_then(|t| t.reads);
            let value = match (before, table.reads) {
                (_, None) => None,
                (Some(a), Some(b)) if b >= a && history.len() > 1 => Some(b - a),
                (_, Some(b)) => Some(b),
            };
            Ranked {
                name: table.table.clone(),
                value,
            }
        })
        .collect()
}

/// The reads of each index over the measurements.
#[must_use]
pub fn index_reads(history: &[Telemetry]) -> Vec<Ranked> {
    let Some(last) = history.last() else {
        return Vec::new();
    };
    let first = history.first().unwrap_or(last);
    last.indexes
        .iter()
        .map(|index| {
            let before = first
                .indexes
                .iter()
                .find(|i| i.table == index.table && i.index == index.index)
                .and_then(|i| i.reads);
            let value = match (before, index.reads) {
                (_, None) => None,
                (Some(a), Some(b)) if b >= a && history.len() > 1 => Some(b - a),
                (_, Some(b)) => Some(b),
            };
            Ranked {
                name: format!("{}.{}", index.table, index.index),
                value,
            }
        })
        .collect()
}

/// The measured ones by value, largest first, at most [`TOP_MAX`], and how
/// many were not measured.
#[must_use]
pub fn top(list: &[Ranked]) -> (Vec<Ranked>, usize) {
    let mut measured: Vec<Ranked> = list.iter().filter(|r| r.value.is_some()).cloned().collect();
    measured.sort_by(|a, b| b.value.cmp(&a.value).then_with(|| a.name.cmp(&b.name)));
    measured.truncate(TOP_MAX);
    let missing = list.iter().filter(|r| r.value.is_none()).count();
    (measured, missing)
}

/// `HH:MM:SS` of a time in UTC.
#[must_use]
pub fn clock(at_ms: i64) -> String {
    let seconds = at_ms.div_euclid(1000).rem_euclid(86_400);
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// A value for people: few digits, no false precision.
#[must_use]
pub fn number(value: f64) -> String {
    let whole = value.fract() == 0.0 && value.abs() < 1e15;
    if whole || value >= 100.0 {
        format!("{value:.0}")
    } else if value >= 10.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    }
}
