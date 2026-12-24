//! Migrations between two schema images.

use oxabl_schema_api::{Migration, MigrationScript, RenameHint, SchemaChanges, VersionRef};
use oxabl_schema_image::Image;

/// One side of a migration.
#[derive(Debug, Clone, Copy)]
pub struct Side<'i> {
    pub name: &'i VersionRef,
    pub image: &'i Image,
}

/// One file of an exported migration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleFile {
    /// A relative path with `/`.
    pub path: String,
    pub text: String,
}

/// The changes from one image to another.
#[must_use]
pub fn changes(_from: &Image, _to: &Image, _renames: &[RenameHint]) -> SchemaChanges {
    SchemaChanges::default()
}

/// Plans the migration. `scripts` replace the generated scripts of the same name.
#[must_use]
pub fn plan(
    from: Side<'_>,
    to: Side<'_>,
    renames: &[RenameHint],
    scripts: &[MigrationScript],
) -> Migration {
    Migration {
        from: from.name.clone(),
        to: to.name.clone(),
        renames: renames.to_vec(),
        up: String::new(),
        down: None,
        sections: Vec::new(),
        scripts: scripts.to_vec(),
        risks: Vec::new(),
        blockers: Vec::new(),
    }
}

/// The files of a migration that a person can review and run without the app.
#[must_use]
pub fn bundle(_migration: &Migration) -> Vec<BundleFile> {
    Vec::new()
}
