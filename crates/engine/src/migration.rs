use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use oxabl_schema_api::{
    ASK_RUN_SCRIPTS, Access, AppliedMigration, Event, Failure, FailureKind, Migration,
    MigrationScript, ObjectKind, ObjectName, RenameHint, Reply, ScriptPhase, SimulationStep,
    VersionId, VersionRef,
};
use oxabl_schema_image::Image;
use oxabl_schema_link::is_object_name;
use oxabl_schema_migrate::{Side, plan};
use oxabl_schema_store::StoredMigration;

use crate::catalog::Parsed;
use crate::connections::{by_connection, world};
use crate::legs::data_loss;
use crate::rows;
use crate::schema::{Answer, Miss, SchemaSide, storage};
use crate::{DatabaseJob, Leg, Record, Run, StoreHandle, lock};

/// What the person said of an apply.
#[derive(Clone, Copy)]
pub struct Agreed<'a> {
    /// Whether a script that started before the app stopped ran.
    pub script_ran: Option<bool>,
    /// The digest of the plan they were shown.
    pub plan: Option<&'a str>,
    /// Whether scripts that the app did not write may run.
    pub foreign: bool,
}

/// The name of the connection, its project file and its record.
type Recorded = (String, StoreHandle, Option<AppliedMigration>);

/// "version 4", or "3 versions, 2 to 4".
fn versions_text(legs: &[Leg]) -> String {
    let last = legs[legs.len() - 1].version.0;
    match legs.len() {
        1 => format!("version {last}"),
        count => format!("{count} versions, {} to {last}", legs[0].version.0),
    }
}

fn refused(message: String) -> Miss {
    Miss::Failure(Failure::new(FailureKind::Refused, message))
}

/// "a, b, c and 2 more".
fn names_text(names: &[String]) -> String {
    const SHOWN_MAX: usize = 5;
    let shown = names[..names.len().min(SHOWN_MAX)].join(", ");
    match names.len().saturating_sub(SHOWN_MAX) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// The most scripts of one migration.
pub const SCRIPTS_MAX: usize = 256;

/// The most tables that a simulation fills with rows.
pub const SIMULATED_TABLES_MAX: usize = 200;

/// The rows that a simulation makes in each table that changes.
pub const SIMULATED_ROWS: u32 = 3;

/// The old name of each table that a hint renames, by its new name. A hint for a field can name
/// its table either way. A name that is the old name of one table and the new name of another is
/// `None`: the plan takes no hint under it, so such a hint must not put away one that it takes.
fn old_table_names<'h>(
    hints: impl Iterator<Item = &'h RenameHint>,
) -> HashMap<String, Option<String>> {
    let mut old = HashSet::new();
    let mut names = HashMap::new();
    for hint in hints.filter(|hint| hint.object.kind == ObjectKind::Table) {
        let from = hint.object.name.to_ascii_lowercase();
        if old.insert(from.clone()) {
            names
                .entry(hint.new_name.to_ascii_lowercase())
                .or_insert(Some(from));
        }
    }
    for (new, from) in &mut names {
        if old.contains(new) {
            *from = None;
        }
    }
    names
}

/// The renames that a person answered, and those that the version holds for objects that they do
/// not name. An object has one rename: the first one.
fn with_stored(answered: &[RenameHint], stored: &[RenameHint]) -> Vec<RenameHint> {
    let old_names = old_table_names(answered.iter().chain(stored));
    let place = |object: &ObjectName| {
        let table = object.table.as_deref().map(str::to_ascii_lowercase);
        let old = table.as_ref().and_then(|name| old_names.get(name));
        match old {
            Some(Some(old)) => (object.kind, Some(old.clone()), true),
            Some(None) => (object.kind, table, false),
            None => (object.kind, table, true),
        }
    };
    let mut from = HashSet::new();
    let mut to = HashSet::new();
    let mut all = Vec::with_capacity(answered.len() + stored.len());
    for hint in answered.iter().chain(stored) {
        let old = (place(&hint.object), hint.object.name.to_ascii_lowercase());
        let new = (place(&hint.object), hint.new_name.to_ascii_lowercase());
        if from.contains(&old) || to.contains(&new) {
            continue;
        }
        from.insert(old);
        to.insert(new);
        all.push(hint.clone());
    }
    all
}

