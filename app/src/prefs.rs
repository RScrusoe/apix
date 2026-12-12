//! User preferences, stored as TOML next to the collections.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const DEFAULT_KEPT: u32 = 5;
pub const MAX_KEPT: u32 = 50;
pub const DEFAULT_SIDEBAR_WIDTH: f32 = 248.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub responses_kept: u32,
    pub sidebar_width: f32,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            responses_kept: DEFAULT_KEPT,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
        }
    }
}

impl Preferences {
    fn clamped(mut self) -> Self {
        self.responses_kept = self.responses_kept.min(MAX_KEPT);
        if !self.sidebar_width.is_finite() {
            self.sidebar_width = DEFAULT_SIDEBAR_WIDTH;
        }
        self
    }

    /// A missing or unreadable file is a first run, not an error: defaults apply.
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str::<Self>(&text).ok())
            .unwrap_or_default()
            .clamped()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        fs::write(path, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            Preferences::load(&dir.path().join("none.toml")),
            Preferences::default()
        );
    }

    #[test]
    fn saved_preferences_load_back_and_create_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("deep").join("preferences.toml");
        let prefs = Preferences {
            responses_kept: 12,
            sidebar_width: 300.0,
        };
        prefs.save(&file).unwrap();
        assert_eq!(Preferences::load(&file), prefs);
    }

    #[test]
    fn the_kept_count_clamps_to_the_maximum_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.toml");
        fs::write(&file, "responses_kept = 400\n").unwrap();
        assert_eq!(Preferences::load(&file).responses_kept, MAX_KEPT);
    }

    #[test]
    fn missing_keys_fall_back_individually_and_garbage_falls_back_entirely() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.toml");
        fs::write(&file, "responses_kept = 7\n").unwrap();
        let loaded = Preferences::load(&file);
        assert_eq!(loaded.responses_kept, 7);
        assert_eq!(loaded.sidebar_width, DEFAULT_SIDEBAR_WIDTH);
        fs::write(&file, "responses_kept = \"many\"").unwrap();
        assert_eq!(Preferences::load(&file), Preferences::default());
    }
}
