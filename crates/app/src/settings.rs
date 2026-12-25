//! What the app remembers between runs: the look and the recent projects.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use gpui_kit::{App, AppContext as _, Global};
use oxabl_schema_api::RowFilter;
use serde::{Deserialize, Serialize};

use crate::theme::{Appearance, Contrast, SCALE_MAX, SCALE_MIN};

/// The most recent projects that the start screen lists.
pub const RECENT_MAX: usize = 10;
/// The projects whose pins and saved filters the app keeps.
pub const PROJECTS_MAX: usize = 16;
/// The pinned tables of one project.
pub const PINS_MAX: usize = 64;
/// The saved filters of one project.
pub const SAVED_MAX: usize = 32;
/// The conditions of one saved filter.
const CONDITIONS_MAX: usize = oxabl_schema_link::FILTERS_MAX;
/// The longest name of a table, a field or a saved filter, in characters.
pub const NAME_CHARS_MAX: usize = 64;
/// The longest value of a condition, in characters.
const VALUE_CHARS_MAX: usize = oxabl_schema_link::FILTER_CHARS_MAX;
/// The folders that an assistant may use besides the folder of the open project.
pub const FOLDERS_MAX: usize = oxabl_schema_mcp::FOLDERS_MAX;
/// The longest path of an allowed folder, in characters.
pub const FOLDER_CHARS_MAX: usize = 1024;
/// The largest settings file that the app reads. The limits above keep a file
/// that the app wrote far below it.
const FILE_BYTES_MAX: u64 = 2 * 1024 * 1024;
/// The files that do not read which the app keeps beside the settings.
const ASIDE_MAX: u32 = 64;

/// What the person keeps for one project: it is not part of the project file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectPrefs {
    pub path: String,
    /// The pinned tables, in the order that they were pinned.
    pub pinned: Vec<String>,
    pub filters: Vec<SavedFilter>,
}

/// A filter of the rows of a table, with the name that the person gave it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedFilter {
    pub table: String,
    pub name: String,
    pub conditions: Vec<RowFilter>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    pub contrast: Contrast,
    /// The text scale in percent.
    pub scale: u16,
    pub recent: Vec<String>,
    /// Whether the window runs the MCP server.
    pub mcp: bool,
    /// What an assistant may do besides reading, as `edit,database,rows`.
    pub mcp_allow: String,
    /// The folders, besides the folder of the open project, where an assistant may read and
    /// write files.
    pub mcp_folders: Vec<String>,
    /// The projects of the person, the latest first.
    pub projects: Vec<ProjectPrefs>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            appearance: Appearance::System,
            contrast: Contrast::System,
            scale: 100,
            recent: Vec::new(),
            mcp: false,
            mcp_allow: String::new(),
            mcp_folders: Vec::new(),
            projects: Vec::new(),
        }
    }
}

/// What reading the settings file gave.
pub struct Opened {
    pub settings: Settings,
    /// Set when the file did not read: where the app kept it, and what to tell.
    pub notice: Option<String>,
}

impl Settings {
    /// Reads the file. A missing or broken file gives the defaults.
    #[must_use]
    pub fn load(path: Option<&Path>) -> Settings {
        Settings::open(path).settings
    }

    /// Reads the file. A file that does not read is kept under another name,
    /// so that the next write does not replace it.
    #[must_use]
    pub fn open(path: Option<&Path>) -> Opened {
        let Some(path) = path else {
            return Opened {
                settings: Settings::default(),
                notice: None,
            };
        };
        let (settings, notice) = match read_file(path) {
            Read::Missing => (Settings::default(), None),
            Read::Whole(settings) => (settings, None),
            Read::Broken => (Settings::default(), keep_aside(path)),
        };
        Opened {
            settings: settings.clamped(),
            notice,
        }
    }

    fn clamped(mut self) -> Settings {
        self.scale = self.scale.clamp(SCALE_MIN, SCALE_MAX);
        self.recent.truncate(RECENT_MAX);
        self.projects.truncate(PROJECTS_MAX);
        self.projects.iter_mut().for_each(ProjectPrefs::clamp);
        self.mcp_folders
            .retain(|folder| folder.chars().count() <= FOLDER_CHARS_MAX);
        self.mcp_folders.truncate(FOLDERS_MAX);
        self
    }

    /// Writes the file whole. Settings are a convenience, so a failure is ignored.
    pub fn save(&self, path: Option<&Path>) {
        if let Some(path) = path {
            write_file(path, self);
        }
    }