impl SchemaSide {
    pub fn plan(&mut self, from: &VersionRef, to: &VersionRef, renames: &[RenameHint]) -> Answer {
        let from_image = self.resolve(from)?;
        let to_image = self.resolve(to)?;
        let stored = match to {
            VersionRef::Version(id) => self.stored(*id)?,
            _ => StoredMigration::default(),
        };
        let renames = with_stored(renames, &stored.renames);
        let migration = plan(
            Side {
                name: from,
                image: &from_image,
            },
            Side {
                name: to,
                image: &to_image,
            },
            &renames,
            &stored.scripts,
        );
        Ok(Reply::Migration(Box::new(digested(migration)?)))
    }

    /// The renames and scripts that a project kept with `version`. A script
    /// that it kept as generated is the text of the app of its time, so the
    /// plan writes it again.
    fn stored(&mut self, version: VersionId) -> Result<StoredMigration, Failure> {
        let stored = self.work()?.store().migration(version).map_err(storage)?;
        let mut stored = stored.unwrap_or_default();
        stored.scripts.retain(|script| !script.generated);
        Ok(stored)
    }

    /// The version before `version`, or the empty schema for the first one.
    fn parent_of(&self, version: VersionId) -> Result<VersionRef, Failure> {
        let versions = self.work()?.store().versions();
        let info = versions
            .iter()
            .find(|info| info.id == version)
            .ok_or_else(|| {
                Failure::new(
                    FailureKind::NotFound,
                    format!("There is no version {}.", version.0),
                )
            })?;
        Ok(info.parent.map_or(VersionRef::Empty, VersionRef::Version))
    }

    fn version_migration(
        &mut self,
        version: VersionId,
    ) -> Result<(Migration, Image, Image), Failure> {
        let from = self.parent_of(version)?;
        self.migration_between(from, version)
    }

    /// The migration to `version` from `from`, with the scripts and renames of `version`.
    fn migration_between(
        &mut self,
        from: VersionRef,
        version: VersionId,
    ) -> Result<(Migration, Image, Image), Failure> {
        let to = VersionRef::Version(version);
        let from_image = match &from {
            VersionRef::Version(id) => self.version_image(*id)?,
            _ => Image::default(),
        };
        let to_image = self.version_image(version)?;
        let stored = self.stored(version)?;
        let migration = plan(
            Side {
                name: &from,
                image: &from_image,
            },
            Side {
                name: &to,
                image: &to_image,
            },
            &stored.renames,
            &stored.scripts,
        );
        Ok((migration, from_image, to_image))
    }

    /// The scripts, each marked generated only when its text is the one that the app writes.
    fn flagged(
        &mut self,
        version: VersionId,
        scripts: &[MigrationScript],
        renames: &[RenameHint],
    ) -> Result<Vec<MigrationScript>, Failure> {
        let from = self.parent_of(version)?;
        let from_image = match &from {
            VersionRef::Version(id) => self.version_image(*id)?,
            _ => Image::default(),
        };
        let to_image = self.version_image(version)?;
        let planned = plan(
            Side {
                name: &from,
                image: &from_image,
            },
            Side {
                name: &VersionRef::Version(version),
                image: &to_image,
            },
            renames,
            scripts,
        );
        Ok(scripts
            .iter()
            .map(|given| {
                let mut script = given.clone();
                script.generated = planned
                    .scripts
                    .iter()
                    .any(|mine| mine.name == script.name && mine.generated);
                script
            })
            .collect())
    }

    pub fn save_migration(
        &mut self,
        version: VersionId,
        scripts: Option<&[MigrationScript]>,
        renames: Option<&[RenameHint]>,
        events: &mut Vec<Event>,
    ) -> Answer {
        if scripts.is_some_and(|scripts| scripts.len() > SCRIPTS_MAX) {
            return Err(Failure::new(FailureKind::Invalid, "There are too many scripts.").into());
        }
        let held = self.stored(version)?;
        let renames = with_stored(renames.unwrap_or(&held.renames), &[]);
        let scripts = scripts.unwrap_or(&held.scripts);
        let stored = StoredMigration {
            scripts: self.flagged(version, scripts, &renames)?,
            renames,
        };
        self.work()?
            .store()
            .save_migration(version, &stored)
            .map_err(storage)?;
        self.changed(events);
        Ok(Reply::Done)
    }

