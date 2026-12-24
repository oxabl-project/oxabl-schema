//! What the app remembers between runs: the look and the recent projects.

use std::path::{Path, PathBuf};

use gpui_kit::{App, AppContext as _, Global};
use serde::{Deserialize, Serialize};

use crate::theme::{Appearance, Contrast, SCALE_MAX, SCALE_MIN};

/// The most recent projects that the start screen lists.
pub const RECENT_MAX: usize = 10;
/// The largest settings file that the app reads.
const FILE_BYTES_MAX: u64 = 64 * 1024;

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