    /// What the file should hold when this run changed `self` from `base` and
    /// the file now holds `disk`: the changes of this run on top of the file.
    fn merged(&self, base: &Settings, disk: Settings) -> Settings {
        let mut out = disk;
        if self.appearance != base.appearance {
            out.appearance = self.appearance;
        }
        if self.contrast != base.contrast {
            out.contrast = self.contrast;
        }
        if self.scale != base.scale {
            out.scale = self.scale;
        }
        if self.mcp != base.mcp {
            out.mcp = self.mcp;
        }
        if self.mcp_allow != base.mcp_allow {
            out.mcp_allow.clone_from(&self.mcp_allow);
        }
        if self.mcp_folders != base.mcp_folders {
            out.mcp_folders = merge_keyed(
                &base.mcp_folders,
                &self.mcp_folders,
                out.mcp_folders,
                Clone::clone,
            );
        }
        if self.recent != base.recent {
            let others = out
                .recent
                .into_iter()
                .filter(|path| !self.recent.contains(path) && !base.recent.contains(path));
            out.recent = self.recent.iter().cloned().chain(others).collect();
        }
        out.projects = self.merged_projects(base, out.projects);
        out.clamped()
    }

    fn merged_projects(&self, base: &Settings, disk: Vec<ProjectPrefs>) -> Vec<ProjectPrefs> {
        let mut disk = disk;
        let mut out = Vec::new();
        for mine in &self.projects {
            let before = base.project(&mine.path);
            let at = disk.iter().position(|other| other.path == mine.path);
            let theirs = at.map(|at| disk.remove(at));
            if before == Some(mine) {
                out.extend(theirs);
            } else {
                out.push(mine.merged(before, theirs));
            }
        }
        let removed = |other: &ProjectPrefs| {
            base.project(&other.path).is_some() && self.project(&other.path).is_none()
        };
        out.extend(disk.into_iter().filter(|other| !removed(other)));
        out
    }

    /// Allows a folder for an assistant. `false` when it is there already or there are too many.
    pub fn allow_folder(&mut self, folder: &str) -> bool {
        let folder = folder.trim();
        if folder.is_empty()
            || folder.chars().count() > FOLDER_CHARS_MAX
            || self.mcp_folders.len() >= FOLDERS_MAX
            || self.mcp_folders.iter().any(|kept| kept == folder)
        {
            return false;
        }
        self.mcp_folders.push(folder.to_string());
        true
    }

    pub fn remember(&mut self, project: &str) {
        self.recent.retain(|path| path != project);
        self.recent.insert(0, project.to_string());
        self.recent.truncate(RECENT_MAX);
    }

    pub fn forget(&mut self, project: &str) {
        self.recent.retain(|path| path != project);
    }

    #[must_use]
    pub fn project(&self, path: &str) -> Option<&ProjectPrefs> {
        self.projects.iter().find(|project| project.path == path)
    }

    /// The prefs of a project, made if there are none, and moved to the front.
    pub fn project_mut(&mut self, path: &str) -> &mut ProjectPrefs {
        let at = self
            .projects
            .iter()
            .position(|project| project.path == path);
        let project = match at {
            Some(at) => self.projects.remove(at),
            None => ProjectPrefs {
                path: path.to_string(),
                ..ProjectPrefs::default()
            },
        };
        self.projects.insert(0, project);
        self.projects.truncate(PROJECTS_MAX);
        &mut self.projects[0]
    }
}

enum Read {
    Missing,
    Whole(Settings),
    Broken,
}

fn read_file(path: &Path) -> Read {
    let Ok(meta) = std::fs::metadata(path) else {
        return Read::Missing;
    };
    if meta.len() > FILE_BYTES_MAX {
        return Read::Broken;
    }
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_or(Read::Broken, Read::Whole),
        Err(_) => Read::Missing,
    }
}

/// Renames a file that does not read to a name that is free, and says so.
fn keep_aside(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    for number in 0..ASIDE_MAX {
        let kept = match number {
            0 => format!("{name}.bad"),
            _ => format!("{name}.bad-{number}"),
        };
        let target = path.with_file_name(&kept);
        if !target.exists() && std::fs::rename(path, &target).is_ok() {
            return Some(format!(
                "The settings file could not be read, so these are the defaults. The old file is kept as {kept}."
            ));
        }
    }
    None
}

static TEMPORARY: AtomicU64 = AtomicU64::new(0);