    pub fn migration(&mut self, version: VersionId) -> Answer {
        let (migration, _, _) = self.version_migration(version)?;
        Ok(Reply::Migration(Box::new(digested(migration)?)))
    }

    pub fn export_migration(&mut self, version: VersionId, directory: &str) -> Answer {
        let (migration, _, _) = self.version_migration(version)?;
        Ok(Reply::Files(self.write_bundle(&migration, directory)?))
    }

    pub fn export_plan(
        &mut self,
        from: &VersionRef,
        to: &VersionRef,
        renames: &[RenameHint],
        directory: &str,
    ) -> Answer {
        let Reply::Migration(mut migration) = self.plan(from, to, renames)? else {
            return Err(Failure::new(FailureKind::Invalid, "There is no plan.").into());
        };
        migration.digest.clear();
        Ok(Reply::Files(self.write_bundle(&migration, directory)?))
    }

    /// The connection, the project file and the record of the connected database.
    fn recorded(&self) -> Result<Option<Recorded>, Failure> {
        let Some(connected) = self.shared.connected() else {
            return Ok(None);
        };
        let connection = connected.connection.name;
        let store = Arc::clone(&self.work()?.store);
        let records = lock(&store).applied().map_err(storage)?;
        let saved = self.shared.world().saved().map_err(world)?;
        let previous = by_connection(&saved, records)
            .into_iter()
            .find(|record| record.connection == connection);
        Ok(Some((connection, store, previous)))
    }

    fn parent_version(&self, version: VersionId) -> Result<Option<VersionId>, Failure> {
        Ok(match self.parent_of(version)? {
            VersionRef::Version(id) => Some(id),
            _ => None,
        })
    }

    /// Where a simulation of `version` starts: where the database is, or
    /// the version before when the database is at `version` or after it.
    fn simulated_from(&mut self, version: VersionId) -> Result<Option<VersionId>, Failure> {
        let previous = self.recorded()?.and_then(|(_, _, previous)| previous);
        let from = match previous {
            Some(record) if record.done && record.to != version => Some(record.to),
            Some(record) if !record.done && record.from != Some(version) => record.from,
            _ => return self.parent_version(version),
        };
        if self.reaches(Some(version), from) {
            return self.parent_version(version);
        }
        Ok(from)
    }

    /// Simulates `version`. `consent` is `Some` when a person lets the
    /// scripts that the app did not write run: the digest of the ones they
    /// were shown. `seen` is the digest of the plan they were shown.
    pub fn simulate(
        &mut self,
        version: VersionId,
        consent: Option<Option<&str>>,
        seen: Option<&str>,
    ) -> Answer {
        if self.shared.connected().is_none() {
            return Err(
                Failure::new(FailureKind::NotConnected, "Connect to a database first.").into(),
            );
        }
        let from = self.simulated_from(version)?;
        let (legs, problem) = self.legs(from, version)?;
        if legs.is_empty() {
            return Err(Failure::new(FailureKind::Invalid, "There is nothing to simulate.").into());
        }
        same_plan(&legs, seen)?;
        let foreign = self.foreign_scripts(&legs)?;
        if !foreign.is_empty() {
            let digest = scripts_digest(&foreign);
            if consent.flatten() != Some(digest.as_str()) {
                let names: Vec<String> = foreign.iter().map(|s| s.name.clone()).collect();
                let failure = Failure::new(
                    FailureKind::Refused,
                    format!(
                        "{ASK_RUN_SCRIPTS}, as programs on this computer with your rights: {}. Read them, then choose to run them.",
                        names_text(&names)
                    ),
                );
                return Err(Miss::Failure(failure.with_consent(digest)));
            }
        }
        let rows = self.rows_script(&legs);
        let run = Box::new(Run {
            version,
            legs,
            problem,
            rows,
            confirm: String::new(),
            record: None,
        });
        Err(Miss::Step(Box::new(DatabaseJob::Simulate(run))))
    }

