//! Findings and forecasts for a schema and its measurements.
//!
//! Every rule has a stable code and lives in [`RULES`]. The functions are
//! pure: the same evidence gives the same answer.

mod area;
mod field;
mod forecast;
mod index;
mod model;
mod name;
mod relation;
mod rule;
mod security;
mod sequence;
mod series;
mod text;
mod usage;

use std::cmp::Reverse;

use oxabl_schema_api::{DatabaseFacts, Finding, Forecast, Relation, Telemetry};
use oxabl_schema_image::Image;

pub use forecast::{FORECAST_SAMPLES_MIN, FORECAST_SPAN_MIN_MS};
pub use relation::RELATIONS_MAX;
pub use rule::{RULES, Rule};
pub use series::HISTORY_MAX;
pub use usage::{RATE_SPAN_MIN_S, UNUSED_INDEX_SPAN_MIN_S};

/// The most findings that are returned.
pub const FINDINGS_MAX: usize = 50_000;

/// What the rules read.
#[derive(Debug, Clone, Copy)]
pub struct Evidence<'e> {
    pub image: &'e Image,
    pub facts: Option<&'e DatabaseFacts>,
    /// Measurements of one database, oldest first.
    pub history: &'e [Telemetry],
}

/// Every finding, the most serious first.
#[must_use]
pub fn findings(evidence: Evidence<'_>) -> Vec<Finding> {
    let (model, mut out) = model::Model::checked(evidence.image, &check_table);
    let tables = model.tables();
    let sequences = model.sequences();
    area::check_all(&tables, &mut out);
    field::check_all(&tables, &mut out);
    name::check_all(&tables, &mut out);
    sequence::check_all(&tables, &sequences, &mut out);
    let measured = usage::Evidence {
        tables: &tables,
        sequences: &sequences,
        facts: evidence.facts,
        history: evidence.history,
    };
    usage::check(&measured, &mut out);
    out.sort_by_cached_key(|finding| {
        let object = finding
            .object
            .as_ref()
            .map(|o| (o.table.clone(), o.name.clone()));
        (Reverse(finding.level), finding.code.clone(), object)
    });
    out.truncate(FINDINGS_MAX);
    out
}

fn check_table(table: &oxabl_schema::Table, out: &mut Vec<Finding>) {
    area::check(table, out);
    index::check(table, out);
    field::check(table, out);
    name::check(table, out);
    security::check(table, out);
}

/// When a measured series meets its limit.
///
/// A series needs [`FORECAST_SAMPLES_MIN`] measurements over at least
/// [`FORECAST_SPAN_MIN_MS`]. Only a series that grows is forecast.
#[must_use]
pub fn forecasts(evidence: Evidence<'_>) -> Vec<Forecast> {
    let model = model::Model::of(evidence.image);
    let tables = model.tables();
    let sequences = model.sequences();
    let measured = usage::Evidence {
        tables: &tables,
        sequences: &sequences,
        facts: evidence.facts,
        history: evidence.history,
    };
    forecast::forecasts(&measured)
}

/// Likely joins between tables, the most certain first.
///
/// At most [`RELATIONS_MAX`].
#[must_use]
pub fn relations(image: &Image) -> Vec<Relation> {
    let model = model::Model::of(image);
    relation::relations(&model.tables())
}
