//! The user-editable theme file: TOML with every colour, text style, spacing, radius and
//! visual metric token in [`Theme`].
//!
//! The file is written with a short doc comment above every key, so a person (or their AI
//! agent) can see what each value changes without reading the source. It is read once at
//! startup and again on "Reload theme"; parsed values are plain `Copy` structs, so theming
//! costs nothing per frame.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use rune::{Color, Family, TextStyle};
use serde::{Deserialize, Serialize};

use crate::theme::{
    MethodColors, Metrics, Radii, Spacing, StatusColors, SyntaxColors, Theme, TimingColors,
    Typography,
};

/// The whole theme file. Every key is optional: a missing or unparseable value keeps the
/// built-in default, so one typo never blanks the UI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    /// Shown in the theme picker; the file stem is used when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(alias = "bg")]
    pub background_color: String,
    #[serde(alias = "surface")]
    pub panel_surface_color: String,
    #[serde(alias = "surface_raised")]
    pub raised_surface_color: String,
    #[serde(alias = "border")]
    pub hairline_border_color: String,
    #[serde(alias = "text")]
    pub primary_text_color: String,
    #[serde(alias = "text_muted")]
    pub muted_text_color: String,
    #[serde(alias = "text_faint")]
    pub faint_text_color: String,
    #[serde(alias = "accent")]
    pub accent_color: String,
    #[serde(alias = "on_accent")]
    pub text_on_accent_color: String,
    #[serde(alias = "focus_ring")]
    pub focus_ring_color: String,
    #[serde(alias = "success")]
    pub success_color: String,
    #[serde(alias = "warn")]
    pub warning_color: String,
    #[serde(alias = "error")]
    pub error_color: String,
    #[serde(alias = "info")]
    pub info_color: String,
    #[serde(alias = "selection")]
    pub selection_color: String,
    #[serde(alias = "hover")]
    pub hover_color: String,
    #[serde(alias = "scrim")]
    pub scrim_color: String,
    #[serde(alias = "method")]
    pub method_colors: MethodColorConfig,
    #[serde(alias = "status")]
    pub status_colors: StatusColorConfig,
    #[serde(alias = "syntax")]
    pub syntax_colors: SyntaxColorConfig,
    #[serde(alias = "timing")]
    pub timing_colors: TimingColorConfig,
    pub typography: TypographyConfig,
    pub spacing: SpacingConfig,
    pub radii: RadiiConfig,
    pub metrics: MetricsConfig,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MethodColorConfig {
    pub get: String,
    pub post: String,
    pub put: String,
    pub patch: String,
    pub delete: String,
    pub other: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusColorConfig {
    pub success: String,
    pub redirect: String,
    pub client_error: String,
    pub server_error: String,
    pub other: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyntaxColorConfig {
    pub plain: String,
    pub key: String,
    pub string: String,
    pub number: String,
    pub literal: String,
    pub punct: String,
    pub tag: String,
    pub attr: String,
    pub comment: String,
    pub error: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimingColorConfig {
    pub dns: String,
    pub connect: String,
    pub tls: String,
    pub ttfb: String,
    pub download: String,
}

/// One text role. Every field is optional so you can tune just one attribute, for example
/// only `size`, and keep the rest of that role's built-in style.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FontConfig {
    /// "sans" (UI font), "mono" (system monospace), or a system font family name.
    pub family: Option<String>,
    /// Point size.
    pub size: Option<f32>,
    /// 100 (thin) to 900 (black); 400 is regular, 500 medium, 700 bold.
    pub weight: Option<f32>,
    /// Line height in points; 0 means 1.25 x size.
    pub line_height: Option<f32>,
    /// Extra letter spacing in points; negative tightens.
    pub letter_spacing: Option<f32>,
    /// Slant the text.
    pub italic: Option<bool>,
    /// Equal-width digits, so timings and sizes line up.
    pub tabular_numbers: Option<bool>,
}

impl FontConfig {
    fn from_style(style: &TextStyle) -> Self {
        Self {
            family: Some(match style.family {
                Family::Sans => "sans".to_string(),
                Family::Mono | Family::SystemMono => "mono".to_string(),
                Family::Named(name) => name.to_string(),
            }),
            size: Some(style.size),
            weight: Some(style.weight),
            line_height: Some(style.line_height),
            letter_spacing: Some(style.tracking),
            italic: Some(style.italic),
            tabular_numbers: Some(style.features.contains("tnum")),
        }
    }

    fn apply(&self, base: TextStyle) -> TextStyle {
        let mut style = base;
        if let Some(family) = &self.family {
            style.family = match family.as_str() {
                "sans" => Family::Sans,
                "mono" => Family::SystemMono,
                other => Family::Named(intern(other)),
            };
        }
        if let Some(size) = self.size {
            style.size = size;
        }
        if let Some(weight) = self.weight {
            style.weight = weight;
        }
        if let Some(line_height) = self.line_height {
            style.line_height = line_height;
        }
        if let Some(letter_spacing) = self.letter_spacing {
            style.tracking = letter_spacing;
        }
        if self.italic == Some(true) {
            style.italic = true;
        }
        if let Some(tabular) = self.tabular_numbers {
            style.features = if tabular { "'tnum' 1" } else { "" };
        }
        style
    }
}

/// Font family names must be `'static`; each distinct name is leaked once per process.
fn intern(name: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();
    let mut names = NAMES
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(existing) = names.iter().find(|existing| **existing == name) {
        return existing;
    }
    let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.push(leaked);
    leaked
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TypographyConfig {
    pub body_text: FontConfig,
    pub body_text_medium: FontConfig,
    pub small_text: FontConfig,
    pub small_text_medium: FontConfig,
    pub title_text: FontConfig,
    pub pill_text: FontConfig,
    pub monospace_text: FontConfig,
    pub monospace_url: FontConfig,
    pub numeric_text: FontConfig,
    pub tag_text: FontConfig,
    pub keycap_text: FontConfig,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpacingConfig {
    /// Extra-tight gap (icon to its label).
    pub x_small: f32,
    /// Default small gap.
    pub small: f32,
    /// Standard gap between controls.
    pub medium: f32,
    /// Section padding.
    pub large: f32,
    /// Space between sections.
    pub x_large: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RadiiConfig {
    pub small: f32,
    pub medium: f32,
    pub large: f32,
    /// Fully rounded (pills).
    pub pill: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MetricsConfig {
    /// Thickness of the 1 px separators and outlines.
    pub hairline_border_width: f32,
    pub focus_ring_width: f32,
    pub focus_ring_gap: f32,
    pub sidebar_row_height: f32,
    /// Indent per folder level in the sidebar.
    pub sidebar_indent: f32,
    pub sidebar_chevron_lane: f32,
    pub sidebar_tag_width: f32,
    pub sidebar_grip_width: f32,
    pub method_menu_width: f32,
    pub toast_max_width: f32,
    /// Draggable strip on the AI panel's leading edge.
    pub ai_grip_width: f32,
    /// Space between AI transcript messages.
    pub ai_message_gap: f32,
    /// Tallest the AI composer grows before it scrolls.
    pub ai_composer_max_height: f32,
    /// Characters of a tool result the AI transcript shows.
    pub ai_tool_result_preview: f32,
    /// How far one arrow key moves a resize grip.
    pub resize_step: f32,
}

fn parse(value: &str, fallback: Color) -> Color {
    rune::color::hex(value).unwrap_or(fallback)
}

fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn number(value: f32) -> String {
    if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

impl ThemeConfig {
    /// Every token of `theme`, as text.
    pub fn from_theme(theme: &Theme) -> Self {
        Self {
            name: None,
            background_color: theme.bg.hex(),
            panel_surface_color: theme.surface.hex(),
            raised_surface_color: theme.surface_raised.hex(),
            hairline_border_color: theme.border.hex(),
            primary_text_color: theme.text.hex(),
            muted_text_color: theme.text_muted.hex(),
            faint_text_color: theme.text_faint.hex(),
            accent_color: theme.accent.hex(),
            text_on_accent_color: theme.on_accent.hex(),
            focus_ring_color: theme.focus_ring.hex(),
            success_color: theme.success.hex(),
            warning_color: theme.warn.hex(),
            error_color: theme.error.hex(),
            info_color: theme.info.hex(),
            selection_color: theme.selection.hex(),
            hover_color: theme.hover.hex(),
            scrim_color: theme.scrim.hex(),
            method_colors: MethodColorConfig {
                get: theme.method.get.hex(),
                post: theme.method.post.hex(),
                put: theme.method.put.hex(),
                patch: theme.method.patch.hex(),
                delete: theme.method.delete.hex(),
                other: theme.method.other.hex(),
            },
            status_colors: StatusColorConfig {
                success: theme.status.success.hex(),
                redirect: theme.status.redirect.hex(),
                client_error: theme.status.client_error.hex(),
                server_error: theme.status.server_error.hex(),
                other: theme.status.other.hex(),
            },
            syntax_colors: SyntaxColorConfig {
                plain: theme.syntax.plain.hex(),
                key: theme.syntax.key.hex(),
                string: theme.syntax.string.hex(),
                number: theme.syntax.number.hex(),
                literal: theme.syntax.literal.hex(),
                punct: theme.syntax.punct.hex(),
                tag: theme.syntax.tag.hex(),
                attr: theme.syntax.attr.hex(),
                comment: theme.syntax.comment.hex(),
                error: theme.syntax.error.hex(),
            },
            timing_colors: TimingColorConfig {
                dns: theme.timing.dns.hex(),
                connect: theme.timing.connect.hex(),
                tls: theme.timing.tls.hex(),
                ttfb: theme.timing.ttfb.hex(),
                download: theme.timing.download.hex(),
            },
            typography: TypographyConfig {
                body_text: FontConfig::from_style(&theme.fonts.ui),
                body_text_medium: FontConfig::from_style(&theme.fonts.ui_medium),
                small_text: FontConfig::from_style(&theme.fonts.small),
                small_text_medium: FontConfig::from_style(&theme.fonts.small_medium),
                title_text: FontConfig::from_style(&theme.fonts.title),
                pill_text: FontConfig::from_style(&theme.fonts.pill),
                monospace_text: FontConfig::from_style(&theme.fonts.mono),
                monospace_url: FontConfig::from_style(&theme.fonts.mono_url),
                numeric_text: FontConfig::from_style(&theme.fonts.numeric),
                tag_text: FontConfig::from_style(&theme.fonts.tag),
                keycap_text: FontConfig::from_style(&theme.fonts.keycap),
            },
            spacing: SpacingConfig {
                x_small: theme.spacing.x_small,
                small: theme.spacing.small,
                medium: theme.spacing.medium,
                large: theme.spacing.large,
                x_large: theme.spacing.x_large,
            },
            radii: RadiiConfig {
                small: theme.radii.small,
                medium: theme.radii.medium,
                large: theme.radii.large,
                pill: theme.radii.pill,
            },
            metrics: MetricsConfig {
                hairline_border_width: theme.metrics.hairline_border_width,
                focus_ring_width: theme.metrics.focus_ring_width,
                focus_ring_gap: theme.metrics.focus_ring_gap,
                sidebar_row_height: theme.metrics.sidebar_row_height,
                sidebar_indent: theme.metrics.sidebar_indent,
                sidebar_chevron_lane: theme.metrics.sidebar_chevron_lane,
                sidebar_tag_width: theme.metrics.sidebar_tag_width,
                sidebar_grip_width: theme.metrics.sidebar_grip_width,
                method_menu_width: theme.metrics.method_menu_width,
                toast_max_width: theme.metrics.toast_max_width,
                ai_grip_width: theme.metrics.ai_grip_width,
                ai_message_gap: theme.metrics.ai_message_gap,
                ai_composer_max_height: theme.metrics.ai_composer_max_height,
                ai_tool_result_preview: theme.metrics.ai_tool_result_preview,
                resize_step: theme.metrics.resize_step,
            },
        }
    }

    /// A [`Theme`] built from the file. A value that doesn't parse keeps the built-in one,
    /// so one typo never blanks the UI.
    pub fn to_theme(&self) -> Theme {
        let base = Theme::dark();
        let fonts = Typography {
            ui: self.typography.body_text.apply(base.fonts.ui),
            ui_medium: self.typography.body_text_medium.apply(base.fonts.ui_medium),
            small: self.typography.small_text.apply(base.fonts.small),
            small_medium: self
                .typography
                .small_text_medium
                .apply(base.fonts.small_medium),
            title: self.typography.title_text.apply(base.fonts.title),
            pill: self.typography.pill_text.apply(base.fonts.pill),
            mono: self.typography.monospace_text.apply(base.fonts.mono),
            mono_url: self.typography.monospace_url.apply(base.fonts.mono_url),
            numeric: self.typography.numeric_text.apply(base.fonts.numeric),
            tag: self.typography.tag_text.apply(base.fonts.tag),
            keycap: self.typography.keycap_text.apply(base.fonts.keycap),
        };
        Theme {
            dark: base.dark,
            bg: parse(&self.background_color, base.bg),
            surface: parse(&self.panel_surface_color, base.surface),
            surface_raised: parse(&self.raised_surface_color, base.surface_raised),
            border: parse(&self.hairline_border_color, base.border),
            text: parse(&self.primary_text_color, base.text),
            text_muted: parse(&self.muted_text_color, base.text_muted),
            text_faint: parse(&self.faint_text_color, base.text_faint),
            accent: parse(&self.accent_color, base.accent),
            on_accent: parse(&self.text_on_accent_color, base.on_accent),
            focus_ring: parse(&self.focus_ring_color, base.focus_ring),
            success: parse(&self.success_color, base.success),
            warn: parse(&self.warning_color, base.warn),
            error: parse(&self.error_color, base.error),
            info: parse(&self.info_color, base.info),
            selection: parse(&self.selection_color, base.selection),
            hover: parse(&self.hover_color, base.hover),
            scrim: parse(&self.scrim_color, base.scrim),
            method: MethodColors {
                get: parse(&self.method_colors.get, base.method.get),
                post: parse(&self.method_colors.post, base.method.post),
                put: parse(&self.method_colors.put, base.method.put),
                patch: parse(&self.method_colors.patch, base.method.patch),
                delete: parse(&self.method_colors.delete, base.method.delete),
                other: parse(&self.method_colors.other, base.method.other),
            },
            status: StatusColors {
                success: parse(&self.status_colors.success, base.status.success),
                redirect: parse(&self.status_colors.redirect, base.status.redirect),
                client_error: parse(&self.status_colors.client_error, base.status.client_error),
                server_error: parse(&self.status_colors.server_error, base.status.server_error),
                other: parse(&self.status_colors.other, base.status.other),
            },
            syntax: SyntaxColors {
                plain: parse(&self.syntax_colors.plain, base.syntax.plain),
                key: parse(&self.syntax_colors.key, base.syntax.key),
                string: parse(&self.syntax_colors.string, base.syntax.string),
                number: parse(&self.syntax_colors.number, base.syntax.number),
                literal: parse(&self.syntax_colors.literal, base.syntax.literal),
                punct: parse(&self.syntax_colors.punct, base.syntax.punct),
                tag: parse(&self.syntax_colors.tag, base.syntax.tag),
                attr: parse(&self.syntax_colors.attr, base.syntax.attr),
                comment: parse(&self.syntax_colors.comment, base.syntax.comment),
                error: parse(&self.syntax_colors.error, base.syntax.error),
            },
            timing: TimingColors {
                dns: parse(&self.timing_colors.dns, base.timing.dns),
                connect: parse(&self.timing_colors.connect, base.timing.connect),
                tls: parse(&self.timing_colors.tls, base.timing.tls),
                ttfb: parse(&self.timing_colors.ttfb, base.timing.ttfb),
                download: parse(&self.timing_colors.download, base.timing.download),
            },
            fonts,
            spacing: Spacing {
                x_small: self.spacing.x_small,
                small: self.spacing.small,
                medium: self.spacing.medium,
                large: self.spacing.large,
                x_large: self.spacing.x_large,
            },
            radii: Radii {
                small: self.radii.small,
                medium: self.radii.medium,
                large: self.radii.large,
                pill: self.radii.pill,
            },
            metrics: Metrics {
                hairline_border_width: self.metrics.hairline_border_width,
                focus_ring_width: self.metrics.focus_ring_width,
                focus_ring_gap: self.metrics.focus_ring_gap,
                sidebar_row_height: self.metrics.sidebar_row_height,
                sidebar_indent: self.metrics.sidebar_indent,
                sidebar_chevron_lane: self.metrics.sidebar_chevron_lane,
                sidebar_tag_width: self.metrics.sidebar_tag_width,
                sidebar_grip_width: self.metrics.sidebar_grip_width,
                method_menu_width: self.metrics.method_menu_width,
                toast_max_width: self.metrics.toast_max_width,
                ai_grip_width: self.metrics.ai_grip_width,
                ai_message_gap: self.metrics.ai_message_gap,
                ai_composer_max_height: self.metrics.ai_composer_max_height,
                ai_tool_result_preview: self.metrics.ai_tool_result_preview,
                resize_step: self.metrics.resize_step,
            },
        }
    }

    /// Reads the TOML file, falling back to the built-in palette when it is missing or broken.
    pub fn load(path: &Path) -> Self {
        Self::read_toml(path).unwrap_or_default()
    }

    /// Like [`Self::load`], but also reads the pre-TOML `theme.json` when no TOML exists, so a
    /// customization made before the format change is not silently lost.
    pub fn load_with_legacy(path: &Path, legacy_json: &Path) -> Self {
        if let Some(config) = Self::read_toml(path) {
            return config;
        }
        fs::read_to_string(legacy_json)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn read_toml(path: &Path) -> Option<Self> {
        let text = fs::read_to_string(path).ok()?;
        toml::from_str(&text).ok()
    }

    /// Writes the documented TOML file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, self.documented_toml())
    }

    /// The file's theme, writing the default file first when there is none.
    pub fn load_or_create(path: &Path) -> Self {
        if path.exists() {
            Self::load(path)
        } else {
            let config = Self::default();
            let _ = config.save(path);
            config
        }
    }

    /// The complete file, with a one-line explanation above every key.
    pub fn documented_toml(&self) -> String {
        let mut out = String::from(
            "# apix theme\n\
             # Every key is optional: delete a line to fall back to the built-in default.\n\
             # Edit and save; apix reloads it from Preferences (Reload theme) or on restart.\n\
             # Colours are #rrggbb or #rrggbbaa. Sizes are points.\n\
             # `name` is the title the theme picker shows; it falls back to the file name.\n",
        );
        if let Some(name) = &self.name {
            push_key(
                &mut out,
                "Name shown in the theme picker.",
                "name",
                quoted(name),
            );
        }
        fn push_key(out: &mut String, comment: &str, name: &str, value: String) {
            out.push_str(&format!("\n# {comment}\n{name} = {value}\n"));
        }
        let color = |value: &str| quoted(value);
        push_key(
            &mut out,
            "Window background behind every panel.",
            "background_color",
            color(&self.background_color),
        );
        push_key(
            &mut out,
            "A panel on the background (sidebar, URL field).",
            "panel_surface_color",
            color(&self.panel_surface_color),
        );
        push_key(
            &mut out,
            "A raised panel (dialogs, popovers, menus).",
            "raised_surface_color",
            color(&self.raised_surface_color),
        );
        push_key(
            &mut out,
            "Separators, outlines and inactive control borders.",
            "hairline_border_color",
            color(&self.hairline_border_color),
        );
        push_key(
            &mut out,
            "Main text: request names, values, response body.",
            "primary_text_color",
            color(&self.primary_text_color),
        );
        push_key(
            &mut out,
            "Secondary text: inactive tabs, hints, icons.",
            "muted_text_color",
            color(&self.muted_text_color),
        );
        push_key(
            &mut out,
            "Tertiary text: descriptions, placeholders, disabled states.",
            "faint_text_color",
            color(&self.faint_text_color),
        );
        push_key(
            &mut out,
            "Brand colour: primary buttons, selection, focus accents.",
            "accent_color",
            color(&self.accent_color),
        );
        push_key(
            &mut out,
            "Text drawn on top of the accent colour.",
            "text_on_accent_color",
            color(&self.text_on_accent_color),
        );
        push_key(
            &mut out,
            "Keyboard focus ring.",
            "focus_ring_color",
            color(&self.focus_ring_color),
        );
        push_key(
            &mut out,
            "Success: 2xx status, successful sends.",
            "success_color",
            color(&self.success_color),
        );
        push_key(
            &mut out,
            "Warning: 4xx status, cautions.",
            "warning_color",
            color(&self.warning_color),
        );
        push_key(
            &mut out,
            "Error: failures, 5xx status, the Cancel button.",
            "error_color",
            color(&self.error_color),
        );
        push_key(
            &mut out,
            "Information: 3xx status, neutral highlights.",
            "info_color",
            color(&self.info_color),
        );
        push_key(
            &mut out,
            "Selected row or text highlight.",
            "selection_color",
            color(&self.selection_color),
        );
        push_key(
            &mut out,
            "Hover wash over a surface.",
            "hover_color",
            color(&self.hover_color),
        );
        push_key(
            &mut out,
            "Dimming behind a modal.",
            "scrim_color",
            color(&self.scrim_color),
        );

        out.push_str("\n[method_colors]\n# HTTP method badge colours.\n");
        push_key(&mut out, "GET", "get", color(&self.method_colors.get));
        push_key(&mut out, "POST", "post", color(&self.method_colors.post));
        push_key(&mut out, "PUT", "put", color(&self.method_colors.put));
        push_key(&mut out, "PATCH", "patch", color(&self.method_colors.patch));
        push_key(
            &mut out,
            "DELETE",
            "delete",
            color(&self.method_colors.delete),
        );
        push_key(
            &mut out,
            "HEAD, OPTIONS and custom methods.",
            "other",
            color(&self.method_colors.other),
        );

        out.push_str("\n[status_colors]\n# Response status colours, by class.\n");
        push_key(
            &mut out,
            "2xx",
            "success",
            color(&self.status_colors.success),
        );
        push_key(
            &mut out,
            "3xx",
            "redirect",
            color(&self.status_colors.redirect),
        );
        push_key(
            &mut out,
            "4xx",
            "client_error",
            color(&self.status_colors.client_error),
        );
        push_key(
            &mut out,
            "5xx",
            "server_error",
            color(&self.status_colors.server_error),
        );
        push_key(
            &mut out,
            "No status yet.",
            "other",
            color(&self.status_colors.other),
        );

        out.push_str("\n[syntax_colors]\n# Response body syntax highlighting.\n");
        push_key(
            &mut out,
            "Unclassified text.",
            "plain",
            color(&self.syntax_colors.plain),
        );
        push_key(
            &mut out,
            "Object keys.",
            "key",
            color(&self.syntax_colors.key),
        );
        push_key(
            &mut out,
            "String values.",
            "string",
            color(&self.syntax_colors.string),
        );
        push_key(
            &mut out,
            "Numbers.",
            "number",
            color(&self.syntax_colors.number),
        );
        push_key(
            &mut out,
            "true, false, null.",
            "literal",
            color(&self.syntax_colors.literal),
        );
        push_key(
            &mut out,
            "Braces, brackets, commas, colons.",
            "punct",
            color(&self.syntax_colors.punct),
        );
        push_key(
            &mut out,
            "Markup tag names.",
            "tag",
            color(&self.syntax_colors.tag),
        );
        push_key(
            &mut out,
            "Markup attribute names.",
            "attr",
            color(&self.syntax_colors.attr),
        );
        push_key(
            &mut out,
            "Comments.",
            "comment",
            color(&self.syntax_colors.comment),
        );
        push_key(
            &mut out,
            "Invalid syntax.",
            "error",
            color(&self.syntax_colors.error),
        );

        out.push_str("\n[timing_colors]\n# Request timing bar segments.\n");
        push_key(
            &mut out,
            "DNS lookup.",
            "dns",
            color(&self.timing_colors.dns),
        );
        push_key(
            &mut out,
            "TCP connect.",
            "connect",
            color(&self.timing_colors.connect),
        );
        push_key(
            &mut out,
            "TLS handshake.",
            "tls",
            color(&self.timing_colors.tls),
        );
        push_key(
            &mut out,
            "Time to first byte.",
            "ttfb",
            color(&self.timing_colors.ttfb),
        );
        push_key(
            &mut out,
            "Download.",
            "download",
            color(&self.timing_colors.download),
        );

        out.push_str(
            "\n# ── Typography ─────────────────────────────────────────────────────────\n\
             # family: \"sans\", \"mono\", or a system font name.\n\
             # weight: 400 regular, 500 medium, 600 semibold, 700 bold.\n\
             # line_height: points; 0 means 1.25 x size.\n",
        );
        let font = |out: &mut String, section: &str, comment: &str, style: &FontConfig| {
            out.push_str(&format!("\n[typography.{section}]\n# {comment}\n"));
            if let Some(family) = &style.family {
                out.push_str(&format!("family = {}\n", quoted(family)));
            }
            if let Some(size) = style.size {
                out.push_str(&format!("size = {}\n", number(size)));
            }
            if let Some(weight) = style.weight {
                out.push_str(&format!("weight = {}\n", number(weight)));
            }
            if let Some(line_height) = style.line_height {
                out.push_str(&format!("line_height = {}\n", number(line_height)));
            }
            if let Some(letter_spacing) = style.letter_spacing {
                out.push_str(&format!("letter_spacing = {}\n", number(letter_spacing)));
            }
            if let Some(italic) = style.italic {
                out.push_str(&format!("italic = {italic}\n"));
            }
            if let Some(tabular) = style.tabular_numbers {
                out.push_str(&format!("tabular_numbers = {tabular}\n"));
            }
        };
        font(
            &mut out,
            "body_text",
            "Default body text.",
            &self.typography.body_text,
        );
        font(
            &mut out,
            "body_text_medium",
            "Emphasized body text.",
            &self.typography.body_text_medium,
        );
        font(
            &mut out,
            "small_text",
            "Small labels and hints.",
            &self.typography.small_text,
        );
        font(
            &mut out,
            "small_text_medium",
            "Emphasized small labels.",
            &self.typography.small_text_medium,
        );
        font(
            &mut out,
            "title_text",
            "Panel and dialog titles.",
            &self.typography.title_text,
        );
        font(
            &mut out,
            "pill_text",
            "Method badges and pills.",
            &self.typography.pill_text,
        );
        font(
            &mut out,
            "monospace_text",
            "Headers, code and the response body.",
            &self.typography.monospace_text,
        );
        font(
            &mut out,
            "monospace_url",
            "The URL bar.",
            &self.typography.monospace_url,
        );
        font(
            &mut out,
            "numeric_text",
            "Timings and sizes (tabular by default).",
            &self.typography.numeric_text,
        );
        font(
            &mut out,
            "tag_text",
            "Tiny uppercase tags.",
            &self.typography.tag_text,
        );
        font(
            &mut out,
            "keycap_text",
            "Keyboard shortcut caps.",
            &self.typography.keycap_text,
        );

        out.push_str("\n[spacing]\n# The spacing scale every view uses.\n");
        push_key(
            &mut out,
            "Icon to its label.",
            "x_small",
            number(self.spacing.x_small),
        );
        push_key(
            &mut out,
            "Default small gap.",
            "small",
            number(self.spacing.small),
        );
        push_key(
            &mut out,
            "Gap between controls.",
            "medium",
            number(self.spacing.medium),
        );
        push_key(
            &mut out,
            "Section padding.",
            "large",
            number(self.spacing.large),
        );
        push_key(
            &mut out,
            "Space between sections.",
            "x_large",
            number(self.spacing.x_large),
        );

        out.push_str("\n[radii]\n# Corner rounding.\n");
        push_key(
            &mut out,
            "Inputs, small buttons, rows.",
            "small",
            number(self.radii.small),
        );
        push_key(
            &mut out,
            "Buttons and the URL field.",
            "medium",
            number(self.radii.medium),
        );
        push_key(
            &mut out,
            "Dialogs and large panels.",
            "large",
            number(self.radii.large),
        );
        push_key(
            &mut out,
            "Fully rounded pills.",
            "pill",
            number(self.radii.pill),
        );

        out.push_str("\n[metrics]\n# Visual metrics that are safe to reflow.\n");
        push_key(
            &mut out,
            "Thickness of separators and outlines.",
            "hairline_border_width",
            number(self.metrics.hairline_border_width),
        );
        push_key(
            &mut out,
            "Keyboard focus ring thickness.",
            "focus_ring_width",
            number(self.metrics.focus_ring_width),
        );
        push_key(
            &mut out,
            "Gap between a control and its focus ring.",
            "focus_ring_gap",
            number(self.metrics.focus_ring_gap),
        );
        push_key(
            &mut out,
            "Sidebar row height.",
            "sidebar_row_height",
            number(self.metrics.sidebar_row_height),
        );
        push_key(
            &mut out,
            "Indent per folder level.",
            "sidebar_indent",
            number(self.metrics.sidebar_indent),
        );
        push_key(
            &mut out,
            "Width of the chevron lane.",
            "sidebar_chevron_lane",
            number(self.metrics.sidebar_chevron_lane),
        );
        push_key(
            &mut out,
            "Width reserved for the method badge.",
            "sidebar_tag_width",
            number(self.metrics.sidebar_tag_width),
        );
        push_key(
            &mut out,
            "Width of the sidebar resize grip.",
            "sidebar_grip_width",
            number(self.metrics.sidebar_grip_width),
        );
        push_key(
            &mut out,
            "Width of the method dropdown.",
            "method_menu_width",
            number(self.metrics.method_menu_width),
        );
        push_key(
            &mut out,
            "Width of the AI panel resize grip.",
            "ai_grip_width",
            number(self.metrics.ai_grip_width),
        );
        push_key(
            &mut out,
            "Space between AI transcript messages.",
            "ai_message_gap",
            number(self.metrics.ai_message_gap),
        );
        push_key(
            &mut out,
            "Tallest the AI composer grows before it scrolls.",
            "ai_composer_max_height",
            number(self.metrics.ai_composer_max_height),
        );
        push_key(
            &mut out,
            "Characters of a tool result the AI transcript shows.",
            "ai_tool_result_preview",
            number(self.metrics.ai_tool_result_preview),
        );
        push_key(
            &mut out,
            "How far one arrow key moves a resize grip.",
            "resize_step",
            number(self.metrics.resize_step),
        );
        push_key(
            &mut out,
            "Maximum toast width.",
            "toast_max_width",
            number(self.metrics.toast_max_width),
        );
        out
    }

    /// Ready-to-paste instructions for the user's AI agent, naming the exact file.
    pub fn prompt(&self, path: &Path) -> String {
        format!(
            "Edit my apix theme file at {path}.\n\n\
             It is TOML. Each key has a short comment above it explaining what it changes; \
             read them before editing. Long, descriptive key names: colours end in _color, \
             sizes are in points.\n\
             Keep the key names; change only the values I ask for. Every key is optional: \
             deleting one falls back to the built-in default. Set `name` to a short title: \
             the theme picker in Preferences shows it.\n\n\
             Keep contrast in both light and dark themes: never light text on a light background, \
             and never dark or grayish text on a dark background. Check muted and faint text \
             against the surface it sits on.\n\n\
             Sections: [method_colors], [status_colors], [syntax_colors], [timing_colors], \
             [typography.<role>] (family \"sans\" | \"mono\" | a font name, size, weight, \
             line_height, letter_spacing, italic, tabular_numbers), [spacing], [radii], \
             [metrics].\n\n\
             When done, save the file and tell me to press \"Reload theme\" in apix Preferences \
             (or restart apix): you cannot click it yourself.",
            path = path.display()
        )
    }
}

/// One selectable theme: a built-in default or a file in the themes folder.
#[derive(Clone, Debug)]
pub struct ThemeEntry {
    pub name: String,
    /// `dark`, `light` or the theme file's name.
    pub id: String,
    pub path: Option<std::path::PathBuf>,
    /// Background, raised surface and accent, for the picker's swatch.
    pub swatch: [Color; 3],
}

pub const DEFAULT_DARK: &str = "Default dark";
pub const DEFAULT_LIGHT: &str = "Default light";

impl ThemeEntry {
    /// The two built-ins plus every `*.toml` in `themes_dir`, sorted by name.
    ///
    /// Reads each file to get its `name`; call it off the UI thread.
    pub fn library(themes_dir: &Path) -> Vec<ThemeEntry> {
        let mut entries = vec![
            Self::builtin(DEFAULT_DARK, "dark", &Theme::dark()),
            Self::builtin(DEFAULT_LIGHT, "light", &Theme::light()),
        ];
        let Ok(dir) = fs::read_dir(themes_dir) else {
            return entries;
        };
        let mut files: Vec<std::path::PathBuf> = dir
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
            .collect();
        files.sort();
        for path in files {
            let config = ThemeConfig::load(&path);
            let theme = config.to_theme();
            let id = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let name = config
                .name
                .clone()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| {
                    path.file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
            entries.push(Self {
                name,
                id,
                path: Some(path),
                swatch: swatch(&theme),
            });
        }
        entries.sort_by(|a, b| {
            let builtin = |entry: &ThemeEntry| entry.path.is_none();
            builtin(b)
                .cmp(&builtin(a))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        entries
    }

    fn builtin(name: &str, id: &str, theme: &Theme) -> Self {
        Self {
            name: name.to_string(),
            id: id.to_string(),
            path: None,
            swatch: swatch(theme),
        }
    }

    /// The theme this entry stands for; a missing or broken file falls back to dark.
    pub fn theme(&self) -> Theme {
        match &self.path {
            None if self.id == "light" => Theme::light(),
            None => Theme::dark(),
            Some(path) => ThemeConfig::load(path).to_theme(),
        }
    }
}

fn swatch(theme: &Theme) -> [Color; 3] {
    [theme.bg, theme.surface_raised, theme.accent]
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self::from_theme(&Theme::dark())
    }
}

impl Default for MethodColorConfig {
    fn default() -> Self {
        ThemeConfig::default().method_colors
    }
}

impl Default for StatusColorConfig {
    fn default() -> Self {
        ThemeConfig::default().status_colors
    }
}

impl Default for SyntaxColorConfig {
    fn default() -> Self {
        ThemeConfig::default().syntax_colors
    }
}

impl Default for TimingColorConfig {
    fn default() -> Self {
        ThemeConfig::default().timing_colors
    }
}

impl Default for TypographyConfig {
    fn default() -> Self {
        ThemeConfig::default().typography
    }
}

impl Default for SpacingConfig {
    fn default() -> Self {
        ThemeConfig::default().spacing
    }
}

impl Default for RadiiConfig {
    fn default() -> Self {
        ThemeConfig::default().radii
    }
}

impl Default for MetricsConfig {
    fn default() -> Self {
        ThemeConfig::default().metrics
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_color(theme: &Theme) -> Vec<String> {
        let colors = vec![
            theme.bg,
            theme.surface,
            theme.surface_raised,
            theme.border,
            theme.text,
            theme.text_muted,
            theme.text_faint,
            theme.accent,
            theme.on_accent,
            theme.focus_ring,
            theme.success,
            theme.warn,
            theme.error,
            theme.info,
            theme.selection,
            theme.hover,
            theme.scrim,
            theme.method.get,
            theme.method.post,
            theme.method.put,
            theme.method.patch,
            theme.method.delete,
            theme.method.other,
            theme.status.success,
            theme.status.redirect,
            theme.status.client_error,
            theme.status.server_error,
            theme.status.other,
            theme.syntax.plain,
            theme.syntax.key,
            theme.syntax.string,
            theme.syntax.number,
            theme.syntax.literal,
            theme.syntax.punct,
            theme.syntax.tag,
            theme.syntax.attr,
            theme.syntax.comment,
            theme.syntax.error,
            theme.timing.dns,
            theme.timing.connect,
            theme.timing.tls,
            theme.timing.ttfb,
            theme.timing.download,
        ];
        colors.into_iter().map(Color::hex).collect()
    }

    #[test]
    fn the_builtin_palette_round_trips_through_the_file_format() {
        for theme in [Theme::dark(), Theme::light()] {
            let again = ThemeConfig::from_theme(&theme).to_theme();
            assert_eq!(every_color(&again), every_color(&theme));
            assert_eq!(again.fonts.ui, theme.fonts.ui);
            assert_eq!(again.spacing, theme.spacing);
            assert_eq!(again.radii, theme.radii);
            assert_eq!(again.metrics, theme.metrics);
        }
    }

    #[test]
    fn the_documented_file_parses_back_to_the_same_config() {
        let config = ThemeConfig::default();
        let text = config.documented_toml();
        let parsed: ThemeConfig = toml::from_str(&text).unwrap();
        assert_eq!(parsed, config, "a key is missing from the documented file");
    }

    #[test]
    fn a_partial_file_overrides_only_the_tokens_it_names() {
        let toml = format!("background_color = \"{}\"", Theme::light().bg.hex());
        let config: ThemeConfig = toml::from_str(&toml).unwrap();
        assert_eq!(config.background_color, Theme::light().bg.hex());
        let theme = config.to_theme();
        assert_eq!(theme.bg.hex(), Theme::light().bg.hex());
        assert_eq!(theme.text.hex(), Theme::dark().text.hex());
        assert_eq!(theme.timing.dns.hex(), Theme::dark().timing.dns.hex());
    }

    #[test]
    fn a_partial_font_table_keeps_the_other_attributes_of_that_role() {
        let config: ThemeConfig = toml::from_str("[typography.body_text]\nsize = 20.0").unwrap();
        let theme = config.to_theme();
        assert_eq!(theme.fonts.ui.size, 20.0);
        assert_eq!(theme.fonts.ui.weight, Theme::dark().fonts.ui.weight);
        assert_eq!(
            theme.fonts.ui.line_height,
            Theme::dark().fonts.ui.line_height
        );
    }

    #[test]
    fn italic_and_a_named_font_family_apply() {
        let config: ThemeConfig = toml::from_str(
            "[typography.title_text]\nitalic = true\nfamily = \"Avenir\"\nweight = 700.0",
        )
        .unwrap();
        let theme = config.to_theme();
        assert!(theme.fonts.title.italic);
        assert_eq!(theme.fonts.title.weight, 700.0);
        assert_eq!(theme.fonts.title.family, Family::Named("Avenir"));
    }

    #[test]
    fn spacing_and_radii_apply() {
        let config: ThemeConfig =
            toml::from_str("[spacing]\nsmall = 11.0\n[radii]\nlarge = 20.0").unwrap();
        let theme = config.to_theme();
        assert_eq!(theme.spacing.small, 11.0);
        assert_eq!(theme.radii.large, 20.0);
        assert_eq!(theme.spacing.medium, Theme::dark().spacing.medium);
    }

    #[test]
    fn an_unparseable_color_keeps_the_builtin_one() {
        let config: ThemeConfig =
            toml::from_str("background_color = \"not-a-color\"\naccent_color = \"\"").unwrap();
        let theme = config.to_theme();
        assert_eq!(theme.bg.hex(), Theme::dark().bg.hex());
        assert_eq!(theme.accent.hex(), Theme::dark().accent.hex());
    }

    #[test]
    fn load_never_writes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("themes").join("theme.toml");
        assert_eq!(ThemeConfig::load(&path), ThemeConfig::default());
        assert!(
            !path.exists(),
            "startup must not freeze today's defaults on disk"
        );
    }

    #[test]
    fn load_or_create_writes_the_default_file_once_and_then_reads_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("themes").join("theme.toml");
        assert!(!path.exists());

        let created = ThemeConfig::load_or_create(&path);
        assert_eq!(created, ThemeConfig::default());
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("[method_colors]") && text.contains("[timing_colors]"));
        assert!(text.contains("# Window background"), "keys are documented");

        let edited = format!("accent_color = \"{}\"", Theme::light().accent.hex());
        fs::write(&path, &edited).unwrap();
        let loaded = ThemeConfig::load_or_create(&path);
        assert_eq!(loaded.accent_color, Theme::light().accent.hex());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            edited,
            "never overwritten"
        );
    }

    #[test]
    fn a_legacy_json_file_is_still_read() {
        let dir = tempfile::tempdir().unwrap();
        let toml_path = dir.path().join("theme.toml");
        let json_path = dir.path().join("theme.json");
        let green = format!("#{}", "112233");
        let json = format!(
            "{{\"bg\":\"{}\",\"method\":{{\"get\":\"{green}\"}}}}",
            Theme::light().bg.hex()
        );
        fs::write(&json_path, json).unwrap();
        let config = ThemeConfig::load_with_legacy(&toml_path, &json_path);
        let theme = config.to_theme();
        assert_eq!(theme.bg.hex(), Theme::light().bg.hex());
        assert!(theme.method.get.hex().starts_with(&green));
        assert!(!toml_path.exists(), "reading a legacy file writes nothing");
    }

    #[test]
    fn a_broken_file_falls_back_to_the_builtin_palette() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("theme.toml");
        fs::write(&path, "this is [ not toml").unwrap();
        assert_eq!(ThemeConfig::load(&path), ThemeConfig::default());
    }

    #[test]
    fn the_library_lists_the_defaults_then_named_files() {
        let dir = tempfile::tempdir().unwrap();
        let toml = format!(
            "name = \"Sunset\"\nbackground_color = \"{}\"\n",
            Theme::light().bg.hex()
        );
        std::fs::write(dir.path().join("sunset.toml"), toml).unwrap();
        let library = ThemeEntry::library(dir.path());
        assert_eq!(library[0].id, "dark");
        assert_eq!(library[1].id, "light");
        let sunset = library
            .iter()
            .find(|entry| entry.id == "sunset.toml")
            .expect("the file theme");
        assert_eq!(sunset.name, "Sunset");
        assert_eq!(sunset.theme().bg.hex(), Theme::light().bg.hex());
        assert_eq!(sunset.swatch[0].hex(), Theme::light().bg.hex());
    }

    #[test]
    fn the_prompt_names_the_file_and_every_section() {
        let path = Path::new("/home/someone/theme.toml");
        let prompt = ThemeConfig::default().prompt(path);
        assert!(prompt.contains("/home/someone/theme.toml"));
        for section in [
            "method_colors",
            "status_colors",
            "syntax_colors",
            "timing_colors",
            "typography",
            "spacing",
            "radii",
            "metrics",
            "Reload theme",
        ] {
            assert!(prompt.contains(section), "missing {section} in {prompt}");
        }
    }
}