    /// Applies `version` as far as the person `agreed`: only the plan that they saw, and no
    /// script or trigger program that the app did not write unless they allow it.
    pub fn apply(&mut self, version: VersionId, confirm: &str, agreed: Agreed<'_>) -> Answer {
        let (connection, store, previous) = self.recorded()?.ok_or_else(|| {
            Failure::new(FailureKind::NotConnected, "Connect to a database first.")
        })?;
        let from = match &previous {
            None => self.parent_version(version)?,
            Some(record) if record.done => {
                if record.to == version {
                    return Err(refused(format!(
                        "The database of {connection} is already at version {}.",
                        version.0
                    )));
                }
                Some(record.to)
            }
            Some(record) => record.from,
        };
        let (legs, problem) = self.legs(from, version)?;
        if let Some(stopped) = previous.as_ref().filter(|record| !record.done) {
            if legs.first().map(|leg| leg.version) != Some(stopped.to) {
                return Err(refused(format!(
                    "Version {} stopped in the database of {connection}. Apply it or a later version to finish it.",
                    stopped.to.0
                )));
            }
        }
        if let Some(problem) = problem {
            return Err(refused(format!("{problem} Nothing ran.")));
        }
        if legs.is_empty() {
            return Err(refused(format!(
                "The database of {connection} is already at version {}.",
                version.0
            )));
        }
        same_plan(&legs, agreed.plan)?;
        if agreed.plan.is_none() {
            keeps_data(&legs)?;
        }
        if !agreed.foreign {
            self.only_generated(&legs)?;
        }
        if confirm != connection {
            return Err(refused(format!(
                "Type {connection} to apply {}.",
                versions_text(&legs)
            )));
        }
        let run = Box::new(Run {
            version,
            legs,
            problem: None,
            rows: String::new(),
            confirm: confirm.to_string(),
            record: Some(Record {
                store,
                connection,
                previous,
                script_ran: agreed.script_ran,
            }),
        });
        Err(Miss::Step(Box::new(DatabaseJob::Apply(run))))
    }

    /// Refuses a run that brings a program that the app did not write, as a
    /// script or as a trigger.
    fn only_generated(&mut self, legs: &[Leg]) -> Result<(), Miss> {
        let scripts = self.foreign_scripts(legs)?;
        if !scripts.is_empty() {
            let names: Vec<String> = scripts.into_iter().map(|s| s.name).collect();
            return Err(refused(format!(
                "Applying {} runs scripts that the app did not write: {}. Nothing ran.",
                versions_text(legs),
                names_text(&names)
            )));
        }
        let triggers = self.new_triggers(legs);
        if !triggers.is_empty() {
            return Err(refused(format!(
                "Applying {} makes the database run other trigger programs: {}. Nothing ran.",
                versions_text(legs),
                names_text(&triggers)
            )));
        }
        Ok(())
    }

    /// Ends the migration that stopped in the connected database at
    /// `version`, once the person typed the name of the connection.
    pub fn end_apply(&mut self, version: VersionId, confirm: &str) -> Answer {
        let (connection, store, previous) = self.recorded()?.ok_or_else(|| {
            Failure::new(FailureKind::NotConnected, "Connect to a database first.")
        })?;
        let develop = self.shared.connected().map(|c| c.access) == Some(Access::Develop);
        if !develop {
            return Err(Failure::new(FailureKind::Refused, "This connection is read-only.").into());
        }
        let Some(mut record) = previous.filter(|r| !r.done && r.to == version) else {
            return Err(refused(format!(
                "Version {} did not stop in the database of {connection}.",
                version.0
            )));
        };
        let Some(live) = self.database.clone() else {
            return Err(Miss::Database);
        };
        let wanted = self.version_image(version)?;
        let found = match crate::database::differ(&live, &wanted) {
            Ok(()) => format!("The database has version {}.", version.0),
            Err(differ) => differ,
        };
        if confirm != connection {
            return Err(refused(format!(
                "{found} Type {connection} to end version {} with the database as it is.",
                version.0
            )));
        }
        let now = self.shared.world().now_ms();
        record.steps.push(SimulationStep {
            name: crate::apply::ENDED.to_string(),
            passed: true,
            elapsed_ms: 0,
            message: Some(format!("Ended by you. {found}")),
            version: Some(version),
            todo: None,
        });
        record.done = true;
        record.updated_ms = now;
        record.schema_digest = Some(crate::apply::digest_text(&live.digest()));
        lock(&store).record_applied(&record).map_err(storage)?;
        Ok(Reply::Applied(vec![record]))
    }

