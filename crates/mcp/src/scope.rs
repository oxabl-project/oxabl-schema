//! The folders that an assistant may read from and write to: the folder of the open project
//! and the folders that the person allowed.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use oxabl_schema_api::{Command, Reply, VersionRef};

use crate::protocol::{self, Call};

/// What a path is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// A file that is read. It must be a regular file.
    ReadFile,
    /// A file that the engine opens and reports when it is not there. If it is there, it must
    /// be a regular file.
    OpenFile,
    /// A file that is written, which may be new.
    WriteFile,
    /// A folder that is written into, which may be new.
    WriteFolder,
}

struct Scope {
    project_folder: Option<PathBuf>,
    project_file: Option<PathBuf>,
    allowed: Vec<PathBuf>,
}

type Visit<'a> = &'a mut dyn FnMut(&mut String, Use) -> Result<(), String>;

/// Whether the command names a path of the computer.
fn names_a_path(command: &Command) -> bool {
    let file = |version: &VersionRef| matches!(version, VersionRef::File(_));
    match command {
        Command::ImportDf { .. }
        | Command::OpenProject { .. }
        | Command::CreateProject { .. }
        | Command::ExportDf { .. }
        | Command::ExportReport { .. }
        | Command::ExportPlan { .. }
        | Command::ExportMigration { .. } => true,
        Command::Summary { version } | Command::Table { version, .. } => file(version),
        Command::Compare { from, to, .. } | Command::PlanMigration { from, to, .. } => {
            file(from) || file(to)
        }
        Command::CloseProject
        | Command::GiveUpChanges
        | Command::Project
        | Command::Find { .. }
        | Command::Relations { .. }
        | Command::Edit { .. }
        | Command::Undo
        | Command::Redo
        | Command::Discard
        | Command::DiscardChange { .. }
        | Command::ImportDatabase
        | Command::Commit { .. }
        | Command::Versions
        | Command::ObjectHistory { .. }
        | Command::Tag { .. }
        | Command::Restore { .. }
        | Command::SaveMigration { .. }
        | Command::Migration { .. }
        | Command::SimulateMigration { .. }
        | Command::ApplyMigration { .. }
        | Command::EndApply { .. }
        | Command::Applied
        | Command::Findings
        | Command::Fix { .. }
        | Command::Forecasts
        | Command::Connections
        | Command::SaveConnection { .. }
        | Command::AddConnection { .. }
        | Command::ReplaceConnection { .. }
        | Command::RemoveConnection { .. }
        | Command::Connect { .. }
        | Command::TestConnection { .. }
        | Command::Disconnect
        | Command::ConnectionState
        | Command::Rows { .. }
        | Command::SearchRows { .. }
        | Command::Measure
        | Command::History { .. }
        | Command::RunScript { .. }
        | Command::StoreStats => false,
    }
}

fn visit_version(version: &mut VersionRef, visit: Visit<'_>) -> Result<(), String> {
    match version {
        VersionRef::File(path) => visit(path, Use::ReadFile),
        _ => Ok(()),
    }
}

fn visit_paths(command: &mut Command, visit: Visit<'_>) -> Result<(), String> {
    match command {
        Command::ImportDf { path } => visit(path, Use::ReadFile),
        Command::OpenProject { path } => visit(path, Use::OpenFile),
        Command::CreateProject { path, df } => {
            visit(path, Use::WriteFile)?;
            df.as_mut().map_or(Ok(()), |df| visit(df, Use::ReadFile))
        }
        Command::ExportDf { version, path } | Command::ExportReport { version, path, .. } => {
            visit(path, Use::WriteFile)?;
            visit_version(version, visit)
        }
        Command::ExportPlan {
            from,
            to,
            directory,
            ..
        } => {
            visit(directory, Use::WriteFolder)?;
            visit_version(from, visit)?;
            visit_version(to, visit)
        }
        Command::ExportMigration { directory, .. } => visit(directory, Use::WriteFolder),
        Command::Summary { version } | Command::Table { version, .. } => {
            visit_version(version, visit)
        }
        Command::Compare { from, to, .. } | Command::PlanMigration { from, to, .. } => {
            visit_version(from, visit)?;
            visit_version(to, visit)
        }
        _ => Ok(()),
    }
}

/// Replaces each path of the command by the path that it leads to, when an assistant may use
/// it, or says what is allowed. `None` when the client went away.
pub fn check(call: &Call<'_>, command: &mut Command) -> Option<Result<(), String>> {
    if !names_a_path(command) {
        return Some(Ok(()));
    }
    let scope = scope_of(call)?;
    Some(visit_paths(command, &mut |path, usage| {
        *path = scope.resolve(path, usage)?;
        Ok(())
    }))
}

