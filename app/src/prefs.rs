//! User preferences, stored as TOML next to the collections.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const DEFAULT_KEPT: u32 = 5;
pub const MAX_KEPT: u32 = 50;
pub const DEFAULT_SIDEBAR_WIDTH: f32 = 248.0;
pub const DEFAULT_REQUEST_EDITOR_HEIGHT: f32 = crate::theme::request_editor::HEIGHT;
pub const DEFAULT_MAX_RESPONSE_MB: u32 = 32;
pub const MIN_MAX_RESPONSE_MB: u32 = 1;
pub const MAX_RESPONSE_MB: u32 = 256;
pub const DEFAULT_REQUEST_HISTORY_KEPT: u32 = 25;
pub const MAX_REQUEST_HISTORY_KEPT: u32 = 100;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub responses_kept: u32,
    pub sidebar_width: f32,
    pub ai_panel_width: f32,
    /// Hides the AI panel everywhere: no button, no shortcut, no palette entry, no session.
    pub ai_disabled: bool,
    /// The selected theme: `None` is Default dark, `light` is Default light, anything else
    /// names a file in the themes folder.
    pub theme: Option<String>,
    pub request_editor_height: f32,
    pub wrap_response: bool,
    /// Cap on a response body, in MiB. Requests are never capped.
    pub max_response_mb: u32,
    /// Sent request/response pairs kept in the global history.
    pub request_history_kept: u32,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            responses_kept: DEFAULT_KEPT,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            ai_panel_width: crate::theme::ai::PANEL_WIDTH,
            ai_disabled: false,
            theme: None,
            request_editor_height: DEFAULT_REQUEST_EDITOR_HEIGHT,
            wrap_response: true,
            max_response_mb: DEFAULT_MAX_RESPONSE_MB,
            request_history_kept: DEFAULT_REQUEST_HISTORY_KEPT,
        }
    }
}

impl Preferences {
    fn clamped(mut self) -> Self {
        self.responses_kept = self.responses_kept.min(MAX_KEPT);
        self.request_history_kept = self.request_history_kept.min(MAX_REQUEST_HISTORY_KEPT);
        self.max_response_mb = self
            .max_response_mb
            .clamp(MIN_MAX_RESPONSE_MB, MAX_RESPONSE_MB);
        if !self.sidebar_width.is_finite() {
            self.sidebar_width = DEFAULT_SIDEBAR_WIDTH;
        }
        self.ai_panel_width = crate::ai::AiState::clamp_width(self.ai_panel_width);
        if !self.request_editor_height.is_finite() {
            self.request_editor_height = DEFAULT_REQUEST_EDITOR_HEIGHT;
        }
        self.request_editor_height = self.request_editor_height.clamp(
            crate::theme::request_editor::MIN_HEIGHT,
            crate::theme::request_editor::MAX_HEIGHT,
        );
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
            ai_panel_width: 420.0,
            ai_disabled: true,
            theme: Some("light".into()),
            request_editor_height: 320.0,
            wrap_response: false,
            max_response_mb: 64,
            request_history_kept: 12,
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
    fn request_editor_height_is_clamped_when_preferences_load() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.toml");
        fs::write(
            &file,
            "request_editor_height = 9000\nwrap_response = false\n",
        )
        .unwrap();
        let loaded = Preferences::load(&file);
        assert_eq!(
            loaded.request_editor_height,
            crate::theme::request_editor::MAX_HEIGHT
        );
        assert!(!loaded.wrap_response);
    }

    #[test]
    fn the_response_cap_defaults_and_clamps_to_its_range() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.toml");
        assert_eq!(
            Preferences::load(&file).max_response_mb,
            DEFAULT_MAX_RESPONSE_MB
        );
        fs::write(&file, "max_response_mb = 900\n").unwrap();
        assert_eq!(Preferences::load(&file).max_response_mb, MAX_RESPONSE_MB);
        fs::write(&file, "max_response_mb = 0\n").unwrap();
        assert_eq!(
            Preferences::load(&file).max_response_mb,
            MIN_MAX_RESPONSE_MB
        );
    }

    #[test]
    fn the_request_history_count_clamps_to_its_maximum() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.toml");
        fs::write(&file, "request_history_kept = 9000\n").unwrap();
        assert_eq!(
            Preferences::load(&file).request_history_kept,
            MAX_REQUEST_HISTORY_KEPT
        );
        assert_eq!(
            Preferences::default().request_history_kept,
            DEFAULT_REQUEST_HISTORY_KEPT
        );
    }

    #[test]
    fn non_finite_widths_fall_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.toml");
        fs::write(&file, "sidebar_width = nan\nrequest_editor_height = inf\n").unwrap();
        let loaded = Preferences::load(&file);
        assert_eq!(loaded.sidebar_width, DEFAULT_SIDEBAR_WIDTH);
        assert_eq!(loaded.request_editor_height, DEFAULT_REQUEST_EDITOR_HEIGHT);
    }

    #[test]
    fn request_editor_height_clamps_up_to_the_minimum() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.toml");
        fs::write(&file, "request_editor_height = 1.0\n").unwrap();
        assert_eq!(
            Preferences::load(&file).request_editor_height,
            crate::theme::request_editor::MIN_HEIGHT
        );
    }

    #[test]
    fn missing_keys_fall_back_individually_and_garbage_falls_back_entirely() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.toml");
        fs::write(&file, "responses_kept = 7\n").unwrap();
        let loaded = Preferences::load(&file);
        assert_eq!(loaded.responses_kept, 7);
        assert_eq!(loaded.sidebar_width, DEFAULT_SIDEBAR_WIDTH);
        assert_eq!(loaded.request_editor_height, DEFAULT_REQUEST_EDITOR_HEIGHT);
        assert!(loaded.wrap_response);
        fs::write(&file, "responses_kept = \"many\"").unwrap();
        assert_eq!(Preferences::load(&file), Preferences::default());
    }
}