    /// The scripts of `legs` that the app did not write: a saved script
    /// whose text is not the text that the app writes for it.
    fn foreign_scripts(&mut self, legs: &[Leg]) -> Result<Vec<MigrationScript>, Failure> {
        let mut foreign = Vec::new();
        for leg in legs {
            let stored = self.stored(leg.version)?;
            if stored.scripts.is_empty() {
                continue;
            }
            let own = plan(
                Side {
                    name: &leg.migration.from,
                    image: &leg.from,
                },
                Side {
                    name: &leg.migration.to,
                    image: &leg.to,
                },
                &stored.renames,
                &[],
            );
            let written = |script: &MigrationScript| {
                own.scripts
                    .iter()
                    .any(|mine| mine.name == script.name && mine.abl == script.abl)
            };
            let runs = |script: &&MigrationScript| {
                leg.migration.scripts.iter().any(|s| s.name == script.name)
            };
            for script in stored.scripts.iter().filter(runs) {
                if !written(script) && !foreign.iter().any(|s: &MigrationScript| s == script) {
                    foreign.push(script.clone());
                }
            }
        }
        Ok(foreign)
    }

    /// An ABL program that makes a few rows in each table that changes.
    fn rows_script(&mut self, legs: &[Leg]) -> String {
        let (from, to) = (&legs[0].from, &legs[legs.len() - 1].to);
        let wanted = rows::wanted(legs);
        let mut head = String::from("DEFINE VARIABLE i AS INTEGER NO-UNDO.\n");
        let mut body = String::from("DO TRANSACTION:\n");
        let keys = from.changed_keys(to);
        let tables = keys
            .iter()
            .filter(|key| key.is_table())
            .filter_map(|key| from.object(key))
            .take(SIMULATED_TABLES_MAX);
        let objects: Vec<_> = tables.cloned().collect();
        for object in objects {
            if let Some(Parsed::Table(table)) = self.caches.catalog.table(&object).as_deref() {
                if !is_object_name(&table.display_name) {
                    continue;
                }
                head.push_str(&format!(
                    "DISABLE TRIGGERS FOR LOAD OF {}.\n",
                    table.display_name
                ));
                rows::write_rows(&mut body, table, &wanted);
            }
        }
        body.push_str("END.\n");
        head + &body
    }
}

/// The digest of what a migration does, whatever names its two sides have.
fn plan_digest(migration: &Migration) -> Result<String, Failure> {
    let plan = Migration {
        from: VersionRef::Empty,
        to: VersionRef::Empty,
        digest: String::new(),
        ..migration.clone()
    };
    let bytes = serde_json::to_vec(&plan)
        .map_err(|error| Failure::new(FailureKind::Invalid, error.to_string()))?;
    Ok(crate::apply::digest_text(&oxabl_schema_image::Digest::of(
        &bytes,
    )))
}

fn digested(mut migration: Migration) -> Result<Migration, Failure> {
    migration.digest = plan_digest(&migration)?;
    Ok(migration)
}

/// Refuses a run whose last migration is not the plan that was `seen`.
fn same_plan(legs: &[Leg], seen: Option<&str>) -> Result<(), Miss> {
    let (Some(leg), Some(seen)) = (legs.last(), seen) else {
        return Ok(());
    };
    if plan_digest(&leg.migration)? == seen {
        return Ok(());
    }
    Err(refused(format!(
        "The migration to version {} is not the plan that you saw. Look at it again. Nothing ran.",
        leg.version.0
    )))
}

/// Refuses a run whose last migration loses data that nobody was shown.
fn keeps_data(legs: &[Leg]) -> Result<(), Miss> {
    let Some(leg) = legs.last() else {
        return Ok(());
    };
    match data_loss(&leg.migration) {
        None => Ok(()),
        Some(risk) => Err(refused(format!(
            "The migration to version {} may lose data: {}, {} Read its plan, then apply that plan. Nothing ran.",
            leg.version.0, risk.object.name, risk.title
        ))),
    }
}

/// The digest of the names, phases and texts of scripts, in their order.
fn scripts_digest(scripts: &[MigrationScript]) -> String {
    let mut bytes = Vec::new();
    for script in scripts {
        let phase = match script.phase {
            ScriptPhase::Before => "before",
            ScriptPhase::During => "during",
            ScriptPhase::After => "after",
        };
        for part in [script.name.as_str(), phase, script.abl.as_str()] {
            bytes.extend_from_slice(&u64::try_from(part.len()).unwrap_or(u64::MAX).to_le_bytes());
            bytes.extend_from_slice(part.as_bytes());
        }
    }
    crate::apply::digest_text(&oxabl_schema_image::Digest::of(&bytes))
}
