//! The folders that an assistant may read from and write to: the folder of the open project
//! and the folders that the person allowed.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

use oxabl_schema_api::{Command, Reply, VersionRef};

use crate::path_text::{self, Flavor, Problem, TextPath};
use crate::protocol::{self, Call};
use crate::tools;

/// What a path is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// A `.df` file that is read. It must be a regular file.
    ReadDf,
    /// A project file that the engine opens, or reports when it is not there.
    OpenProject,
    /// A file that is written, which may be new, with one of these extensions.
    Write(&'static [&'static str]),
    /// A folder that is written into: a new one, or one that an export wrote before.
    WriteFolder,
}

/// What a path leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    Other,
}

/// The few calls to the file system that the checks of a path make, after the text of the path
/// was found inside an allowed folder.
pub trait Disk: Send + Sync {
    /// The path with every link followed, in the form that a person types.
    ///
    /// # Errors
    ///
    /// When the path does not exist or cannot be read.
    fn real_path(&self, path: &Path) -> std::io::Result<PathBuf>;

    /// `None` when nothing is there.
    fn kind(&self, path: &Path) -> Option<Kind>;

    /// The first bytes of a regular file, up to the length of `buffer`.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    fn head(&self, path: &Path, buffer: &mut [u8]) -> std::io::Result<usize>;

    /// The names in a folder, at most `limit` and one more.
    ///
    /// # Errors
    ///
    /// When the folder cannot be read.
    fn names(&self, path: &Path, limit: usize) -> std::io::Result<Vec<OsString>>;
}

/// The file system of the computer.
pub struct RealDisk;

impl Disk for RealDisk {
    fn real_path(&self, path: &Path) -> std::io::Result<PathBuf> {
        real_path(path)
    }

    fn kind(&self, path: &Path) -> Option<Kind> {
        let Ok(metadata) = std::fs::metadata(path) else {
            // A link that leads nowhere is there: a write through it lands where it points.
            return std::fs::symlink_metadata(path).ok().map(|_| Kind::Other);
        };
        Some(if metadata.is_file() {
            Kind::File
        } else if metadata.is_dir() {
            Kind::Folder
        } else {
            Kind::Other
        })
    }

