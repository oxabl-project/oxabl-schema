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

/// An image read once, for every question that the advice asks of it.
///
/// Reading is most of the cost of a large schema. A caller that asks more
/// than once of the same image keeps its `Reading`, for example by the digest
/// of the image.
pub struct Reading {
    model: model::Model,
    table_findings: Vec<Finding>,
}

impl Reading {
    /// Reads the image and checks each table, on several threads.
    #[must_use]
    pub fn new(image: &Image) -> Reading {
        let model = model::Model::checked(image, &check_table);
        let table_findings = model.table_findings();
        Reading {
            model,
            table_findings,
        }
    }

    /// The reading of `image`, which reads again only the tables and
    /// sequences whose text this reading did not read. It answers as
    /// [`Reading::new`] of the same image does.
    #[must_use]
    pub fn updated(&self, image: &Image) -> Reading {
        let model = self.model.updated(image, &check_table);
        let table_findings = model.table_findings();
        Reading {
            model,
            table_findings,
        }
    }

    /// The tables and sequences that building this reading read: the work it took.
    #[must_use]
    pub fn objects_read(&self) -> usize {
        self.model.objects_read()
    }

    /// Every finding, the most serious first.
    #[must_use]
    pub fn findings(&self, facts: Option<&DatabaseFacts>, history: &[Telemetry]) -> Vec<Finding> {
        let tables = self.model.tables();
        let sequences = self.model.sequences();
        let mut out = self.table_findings.clone();
        area::check_all(&tables, &mut out);
        field::check_all(&tables, &mut out);
        name::check_all(&tables, &sequences, &mut out);
        sequence::check_all(&tables, &sequences, &mut out);
        let measured = usage::Evidence {
            tables: &tables,
            sequences: &sequences,
            facts,
            history,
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

    /// When a measured series meets its limit.
    ///
    /// A series needs [`FORECAST_SAMPLES_MIN`] measurements over at least
    /// [`FORECAST_SPAN_MIN_MS`]. Only a series that grows is forecast.
    #[must_use]
    pub fn forecasts(&self, facts: Option<&DatabaseFacts>, history: &[Telemetry]) -> Vec<Forecast> {
        let tables = self.model.tables();
        let sequences = self.model.sequences();
        let measured = usage::Evidence {
            tables: &tables,
            sequences: &sequences,
            facts,
            history,
        };
        forecast::forecasts(&measured)
    }

    /// Likely joins between tables, the most certain first.
    ///
    /// At most [`RELATIONS_MAX`].
    #[must_use]
    pub fn relations(&self) -> Vec<Relation> {
        relation::relations(&self.model.tables())
    }
}

/// Every finding, the most serious first.
#[must_use]
pub fn findings(evidence: Evidence<'_>) -> Vec<Finding> {
    Reading::new(evidence.image).findings(evidence.facts, evidence.history)
}

fn check_table(table: &oxabl_schema::Table, out: &mut Vec<Finding>) {
    area::check(table, out);
    index::check(table, out);
    field::check(table, out);
    name::check(table, out);
    security::check(table, out);
}

/// When a measured series meets its limit. See [`Reading::forecasts`].
#[must_use]
pub fn forecasts(evidence: Evidence<'_>) -> Vec<Forecast> {
    Reading::new(evidence.image).forecasts(evidence.facts, evidence.history)
}

/// Likely joins between tables, the most certain first. See [`Reading::relations`].
#[must_use]
pub fn relations(image: &Image) -> Vec<Relation> {
    Reading::new(image).relations()
}
