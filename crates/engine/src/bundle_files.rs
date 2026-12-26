use std::path::{Component, Path, PathBuf};

use oxabl_schema_api::{Failure, FailureKind, Migration};
use oxabl_schema_migrate::bundle;

use crate::schema::SchemaSide;
use crate::{PathKind, World};

const MANIFEST: &str = "migration.json";

fn storage(message: String) -> Failure {
    Failure::new(FailureKind::Storage, message)
}

fn another_folder(path: &Path, why: &str) -> Failure {
    let message = format!("{} {why} Choose another folder.", path.display());
    Failure::new(FailureKind::Refused, message)
}

/// The files of a bundle, by their paths inside its folder.
fn files_of(migration: &Migration) -> Result<Vec<(PathBuf, Vec<u8>)>, Failure> {
    bundle(migration)
        .into_iter()
        .map(|file| {
            let path = PathBuf::from(&file.path);
            let plain = path
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
            if !plain {
                let message = "A file name is not plain.";
                return Err(Failure::new(FailureKind::Invalid, message));
            }
            Ok((path, crate::codepage::encode_df(&file.text)?))
        })
        .collect()
}

/// The files that the export in `folder` wrote. None when there is no export.
fn earlier(world: &dyn World, folder: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>, Failure> {
    let manifest = folder.join(MANIFEST);
    let other = || another_folder(&manifest, "is not a file that this app exported.");
    match world.kind(&manifest).map_err(storage)? {
        PathKind::Missing => return Ok(Vec::new()),
        PathKind::File => {}
        PathKind::Link | PathKind::Other => return Err(other()),
    }
    let bytes = world.read(&manifest).map_err(storage)?;
    let migration = serde_json::from_slice(&bytes).map_err(|_| other())?;
    files_of(&migration).map_err(|_| other())
}

/// Refuses a file whose folder inside `folder` is a link: the write would leave `folder`.
fn refuse_link(world: &dyn World, folder: &Path, path: &Path) -> Result<(), Failure> {
    let inside = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    let Some(inside) = inside.map(|parent| folder.join(parent)) else {
        return Ok(());
    };
    if world.kind(&inside).map_err(storage)? == PathKind::Link {
        return Err(another_folder(&inside, "is a link."));
    }
    Ok(())
}

/// The files of an earlier export that the new one does not write. A file that someone changed
/// stops the export, because its text is nowhere else, and so does a file that the new export
/// would replace.
fn stale(
    world: &dyn World,
    folder: &Path,
    files: &[(PathBuf, Vec<u8>)],
) -> Result<Vec<PathBuf>, Failure> {
    let mut stale = Vec::new();
    for (path, bytes) in earlier(world, folder)? {
        let replaced = files.iter().any(|(new, _)| *new == path);
        if replaced && path.as_os_str() == MANIFEST {
            continue;
        }
        if !replaced {
            refuse_link(world, folder, &path)?;
        }
        let full = folder.join(&path);
        let kind = world.kind(&full).map_err(storage)?;
        if kind == PathKind::Missing {
            continue;
        }
        if kind != PathKind::File || world.read(&full).map_err(storage)? != bytes {
            let why = if replaced {
                "is in the new export, and it was changed."
            } else {
                "is not in the new export, and it was changed."
            };
            return Err(another_folder(&full, why));
        }
        if !replaced {
            stale.push(full);
        }
    }
    Ok(stale)
}

impl SchemaSide {
    /// Writes the files of a migration, and removes the ones of an earlier
    /// export that are not part of it.
    pub fn write_bundle(
        &self,
        migration: &Migration,
        directory: &str,
    ) -> Result<Vec<String>, Failure> {
        let folder = Path::new(directory);
        let files = files_of(migration)?;
        let world = self.shared.world();
        for (path, _) in &files {
            refuse_link(&**world, folder, path)?;
        }
        for path in stale(&**world, folder, &files)? {
            world.remove(&path).map_err(storage)?;
        }
        let mut written = Vec::with_capacity(files.len());
        for (path, bytes) in files {
            let full = folder.join(path);
            world.write(&full, &bytes).map_err(storage)?;
            written.push(full.to_string_lossy().into_owned());
        }
        Ok(written)
    }
}
