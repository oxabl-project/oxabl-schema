use std::collections::HashMap;

use oxabl_schema_api::{Failure, FailureKind, Migration, Risk, RiskLevel, VersionId, VersionRef};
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

    /// Whether `later` is `earlier` or a version after it.
    pub fn reaches(&self, earlier: Option<VersionId>, later: Option<VersionId>) -> bool {
        match later {
            None => earlier.is_none(),
            Some(later) => matches!(self.chain(earlier, later), Ok(Some(_))),
        }
    }

    /// The migration of each version from `from` to `to`, and why they must
    /// not run, if they must not.
    pub fn legs(
        &mut self,
        from: Option<VersionId>,
        to: VersionId,
    ) -> Result<(Vec<Leg>, Option<String>), Failure> {
        let steps = self.chain(from, to)?.ok_or_else(|| backward(from, to))?;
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

/// A run from `from` to a version that does not follow it, which would run
/// a migration backward that nobody reviewed.
fn backward(from: Option<VersionId>, to: VersionId) -> Failure {
    let at = from.map_or_else(
        || "the empty schema".to_string(),
        |id| format!("version {}", id.0),
    );
    Failure::new(
        FailureKind::Refused,
        format!(
            "Version {} does not follow {at}, where the database is. To go back, make a new version with the schema you want, review its migration, and apply it.",
            to.0
        ),
    )
}

/// The first risk of losing data in a migration.
pub fn data_loss(migration: &Migration) -> Option<&Risk> {
    (migration.risks.iter()).find(|risk| risk.level == RiskLevel::DataLoss)
}

/// Why the migration of a version must not run. A plan that a person did not
/// save must not lose data.
fn gate(leg: &Leg, saved: bool) -> Option<String> {
    let version = leg.version.0;
    if let Some(blocker) = leg.migration.blockers.first() {
        return Some(format!("Version {version} cannot run: {blocker}."));
    }
    match data_loss(&leg.migration) {
        Some(risk) if !saved => Some(format!(
            "Version {version} has no saved migration, and its plan may lose data: {}. Read the plan of version {version} on Migration and apply that version by itself first.",
            risk.title
        )),
        _ => None,
    }
}
