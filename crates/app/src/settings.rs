//! What the app remembers between runs: the look and the recent projects.

use std::path::{Path, PathBuf};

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
/// The largest settings file that the app reads. The limits above keep a file
/// that the app wrote far below it.
const FILE_BYTES_MAX: u64 = 2 * 1024 * 1024;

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
            projects: Vec::new(),
        }
    }
}

impl Settings {
    /// Reads the file. A missing or broken file gives the defaults.
    #[must_use]
    pub fn load(path: Option<&Path>) -> Settings {
        let Some(path) = path else {
            return Settings::default();
        };
        let small = std::fs::metadata(path).is_ok_and(|m| m.len() <= FILE_BYTES_MAX);
        let read = small.then(|| std::fs::read(path).ok()).flatten();
        let mut settings: Settings = read
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        settings.scale = settings.scale.clamp(SCALE_MIN, SCALE_MAX);
        settings.recent.truncate(RECENT_MAX);
        settings.projects.truncate(PROJECTS_MAX);
        settings.projects.iter_mut().for_each(ProjectPrefs::clamp);
        settings
    }

    /// Writes the file. Settings are a convenience, so a failure is ignored.
    pub fn save(&self, path: Option<&Path>) {
        let Some(path) = path else {
            return;
        };
        let Ok(bytes) = serde_json::to_vec_pretty(self) else {
            return;
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let temporary = path.with_extension("json.new");
        if std::fs::write(&temporary, bytes).is_ok() {
            std::fs::rename(&temporary, path).ok();
        }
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

    /// Keeps a filter under a name, in place of one of that name for the table.
    /// `false` when the project has too many.
    pub fn save_filter(&mut self, table: &str, name: &str, conditions: &[RowFilter]) -> bool {
        let mut saved = SavedFilter {
            table: table.to_string(),
            name: name.trim().to_string(),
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
        let mut to = to.trim().to_string();
        shorten(&mut to, NAME_CHARS_MAX);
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

/// The settings of this run, and where they are kept.
pub struct Prefs {
    settings: Settings,
    path: Option<PathBuf>,
}

impl Global for Prefs {}

impl Prefs {
    /// Reads the file and makes the settings global.
    pub fn init(path: Option<PathBuf>, cx: &mut App) {
        let settings = Settings::load(path.as_deref());
        cx.set_global(Prefs { settings, path });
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

    /// Changes the settings and writes them off the window's thread.
    pub fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
        let prefs = cx.global_mut::<Prefs>();
        let before = prefs.settings.clone();
        change(&mut prefs.settings);
        if prefs.settings == before {
            return;
        }
        let settings = prefs.settings.clone();
        let path = prefs.path.clone();
        cx.background_spawn(async move { settings.save(path.as_deref()) })
            .detach();
    }
}
