use std::path::{Component, Path};
use std::sync::Arc;

use oxabl_schema::{SchemaType, Table};
use oxabl_schema_api::{
    Event, Failure, FailureKind, Migration, MigrationScript, RenameHint, Reply, VersionId,
    VersionRef,
};
use oxabl_schema_image::Image;
use oxabl_schema_migrate::{Side, bundle, plan};
use oxabl_schema_store::StoredMigration;

use crate::catalog::Parsed;
use crate::schema::{Answer, Miss, SchemaSide, storage};
use crate::{DatabaseJob, Record, Run, lock};

fn refused(message: String) -> Miss {
    Miss::Failure(Failure::new(FailureKind::Refused, message))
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
        let mut written = Vec::new();
        for file in bundle(&migration) {
            let relative = Path::new(&file.path);
            let plain = relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
            if !plain {
                return Err(Failure::new(FailureKind::Invalid, "A file name is not plain.").into());
            }
            let path = Path::new(directory).join(relative);
            self.shared
                .world()
                .write(&path, file.text.as_bytes())
                .map_err(|message| Failure::new(FailureKind::Storage, message))?;
            written.push(path.to_string_lossy().into_owned());
        }
        Ok(Reply::Files(written))
    }

    fn run_of(&mut self, version: VersionId, confirm: &str) -> Result<Box<Run>, Failure> {
        let (migration, from, to) = self.version_migration(version)?;
        let rows = self.rows_script(&from, &to);
        Ok(Box::new(Run {
            version,
            migration,
            from,
            to,
            rows,
            confirm: confirm.to_string(),
            record: None,
        }))
    }

    pub fn simulate(&mut self, version: VersionId) -> Answer {
        let run = self.run_of(version, "")?;
        Err(Miss::Step(Box::new(DatabaseJob::Simulate(run))))
    }

    pub fn apply(&mut self, version: VersionId, confirm: &str) -> Answer {
        let connected = self.shared.connected().ok_or_else(|| {
            Failure::new(FailureKind::NotConnected, "Connect to a database first.")
        })?;
        let connection = connected.connection.name;
        let store = Arc::clone(&self.work()?.store);
        let previous = lock(&store)
            .applied()
            .map_err(storage)?
            .into_iter()
            .find(|record| record.connection == connection);
        let from = match &previous {
            None => self.parent_of(version)?,
            Some(record) if record.done => {
                if record.to == version {
                    return Err(refused(format!(
                        "The database of {connection} is already at version {}.",
                        version.0
                    )));
                }
                VersionRef::Version(record.to)
            }
            Some(record) => {
                if record.to != version {
                    return Err(refused(format!(
                        "Version {} stopped in the database of {connection}. Apply it again to finish it.",
                        record.to.0
                    )));
                }
                record.from.map_or(VersionRef::Empty, VersionRef::Version)
            }
        };
        let from_version = match from {
            VersionRef::Version(id) => Some(id),
            _ => None,
        };
        let (migration, from_image, to_image) = self.migration_between(from, version)?;
        if let Some(blocker) = migration.blockers.first() {
            return Err(refused(format!(
                "A .df file cannot make this change: {blocker}. Change the version first."
            )));
        }
        let run = Box::new(Run {
            version,
            migration,
            from: from_image,
            to: to_image,
            rows: String::new(),
            confirm: confirm.to_string(),
            record: Some(Record {
                store,
                connection,
                from: from_version,
                previous,
            }),
        });
        Err(Miss::Step(Box::new(DatabaseJob::Apply(run))))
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
