use std::path::{Component, Path};
use std::sync::Arc;

use oxabl_schema::{SchemaType, Table};
use oxabl_schema_api::{
    ASK_RUN_SCRIPTS, AppliedMigration, Event, Failure, FailureKind, Migration, MigrationScript,
    RenameHint, Reply, VersionId, VersionRef,
};
use oxabl_schema_image::Image;
use oxabl_schema_migrate::{Side, bundle, plan};
use oxabl_schema_store::StoredMigration;

use crate::catalog::Parsed;
use crate::schema::{Answer, Miss, SchemaSide, storage};
use crate::{DatabaseJob, Leg, Record, Run, StoreHandle, lock};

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

/// The text of a file in the code page that its trailer names, with the
/// count of the trailer for those bytes.
fn encoded(text: &str) -> Result<Vec<u8>, Failure> {
    let Some(name) = crate::codepage::named(text.as_bytes()) else {
        return Ok(text.as_bytes().to_vec());
    };
    let Some(at) = text.rfind("\n.\nPSC\n").map(|at| at + 1) else {
        return crate::codepage::encode(text, Some(&name));
    };
    let mut bytes = crate::codepage::encode(&text[..at], Some(&name))?;
    let count = bytes.len().saturating_add(2);
    bytes.extend_from_slice(format!(".\nPSC\ncpstream={name}\n.\n{count:010}\n").as_bytes());
    Ok(bytes)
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

impl SchemaSide {
    pub fn plan(&mut self, from: &VersionRef, to: &VersionRef, renames: &[RenameHint]) -> Answer {
        let from_image = self.resolve(from)?;
        let to_image = self.resolve(to)?;
        let stored = match to {
            VersionRef::Version(id) => self.stored(*id)?,
            _ => StoredMigration::default(),
        };
        let renames = if renames.is_empty() {
            stored.renames.as_slice()
        } else {
            renames
        };
        let migration = plan(
            Side {
                name: from,
                image: &from_image,
            },
            Side {
                name: to,
                image: &to_image,
            },
            renames,
            &stored.scripts,
        );
        Ok(Reply::Migration(Box::new(migration)))
    }

    fn stored(&mut self, version: VersionId) -> Result<StoredMigration, Failure> {
        let stored = self.work()?.store().migration(version).map_err(storage)?;
        Ok(stored.unwrap_or_default())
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

    pub fn save_migration(
        &mut self,
        version: VersionId,
        scripts: &[MigrationScript],
        renames: &[RenameHint],
        events: &mut Vec<Event>,
    ) -> Answer {
        if scripts.len() > SCRIPTS_MAX {
            return Err(Failure::new(FailureKind::Invalid, "There are too many scripts.").into());
        }
        let stored = StoredMigration {
            renames: renames.to_vec(),
            scripts: scripts.to_vec(),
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
        Ok(Reply::Migration(Box::new(migration)))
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
        let Reply::Migration(migration) = self.plan(from, to, renames)? else {
            return Err(Failure::new(FailureKind::Invalid, "There is no plan.").into());
        };
        Ok(Reply::Files(self.write_bundle(&migration, directory)?))
    }

    fn write_bundle(&self, migration: &Migration, directory: &str) -> Result<Vec<String>, Failure> {
        let mut written = Vec::new();
        for file in bundle(migration) {
            let relative = Path::new(&file.path);
            let plain = relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
            if !plain {
                return Err(Failure::new(
                    FailureKind::Invalid,
                    "A file name is not plain.",
                ));
            }
            let path = Path::new(directory).join(relative);
            self.shared
                .world()
                .write(&path, &encoded(&file.text)?)
                .map_err(|message| Failure::new(FailureKind::Storage, message))?;
            written.push(path.to_string_lossy().into_owned());
        }
        Ok(written)
    }

    /// The connection, the project file and the record of the connected database.
    fn recorded(&self) -> Result<Option<Recorded>, Failure> {
        let Some(connected) = self.shared.connected() else {
            return Ok(None);
        };
        let connection = connected.connection.name;
        let store = Arc::clone(&self.work()?.store);
        let previous = lock(&store)
            .applied()
            .map_err(storage)?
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

    pub fn simulate(&mut self, version: VersionId, run_scripts: bool) -> Answer {
        let previous = self.recorded()?.and_then(|(_, _, previous)| previous);
        let from = match previous {
            Some(record) if record.done && record.to != version => Some(record.to),
            Some(record) if !record.done && record.from != Some(version) => record.from,
            _ => self.parent_version(version)?,
        };
        let (legs, problem) = self.legs(from, version)?;
        if legs.is_empty() {
            return Err(Failure::new(FailureKind::Invalid, "There is nothing to simulate.").into());
        }
        let foreign = self.foreign_scripts(&legs)?;
        if !foreign.is_empty() && !run_scripts && self.shared.connected().is_some() {
            return Err(refused(format!(
                "{ASK_RUN_SCRIPTS}, as programs on this computer with your rights: {}. Read them, then choose to run them.",
                names_text(&foreign)
            )));
        }
        let rows = self.rows_script(&legs[0].from, &legs[legs.len() - 1].to);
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

    pub fn apply(&mut self, version: VersionId, confirm: &str, script_ran: Option<bool>) -> Answer {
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
                script_ran,
            }),
        });
        Err(Miss::Step(Box::new(DatabaseJob::Apply(run))))
    }

    /// The scripts of `legs` that the app did not write: a saved script
    /// whose text is not the text that the app writes for it.
    fn foreign_scripts(&mut self, legs: &[Leg]) -> Result<Vec<String>, Failure> {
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
                if !written(script) && !foreign.contains(&script.name) {
                    foreign.push(script.name.clone());
                }
            }
        }
        Ok(foreign)
    }

    /// An ABL program that makes a few rows in each table that changes.
    fn rows_script(&mut self, from: &Image, to: &Image) -> String {
        let mut abl = String::from("DEFINE VARIABLE i AS INTEGER NO-UNDO.\nDO TRANSACTION:\n");
        let keys = from.changed_keys(to);
        let tables = keys
            .iter()
            .filter(|key| key.is_table())
            .filter_map(|key| from.object(key))
            .take(SIMULATED_TABLES_MAX);
        let objects: Vec<_> = tables.cloned().collect();
        for object in objects {
            if let Some(Parsed::Table(table)) = self.caches.catalog.table(&object).as_deref() {
                write_rows(&mut abl, table);
            }
        }
        abl.push_str("END.\n");
        abl
    }
}

fn write_rows(abl: &mut String, table: &Table) {
    let name = &table.display_name;
    let mut assigns = String::new();
    for field in table.fields.iter().filter(|field| field.extent.is_none()) {
        let value = match field.data_type {
            SchemaType::Character | SchemaType::Longchar => "\"r\" + STRING(i)",
            SchemaType::Integer | SchemaType::Int64 | SchemaType::Decimal => "i",
            SchemaType::Logical => "(i MODULO 2 = 0)",
            SchemaType::Date => "TODAY + i",
            SchemaType::Datetime => "NOW",
            SchemaType::DatetimeTz => "NOW",
            _ => continue,
        };
        assigns.push_str(&format!("\n      {name}.{} = {value}", field.display_name));
    }
    abl.push_str(&format!(
        "  DO i = 1 TO {SIMULATED_ROWS}:\n    CREATE {name}\n      .\n"
    ));
    if !assigns.is_empty() {
        abl.push_str(&format!("    ASSIGN{assigns}.\n"));
    }
    abl.push_str("  END.\n");
}