fn write_file(path: &Path, settings: &Settings) {
    let Ok(bytes) = serde_json::to_vec_pretty(settings) else {
        return;
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let unique = TEMPORARY.fetch_add(1, Ordering::Relaxed);
    let temporary = path.with_extension(format!("json.{}.{unique}.new", std::process::id()));
    if std::fs::write(&temporary, bytes).is_err() || std::fs::rename(&temporary, path).is_err() {
        std::fs::remove_file(&temporary).ok();
    }
}

fn merge_keyed<T: Clone + PartialEq, K: PartialEq>(
    base: &[T],
    mine: &[T],
    disk: Vec<T>,
    key: impl Fn(&T) -> K,
) -> Vec<T> {
    let has = |list: &[T], item: &T| list.iter().any(|other| key(other) == key(item));
    let mut out = disk;
    out.retain(|theirs| !has(base, theirs) || has(mine, theirs));
    for item in mine {
        if base.iter().any(|before| before == item) {
            continue;
        }
        match out.iter().position(|theirs| key(theirs) == key(item)) {
            Some(at) => out[at] = item.clone(),
            None => out.push(item.clone()),
        }
    }
    out
}

/// The name of a saved filter as it is kept.
#[must_use]
pub fn clean_name(name: &str) -> String {
    let mut name = name.trim().to_string();
    shorten(&mut name, NAME_CHARS_MAX);
    name
}

fn shorten(text: &mut String, chars: usize) {
    if let Some((at, _)) = text.char_indices().nth(chars) {
        text.truncate(at);
    }
}

impl ProjectPrefs {
    #[must_use]
    pub fn is_pinned(&self, table: &str) -> bool {
        self.pinned
            .iter()
            .any(|pin| pin.eq_ignore_ascii_case(table))
    }

    /// Whether a table can be pinned or unpinned: not when all the pins are taken.
    #[must_use]
    pub fn has_room_to_pin(&self, table: &str) -> bool {
        self.pinned.len() < PINS_MAX || self.is_pinned(table)
    }

    /// Pins a table that is not pinned, and unpins one that is.
    pub fn toggle_pin(&mut self, table: &str) {
        if let Some(at) = self
            .pinned
            .iter()
            .position(|pin| pin.eq_ignore_ascii_case(table))
        {
            self.pinned.remove(at);
        } else if self.pinned.len() < PINS_MAX {
            self.pinned.push(table.to_string());
        }
    }

    /// The saved filters of one table.
    pub fn filters_of<'a>(&'a self, table: &'a str) -> impl Iterator<Item = &'a SavedFilter> {
        self.filters
            .iter()
            .filter(move |saved| saved.table.eq_ignore_ascii_case(table))
    }

    /// Whether a filter of that name for the table can be saved: it replaces
    /// one of that name, or the project has room.
    #[must_use]
    pub fn has_room_for(&self, table: &str, name: &str) -> bool {
        let name = clean_name(name);
        self.filters.len() < SAVED_MAX || self.filters_of(table).any(|saved| saved.name == name)
    }

    /// Keeps a filter under a name, in place of one of that name for the table.
    /// `false` when the project has too many.
    pub fn save_filter(&mut self, table: &str, name: &str, conditions: &[RowFilter]) -> bool {
        let mut saved = SavedFilter {
            table: table.to_string(),
            name: clean_name(name),
            conditions: conditions.to_vec(),
        };
        saved.clamp();
        let same = |other: &SavedFilter| {
            other.table.eq_ignore_ascii_case(&saved.table) && other.name == saved.name
        };
        if let Some(at) = self.filters.iter().position(same) {
            self.filters[at] = saved;
            return true;
        }
        if self.filters.len() >= SAVED_MAX {
            return false;
        }
        self.filters.push(saved);
        true
    }

    /// Gives a saved filter another name. `false` when the table has one of that name.
    pub fn rename_filter(&mut self, table: &str, from: &str, to: &str) -> bool {
        let to = clean_name(to);
        if to.is_empty() || (to != from && self.filters_of(table).any(|saved| saved.name == to)) {
            return false;
        }
        let found = self
            .filters
            .iter_mut()
            .find(|saved| saved.table.eq_ignore_ascii_case(table) && saved.name == from);
        match found {
            Some(saved) => {
                saved.name = to;
                true
            }
            None => false,
        }
    }

    pub fn remove_filter(&mut self, table: &str, name: &str) {
        self.filters
            .retain(|saved| !(saved.table.eq_ignore_ascii_case(table) && saved.name == name));
    }

    fn merged(&self, base: Option<&ProjectPrefs>, disk: Option<ProjectPrefs>) -> ProjectPrefs {
        let disk = disk.unwrap_or_default();
        let none = ProjectPrefs::default();
        let base = base.unwrap_or(&none);
        let pins = |pin: &String| pin.to_ascii_lowercase();
        let filters = |saved: &SavedFilter| (saved.table.to_ascii_lowercase(), saved.name.clone());
        ProjectPrefs {
            path: self.path.clone(),
            pinned: merge_keyed(&base.pinned, &self.pinned, disk.pinned, pins),
            filters: merge_keyed(&base.filters, &self.filters, disk.filters, filters),
        }
    }

    fn clamp(&mut self) {
        self.pinned.truncate(PINS_MAX);
        self.pinned
            .iter_mut()
            .for_each(|pin| shorten(pin, NAME_CHARS_MAX));
        self.filters.truncate(SAVED_MAX);
        self.filters.iter_mut().for_each(SavedFilter::clamp);
    }
}

impl SavedFilter {
    fn clamp(&mut self) {
        shorten(&mut self.table, NAME_CHARS_MAX);
        shorten(&mut self.name, NAME_CHARS_MAX);
        self.conditions.truncate(CONDITIONS_MAX);
        for condition in &mut self.conditions {
            shorten(&mut condition.field, NAME_CHARS_MAX);
            if let Some(value) = &mut condition.value {
                shorten(value, VALUE_CHARS_MAX);
            }
        }
    }
}

/// Where the settings file is on this system.
#[must_use]
pub fn default_path() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
    };
    base.map(|base| base.join("oxabl-schema").join("settings.json"))
}

