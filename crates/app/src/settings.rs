//! What the app remembers between runs: the look and the recent projects.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::theme::{Appearance, SCALE_MAX, SCALE_MIN};

/// The most recent projects that the start screen lists.
pub const RECENT_MAX: usize = 10;
/// The largest settings file that the app reads.
const FILE_BYTES_MAX: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    /// The text scale in percent.
    pub scale: u16,
    pub recent: Vec<String>,
    pub mcp: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            appearance: Appearance::System,
            scale: 100,
            recent: Vec::new(),
            mcp: false,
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
