//! User preferences, stored as TOML next to the collections.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const DEFAULT_KEPT: u32 = 5;
pub const MAX_KEPT: u32 = 50;
pub const DEFAULT_SIDEBAR_WIDTH: f32 = 248.0;
pub const DEFAULT_MAX_RESPONSE_MB: u32 = 32;
pub const MIN_MAX_RESPONSE_MB: u32 = 1;
pub const MAX_RESPONSE_MB: u32 = 256;
pub const DEFAULT_REQUEST_HISTORY_KEPT: u32 = 25;
pub const MAX_REQUEST_HISTORY_KEPT: u32 = 100;
pub const DEFAULT_TIMEOUT_S: u64 = 60;
pub const MIN_TIMEOUT_S: u64 = 1;
pub const MAX_TIMEOUT_S: u64 = 600;
/// Matches the theme's monospace size, so the default changes nothing.
pub const DEFAULT_EDITOR_FONT_SIZE: f32 = 12.5;
pub const MIN_EDITOR_FONT_SIZE: f32 = 10.0;
pub const MAX_EDITOR_FONT_SIZE: f32 = 20.0;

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
    pub request_editor_height: Option<f32>,
    pub wrap_response: bool,
    /// Cap on a response body, in MiB. Requests are never capped.
    pub max_response_mb: u32,
    /// Sent request/response pairs kept in the global history.
    pub request_history_kept: u32,
    /// Seconds before a request gives up.
    pub request_timeout_s: u64,
    /// Check the server's certificate (off only for self-signed local hosts).
    pub verify_tls: bool,
    pub follow_redirects: bool,
    /// Point size of the response body and other monospace editors.
    pub editor_font_size: f32,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            responses_kept: DEFAULT_KEPT,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            ai_panel_width: crate::theme::ai::PANEL_WIDTH,
            ai_disabled: false,
            theme: None,
            request_editor_height: None,
            wrap_response: true,
            max_response_mb: DEFAULT_MAX_RESPONSE_MB,
            request_history_kept: DEFAULT_REQUEST_HISTORY_KEPT,
            request_timeout_s: DEFAULT_TIMEOUT_S,
            verify_tls: true,
            follow_redirects: true,
            editor_font_size: DEFAULT_EDITOR_FONT_SIZE,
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
        self.request_timeout_s = self.request_timeout_s.clamp(MIN_TIMEOUT_S, MAX_TIMEOUT_S);
        self.editor_font_size = if self.editor_font_size.is_finite() {
            self.editor_font_size
                .clamp(MIN_EDITOR_FONT_SIZE, MAX_EDITOR_FONT_SIZE)
        } else {
            DEFAULT_EDITOR_FONT_SIZE
        };
        if !self.sidebar_width.is_finite() {
            self.sidebar_width = DEFAULT_SIDEBAR_WIDTH;
        }
        self.ai_panel_width = crate::ai::AiState::requested_width(self.ai_panel_width);
        self.request_editor_height = self.request_editor_height.and_then(|height| {
            height.is_finite().then(|| {
                height.clamp(
                    crate::theme::request_editor::MIN_HEIGHT,
                    crate::theme::request_editor::MAX_HEIGHT,
                )
            })
        });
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
            request_editor_height: Some(320.0),
            wrap_response: false,
            max_response_mb: 64,
            request_history_kept: 12,
            request_timeout_s: 15,
            verify_tls: false,
            follow_redirects: false,
            editor_font_size: 16.0,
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
            Some(crate::theme::request_editor::MAX_HEIGHT)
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
        assert_eq!(loaded.request_editor_height, None);
    }

    #[test]
    fn request_editor_height_clamps_up_to_the_minimum() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.toml");
        fs::write(&file, "request_editor_height = 1.0\n").unwrap();
        assert_eq!(
            Preferences::load(&file).request_editor_height,
            Some(crate::theme::request_editor::MIN_HEIGHT)
        );
    }

    #[test]
    fn an_old_saved_height_loads_as_explicit_and_a_missing_one_is_auto() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.toml");
        fs::write(&file, "request_editor_height = 280.0\n").unwrap();
        assert_eq!(Preferences::load(&file).request_editor_height, Some(280.0));
        fs::write(&file, "responses_kept = 3\n").unwrap();
        assert_eq!(Preferences::load(&file).request_editor_height, None);
    }

    #[test]
    fn the_editor_font_default_matches_the_themes_mono_size() {
        assert_eq!(
            DEFAULT_EDITOR_FONT_SIZE,
            crate::theme::Theme::dark().fonts.mono.size
        );
    }

    #[test]
    fn network_and_editor_settings_default_and_clamp() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.toml");
        let defaults = Preferences::load(&file);
        assert_eq!(defaults.request_timeout_s, DEFAULT_TIMEOUT_S);
        assert!(defaults.verify_tls);
        assert!(defaults.follow_redirects);
        assert_eq!(defaults.editor_font_size, DEFAULT_EDITOR_FONT_SIZE);

        fs::write(
            &file,
            "request_timeout_s = 9000\neditor_font_size = 99.0\nverify_tls = false\n",
        )
        .unwrap();
        let loaded = Preferences::load(&file);
        assert_eq!(loaded.request_timeout_s, MAX_TIMEOUT_S);
        assert_eq!(loaded.editor_font_size, MAX_EDITOR_FONT_SIZE);
        assert!(!loaded.verify_tls);
    }

    #[test]
    fn missing_keys_fall_back_individually_and_garbage_falls_back_entirely() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.toml");
        fs::write(&file, "responses_kept = 7\n").unwrap();
        let loaded = Preferences::load(&file);
        assert_eq!(loaded.responses_kept, 7);
        assert_eq!(loaded.sidebar_width, DEFAULT_SIDEBAR_WIDTH);
        assert_eq!(loaded.request_editor_height, None);
        assert!(loaded.wrap_response);
        fs::write(&file, "responses_kept = \"many\"").unwrap();
        assert_eq!(Preferences::load(&file), Preferences::default());
    }
}