    fn head(&self, path: &Path, buffer: &mut [u8]) -> std::io::Result<usize> {
        let file = std::fs::File::open(path)?;
        if !file.metadata()?.is_file() {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        let limit = u64::try_from(buffer.len()).unwrap_or(u64::MAX);
        let mut read = Vec::with_capacity(buffer.len());
        file.take(limit).read_to_end(&mut read)?;
        buffer[..read.len()].copy_from_slice(&read);
        Ok(read.len())
    }

    fn names(&self, path: &Path, limit: usize) -> std::io::Result<Vec<OsString>> {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(path)?.take(limit.saturating_add(1)) {
            names.push(entry?.file_name());
        }
        Ok(names)
    }
}

/// The extensions of the files that each tool writes.
pub const DF: &[&str] = &["df"];
pub const PAGE: &[&str] = &["html", "htm"];
pub const PROJECT: &[&str] = &["oxs"];

/// The names that an export of a migration or a plan writes in its folder.
const BUNDLE_NAMES: [&str; 11] = [
    "README.md",
    "migration.json",
    "up.df",
    "down.df",
    "1-pre-deploy.df",
    "2-trigger.df",
    "3-post-deploy.df",
    "4-offline.df",
    "before",
    "during",
    "after",
];

/// How many first bytes tell a file of the app.
const HEAD_BYTES: usize = 64;

struct Scope<'d> {
    disk: &'d dyn Disk,
    /// Each allowed folder as the person gave it and as it really is.
    folders: Vec<TextPath>,
    /// The allowed folders as the refusal shows them.
    shown: Vec<String>,
    /// The folder of a short path.
    base: Option<TextPath>,
    project_file: Option<TextPath>,
    /// The folders of the app's own settings and data.
    own: Vec<TextPath>,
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
        | Command::ApplyGeneratedMigration { .. }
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

/// Whether a version of the command is the schema of the connected database, which the app
/// reads with a program in the database.
fn names_the_database(command: &Command) -> bool {
    let database = |version: &VersionRef| *version == VersionRef::Database;
    match command {
        Command::Summary { version }
        | Command::Table { version, .. }
        | Command::ExportDf { version, .. }
        | Command::ExportReport { version, .. } => database(version),
        Command::Compare { from, to, .. }
        | Command::PlanMigration { from, to, .. }
        | Command::ExportPlan { from, to, .. } => database(from) || database(to),
        _ => false,
    }
}

fn visit_version(version: &mut VersionRef, visit: Visit<'_>) -> Result<(), String> {
    match version {
        VersionRef::File(path) => visit(path, Use::ReadDf),
        _ => Ok(()),
    }
}

fn visit_paths(command: &mut Command, visit: Visit<'_>) -> Result<(), String> {
    match command {
        Command::ImportDf { path, .. } => visit(path, Use::ReadDf),
        Command::OpenProject { path } => visit(path, Use::OpenProject),
        Command::CreateProject { path, df } => {
            visit(path, Use::Write(PROJECT))?;
            df.as_mut().map_or(Ok(()), |df| visit(df, Use::ReadDf))
        }
        Command::ExportDf { version, path } => {
            visit(path, Use::Write(DF))?;
            visit_version(version, visit)
        }
        Command::ExportReport { version, path, .. } => {
            visit(path, Use::Write(PAGE))?;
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
    if names_the_database(command) && !call.permissions.database {
        return Some(Err(tools::refusal_of("database")));
    }
    if !names_a_path(command) {
        return Some(Ok(()));
    }
    let scope = scope_of(call)?;
    Some(visit_paths(command, &mut |path, usage| {
        *path = scope.resolve(path, usage)?;
        Ok(())
    }))
}

fn text_of(path: &Path) -> Option<TextPath> {
    path_text::absolute(path.to_str()?, None, Flavor::native()).ok()
}

/// The folder as given and as it really is, each when it can be read.
fn both_forms(disk: &dyn Disk, folder: &Path) -> (Option<TextPath>, Option<TextPath>) {
    let real = disk.real_path(folder).ok();
    (text_of(folder), real.as_deref().and_then(text_of))
}

fn scope_of<'d>(call: &Call<'d>) -> Option<Scope<'d>> {
    let disk = call.disk;
    let reply = protocol::run(call, Command::Project)?;
    let project = match reply {
        Ok(Reply::Project(Some(project))) => Some(project),
        _ => None,
    };
    let given_file = project.and_then(|project| std::path::absolute(project.path).ok());
    let real_file = given_file
        .as_deref()
        .and_then(|file| resolve_links(disk, file));
    let mut folders = Vec::new();
    let mut shown = Vec::new();
    let mut base = None;
    let project_folders = [given_file.as_deref(), real_file.as_deref()]
        .map(|file| file.and_then(Path::parent).and_then(text_of));
    if let Some(real) = real_file.as_deref().and_then(Path::parent) {
        shown.push(real.display().to_string());
    }
    base = base.or(project_folders[1].clone());
    folders.extend(project_folders.into_iter().flatten());
    for folder in &call.folders {
        let (given, real) = both_forms(disk, folder);
        if let Some(real) = &real {
            shown.push(real.text());
            base = base.or(Some(real.clone()));
        }
        folders.extend([given, real].into_iter().flatten());
    }
    let own = own_folders()
        .iter()
        .flat_map(|folder| {
            let (given, real) = both_forms(disk, folder);
            [given, real].into_iter().flatten()
        })
        .collect();
    Some(Scope {
        disk,
        folders,
        shown,
        base,
        project_file: real_file.as_deref().and_then(text_of),
        own,
    })
}

/// The folders of the app's own settings, data and scratch files, on this system.
fn own_folders() -> Vec<PathBuf> {
    let from = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let home = from("HOME").or_else(|| from("USERPROFILE"));
    let bases = [
        from("APPDATA"),
        from("LOCALAPPDATA"),
        from("XDG_CONFIG_HOME"),
        from("XDG_DATA_HOME"),
        from("XDG_CACHE_HOME"),
        from("XDG_RUNTIME_DIR"),
        home.as_ref().map(|home| home.join(".config")),
        home.as_ref().map(|home| home.join(".local").join("share")),
        home.as_ref().map(|home| home.join(".cache")),
    ];
    bases
        .into_iter()
        .flatten()
        .filter(|base| base.is_absolute())
        .map(|base| base.join("oxabl-schema"))
        .collect()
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

/// The path with every link followed. The part of the path that does not exist yet is added
/// as it is, so a new file in a folder that is a link leads to the folder behind it.
fn resolve_links(disk: &dyn Disk, path: &Path) -> Option<PathBuf> {
    let mut head = path.to_path_buf();
    let mut tail: Vec<OsString> = Vec::new();
    for _ in 0..=path.components().count() {
        if let Ok(mut real) = disk.real_path(&head) {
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

fn has_extension(path: &TextPath, extensions: &[&str]) -> bool {
    let name = path.parts.last().map_or("", String::as_str);
    name.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty()
            && extensions
                .iter()
                .any(|wanted| extension.eq_ignore_ascii_case(wanted))
    })
}

/// Whether the first bytes are those of a file that the app writes with this extension.
fn written_by_the_app(head: &[u8], extension: &str) -> bool {
    let text = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
    let start = text.iter().position(|byte| !byte.is_ascii_whitespace());
    let Some(text) = start.map(|start| &text[start..]) else {
        return true;
    };
    let begins = |word: &[u8]| {
        text.get(..word.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(word))
    };
    if extension.eq_ignore_ascii_case("df") {
        let words: [&[u8]; 6] = [b"ADD ", b"UPDATE ", b"DROP ", b"RENAME ", b".\n", b".\r\n"];
        return words.into_iter().any(begins);
    }
    let page = ["html", "htm"]
        .iter()
        .any(|page| extension.eq_ignore_ascii_case(page));
    page && begins(b"<!doctype html")
}

impl Scope<'_> {
    fn resolve(&self, given: &str, usage: Use) -> Result<String, String> {
        if given.trim().is_empty() {
            return Err("The path is empty.".into());
        }
        let flavor = Flavor::native();
        let lexical = path_text::absolute(given, self.base.as_ref(), flavor)
            .map_err(|problem| self.problem(given, problem))?;
        self.check_place(given, &lexical, usage)?;
        let real = resolve_links(self.disk, Path::new(&lexical.text()))
            .ok_or_else(|| self.refusal(given))?;
        let real_text = text_of(&real).ok_or_else(|| self.refusal(given))?;
        self.check_place(given, &real_text, usage)?;
        self.check_use(given, &real, &real_text, usage)?;
        Ok(real.to_string_lossy().into_owned())
    }

    /// Checks the place of a path on its text: inside an allowed folder, with no hidden part,
    /// not in a folder of the app, and with an extension that the use allows.
    fn check_place(&self, given: &str, path: &TextPath, usage: Use) -> Result<(), String> {
        let below = self
            .folders
            .iter()
            .find_map(|folder| path.below(folder))
            .ok_or_else(|| self.refusal(given))?;
        if below.iter().any(|part| part.starts_with('.')) {
            return Err(format!(
                "{given} has a part that starts with a dot. An assistant may not use hidden files."
            ));
        }
        if self.own.iter().any(|own| path.below(own).is_some()) {
            return Err(format!(
                "{given} is in a folder of the app's own. Give another path."
            ));
        }
        let extensions = match usage {
            Use::ReadDf => DF,
            Use::OpenProject => PROJECT,
            Use::Write(extensions) => extensions,
            Use::WriteFolder => return Ok(()),
        };
        if !has_extension(path, extensions) {
            return Err(format!(
                "Give a .{} file in place of {given}.",
                extensions.join(" or .")
            ));
        }
        Ok(())
    }

    fn check_use(
        &self,
        given: &str,
        real: &Path,
        real_text: &TextPath,
        usage: Use,
    ) -> Result<(), String> {
        let kind = self.disk.kind(real);
        let unreadable = || format!("{given} is not a file that can be read.");
        match (usage, kind) {
            (Use::ReadDf, Some(Kind::File)) | (Use::OpenProject, Some(Kind::File) | None) => Ok(()),
            (Use::ReadDf | Use::OpenProject, _) => Err(unreadable()),
            (Use::Write(_), _) if self.is_project(real_text) => {
                Err(format!("{given} is the project file. Give another path."))
            }
            (Use::Write(_), None) | (Use::WriteFolder, None) => Ok(()),
            (Use::Write(_), Some(Kind::File)) => self.check_replace(given, real, real_text),
            (Use::Write(_), Some(_)) => Err(format!("{given} is not a file.")),
            (Use::WriteFolder, Some(Kind::Folder)) => self.check_folder(given, real),
            (Use::WriteFolder, Some(_)) => Err(format!("{given} is not a folder.")),
        }
    }

    fn is_project(&self, path: &TextPath) -> bool {
        self.project_file
            .as_ref()
            .and_then(|file| path.below(file))
            .is_some_and(<[String]>::is_empty)
    }

    /// Refuses to replace a file that the app did not write.
    fn check_replace(&self, given: &str, real: &Path, real_text: &TextPath) -> Result<(), String> {
        let name = real_text.parts.last().map_or("", String::as_str);
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        let mut head = [0_u8; HEAD_BYTES];
        let read = self.disk.head(real, &mut head);
        let ours = read.is_ok_and(|count| written_by_the_app(&head[..count], extension));
        if ours {
            return Ok(());
        }
        Err(format!(
            "{given} is there already, and the app did not write it. Give a new name."
        ))
    }

    /// Refuses a folder that holds anything but the files of an earlier export.
    fn check_folder(&self, given: &str, real: &Path) -> Result<(), String> {
        let names = self
            .disk
            .names(real, BUNDLE_NAMES.len())
            .map_err(|_| format!("{given} is a folder that cannot be read."))?;
        let known = names.len() <= BUNDLE_NAMES.len()
            && names
                .iter()
                .all(|name| BUNDLE_NAMES.iter().any(|known| name == known));
        let exported = names.is_empty() || names.iter().any(|name| name == "migration.json");
        if known && exported {
            return Ok(());
        }
        Err(format!(
            "{given} holds files that the app did not write. Give a new folder."
        ))
    }

    fn problem(&self, given: &str, problem: Problem) -> String {
        match problem {
            Problem::NoBase | Problem::NoShare | Problem::AboveRoot => self.refusal(given),
            Problem::NoDrive => format!("Give the whole path of {given}, with its drive."),
            Problem::Colon => format!("{given} has a : in a name."),
            Problem::Trailing => format!("{given} has a name that ends with a dot or a space."),
            Problem::TooLong => format!("{given} is too long."),
        }
    }

    fn refusal(&self, given: &str) -> String {
        let ask = "The person can allow a folder in Settings, or start the server with \
                   --allow-folder DIR.";
        if self.shown.is_empty() {
            return format!(
                "{given} cannot be used: no folder is allowed. Open a project first. {ask}"
            );
        }
        format!(
            "{given} is outside the folders that an assistant may use. Use a path inside {}. {ask}",
            self.shown.join(" or ")
        )
    }
}