/// The one writer of the settings file in this run.
///
/// It reads the file again for each write, puts what this run changed on top
/// of it, and writes it, so that another run's changes are not lost.
pub struct Keeper {
    path: PathBuf,
    state: Mutex<Written>,
    notice: Mutex<Option<String>>,
}

struct Written {
    /// What this run held when it wrote last.
    base: Settings,
    sequence: u64,
}

impl Keeper {
    /// Reads the file and makes the writer for it.
    #[must_use]
    pub fn open(path: PathBuf) -> (Arc<Keeper>, Settings) {
        let opened = Settings::open(Some(&path));
        let keeper = Keeper {
            path,
            state: Mutex::new(Written {
                base: opened.settings.clone(),
                sequence: 0,
            }),
            notice: Mutex::new(opened.notice),
        };
        (Arc::new(keeper), opened.settings)
    }

    /// Writes what `settings` changed since this run read or wrote the file.
    /// A write of an older `sequence` than one done is skipped: the newer one holds it.
    pub fn write(&self, sequence: u64, settings: &Settings) {
        let mut written = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if sequence <= written.sequence {
            return;
        }
        let disk = match read_file(&self.path) {
            Read::Whole(disk) => disk,
            Read::Missing => written.base.clone(),
            Read::Broken => {
                let notice = keep_aside(&self.path);
                *self.notice.lock().unwrap_or_else(PoisonError::into_inner) = notice;
                written.base.clone()
            }
        };
        let merged = settings.merged(&written.base, disk);
        write_file(&self.path, &merged);
        written.base = settings.clone();
        written.sequence = sequence;
    }

    /// What to tell the person about a file that did not read.
    #[must_use]
    pub fn notice(&self) -> Option<String> {
        self.notice
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The settings of this run, and where they are kept.
pub struct Prefs {
    settings: Settings,
    path: Option<PathBuf>,
    keeper: Option<Arc<Keeper>>,
    sequence: u64,
}

impl Global for Prefs {}

impl Prefs {
    /// Reads the file and makes the settings global.
    pub fn init(path: Option<PathBuf>, cx: &mut App) {
        let (keeper, settings) = match path.clone() {
            Some(path) => {
                let (keeper, settings) = Keeper::open(path);
                (Some(keeper), settings)
            }
            None => (None, Settings::default()),
        };
        cx.set_global(Prefs {
            settings,
            path,
            keeper,
            sequence: 0,
        });
    }

    /// The file of the MCP token, beside the settings.
    #[must_use]
    pub fn token_path(cx: &App) -> Option<PathBuf> {
        match &cx.global::<Prefs>().path {
            Some(path) => path.parent().map(|folder| folder.join("mcp-token")),
            None => oxabl_schema_mcp::token::default_path(),
        }
    }

    #[must_use]
    pub fn get(cx: &App) -> &Settings {
        &cx.global::<Prefs>().settings
    }

    /// What to tell the person when the settings file did not read.
    #[must_use]
    pub fn notice(cx: &App) -> Option<String> {
        cx.global::<Prefs>().keeper.as_ref()?.notice()
    }

    /// Changes the settings and writes them off the window's thread.
    pub fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
        let prefs = cx.global_mut::<Prefs>();
        let before = prefs.settings.clone();
        change(&mut prefs.settings);
        if prefs.settings == before {
            return;
        }
        let Some(keeper) = prefs.keeper.clone() else {
            return;
        };
        prefs.sequence += 1;
        let (sequence, settings) = (prefs.sequence, prefs.settings.clone());
        cx.background_spawn(async move { keeper.write(sequence, &settings) })
            .detach();
    }
}
