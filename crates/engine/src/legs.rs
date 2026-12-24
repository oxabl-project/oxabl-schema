use std::collections::HashMap;

use oxabl_schema_api::{Failure, FailureKind, RiskLevel, VersionId, VersionRef};
use oxabl_schema_image::Image;
use oxabl_schema_migrate::{Side, plan};

use crate::Leg;
use crate::schema::{SchemaSide, storage};

/// The most versions that one apply or simulation runs.
pub const LEGS_MAX: usize = 256;

/// A version and the version before it.
type Step = (VersionId, Option<VersionId>);

fn image_ref(version: Option<VersionId>) -> VersionRef {
    version.map_or(VersionRef::Empty, VersionRef::Version)
}

impl SchemaSide {
    /// The versions after `from` up to `to`, oldest first, when `from` comes
    /// before `to`; `None` when it does not.
    fn chain(&self, from: Option<VersionId>, to: VersionId) -> Result<Option<Vec<Step>>, Failure> {
        let parents: HashMap<VersionId, Option<VersionId>> = self
            .work()?
            .store()
            .versions()
            .into_iter()
            .map(|info| (info.id, info.parent))
            .collect();
        if !parents.contains_key(&to) {
            return Err(Failure::new(
                FailureKind::NotFound,
                format!("There is no version {}.", to.0),
            ));
        }
        let mut chain = Vec::new();
        let mut at = Some(to);
        for _ in 0..=LEGS_MAX {
            if at == from {
                chain.reverse();
                return Ok(Some(chain));
            }
            let Some(id) = at else {
                return Ok(None);
            };
            let parent = parents.get(&id).copied().flatten();
            chain.push((id, parent));
            at = parent;
        }
        Err(Failure::new(
            FailureKind::Invalid,
            format!("Apply at most {LEGS_MAX} versions at once."),
        ))
    }

    /// The migration of each version from `from` to `to`, and why they must
    /// not run, if they must not.
    pub fn legs(
        &mut self,
        from: Option<VersionId>,
        to: VersionId,
    ) -> Result<(Vec<Leg>, Option<String>), Failure> {
        let steps = self.chain(from, to)?.unwrap_or_else(|| vec![(to, from)]);
        let mut legs = Vec::with_capacity(steps.len());
        let mut problem = None;
        for (version, before) in steps {
            let (leg, saved) = self.leg(version, before)?;
            if problem.is_none() {
                problem = gate(&leg, saved || version == to);
            }
            legs.push(leg);
        }
        Ok((legs, problem))
    }

    /// The migration of one version, and whether a person saved it.
    fn leg(
        &mut self,
        version: VersionId,
        before: Option<VersionId>,
    ) -> Result<(Leg, bool), Failure> {
        let from = match before {
            Some(id) => self.version_image(id)?,
            None => Image::default(),
        };
        let to = self.version_image(version)?;
        let stored = self.work()?.store().migration(version).map_err(storage)?;
        let saved = stored.is_some();
        let stored = stored.unwrap_or_default();
        let migration = plan(
            Side {
                name: &image_ref(before),
                image: &from,
            },
            Side {
                name: &VersionRef::Version(version),
                image: &to,
            },
            &stored.renames,
            &stored.scripts,
        );
        let leg = Leg {
            version,
            from_version: before,
            migration,
            from,
            to,
        };
        Ok((leg, saved))
    }
}

/// Why the migration of a version must not run. A plan that a person did not
/// save must not lose data.
fn gate(leg: &Leg, saved: bool) -> Option<String> {
    let version = leg.version.0;
    if let Some(blocker) = leg.migration.blockers.first() {
        return Some(format!(
            "Version {version}: a .df file cannot make this change: {blocker}."
        ));
    }
    let loss = leg
        .migration
        .risks
        .iter()
        .find(|risk| risk.level == RiskLevel::DataLoss);
    match loss {
        Some(risk) if !saved => Some(format!(
            "Version {version} has no saved migration, and its plan may lose data: {}. Save a migration for version {version} first.",
            risk.title
        )),
        _ => None,
    }
}