fn scope_of(call: &Call<'_>) -> Option<Scope> {
    let reply = protocol::run(call, Command::Project)?;
    let project = match reply {
        Ok(Reply::Project(Some(project))) => Some(project),
        _ => None,
    };
    let project_file = project
        .and_then(|project| std::path::absolute(project.path).ok())
        .and_then(|path| resolve_links(&path));
    let project_folder = project_file
        .as_ref()
        .and_then(|file| file.parent().map(Path::to_path_buf));
    let allowed = call
        .folders
        .iter()
        .filter_map(|folder| real_path(folder).ok())
        .collect();
    Some(Scope {
        project_folder,
        project_file,
        allowed,
    })
}

/// The longest path that Windows takes without the `\\?\` form.
const PATH_CHARS_MAX: usize = 259;

/// The path with every link followed, in the form that a person types. On Windows the system
/// gives `\\?\C:\folder`, which takes no `/` and which no other program shows.
///
/// # Errors
///
/// When the path does not exist or cannot be read.
pub fn real_path(path: &Path) -> std::io::Result<PathBuf> {
    let real = std::fs::canonicalize(path)?;
    if !cfg!(windows) {
        return Ok(real);
    }
    let Some(text) = real.to_str() else {
        return Ok(real);
    };
    let typed = match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(text).to_owned(),
    };
    if typed.chars().count() > PATH_CHARS_MAX {
        return Ok(real);
    }
    Ok(PathBuf::from(typed))
}

/// Whether a `..` follows a part that is not a folder.
fn climbs_from_nowhere(path: &Path) -> bool {
    let mut so_far = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir && !so_far.is_dir() {
            return true;
        }
        so_far.push(part);
    }
    false
}

/// The path with every link followed. The part of the path that does not exist yet is added
/// as it is, so a new file in a folder that is a link leads to the folder behind it. `None`
/// for a path with `..` in the part that does not exist.
fn resolve_links(path: &Path) -> Option<PathBuf> {
    if climbs_from_nowhere(path) {
        return None;
    }
    let mut head = path.to_path_buf();
    let mut tail: Vec<OsString> = Vec::new();
    for _ in 0..=path.components().count() {
        if let Ok(mut real) = real_path(&head) {
            real.extend(tail.iter().rev());
            return Some(real);
        }
        tail.push(head.file_name()?.to_os_string());
        if !head.pop() {
            return None;
        }
    }
    None
}

impl Scope {
    fn resolve(&self, given: &str, usage: Use) -> Result<String, String> {
        if given.trim().is_empty() {
            return Err("The path is empty.".into());
        }
        let wanted = Path::new(given);
        let base = self.project_folder.as_ref().or(self.allowed.first());
        let absolute = match (wanted.is_absolute(), base) {
            (true, _) => wanted.to_path_buf(),
            (false, Some(base)) => base.join(wanted),
            (false, None) => return Err(self.refusal(given)),
        };
        let Some(resolved) = resolve_links(&absolute) else {
            return Err(format!(
                "Give {given} without .. in a part that is not there."
            ));
        };
        let inside = self
            .project_folder
            .iter()
            .chain(&self.allowed)
            .any(|folder| resolved.starts_with(folder));
        if !inside {
            return Err(self.refusal(given));
        }
        self.check_use(given, &resolved, usage)?;
        Ok(resolved.to_string_lossy().into_owned())
    }

    fn check_use(&self, given: &str, resolved: &Path, usage: Use) -> Result<(), String> {
        let metadata = std::fs::metadata(resolved).ok();
        let exists = metadata.is_some();
        let is_file = metadata.as_ref().is_some_and(std::fs::Metadata::is_file);
        let is_folder = metadata.as_ref().is_some_and(std::fs::Metadata::is_dir);
        match usage {
            Use::ReadFile if !is_file => Err(format!("{given} is not a file that can be read.")),
            Use::OpenFile if exists && !is_file => {
                Err(format!("{given} is not a file that can be read."))
            }
            Use::WriteFile if self.project_file.as_deref() == Some(resolved) => {
                Err(format!("{given} is the project file. Give another path."))
            }
            Use::WriteFile if exists && !is_file => Err(format!("{given} is not a file.")),
            Use::WriteFolder if exists && !is_folder => Err(format!("{given} is not a folder.")),
            _ => Ok(()),
        }
    }

    fn refusal(&self, given: &str) -> String {
        let folders: Vec<String> = self
            .project_folder
            .iter()
            .chain(&self.allowed)
            .map(|folder| folder.display().to_string())
            .collect();
        let ask = "The person can allow a folder in Settings, or start the server with \
                   --allow-folder DIR.";
        if folders.is_empty() {
            return format!(
                "{given} cannot be used: no folder is allowed. Open a project first. {ask}"
            );
        }
        format!(
            "{given} is outside the folders that an assistant may use. Use a path inside {}. {ask}",
            folders.join(" or ")
        )
    }
}
