//! Findings and forecasts for a schema and its measurements.

use oxabl_schema_api::{DatabaseFacts, Finding, Forecast, Relation, Telemetry};
use oxabl_schema_image::Image;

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
pub fn findings(_evidence: Evidence<'_>) -> Vec<Finding> {
    Vec::new()
}

/// When a measured series meets its limit.
#[must_use]
pub fn forecasts(_evidence: Evidence<'_>) -> Vec<Forecast> {
    Vec::new()
}

/// Likely joins between tables, the most certain first.
#[must_use]
pub fn relations(_image: &Image) -> Vec<Relation> {
    Vec::new()
}
