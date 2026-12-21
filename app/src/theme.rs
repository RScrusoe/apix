//! The only place that names colors, font sizes, spacing and radii. Everything else asks the
//! `Theme` for a semantic token.

use apix_core::Method;
use apix_format::Token;
use rune::{Color, Family, TextStyle};
use rune_kit::{Kit, PaletteFocus, PaletteSeed};

pub mod layout {
    /// Height of the integrated titlebar: the top bar of the left-most pane.
    pub const TITLEBAR: f32 = 60.0;
    /// One centre line for everything in the titlebar band, in points from the window top:
    /// the macOS traffic lights, the tab strip's toggles and tabs, and the sidebar header's
    /// actions. Rune centres the traffic lights in the band it is given
    /// (`Titlebar::mac_chrome`: top = (TITLEBAR - 14) / 2), so their centre is half the band.
    /// `theme::tests` checks this value against that formula.
    pub const TITLEBAR_CENTER_Y: f32 = 30.0;
    /// Launch size; the request/response split starts at half the space below the titlebar.
    pub const DEFAULT_WINDOW_WIDTH: f32 = 1280.0;
    pub const DEFAULT_WINDOW_HEIGHT: f32 = 820.0;
    /// What the main column keeps when the AI panel is open: below this the panel gives way,
    /// then the sidebar does.
    pub const MAIN_MIN_WIDTH: f32 = 560.0;
    /// Below this main-column width the Send button drops its keycap hint so the URL field
    /// keeps room to show a host.
    pub const COMPACT_URL_BAR_WIDTH: f32 = 720.0;
}

pub mod tabs {
    /// The one height of a tab row: request editor and response use the same.
    pub const HEIGHT: f32 = 32.0;
    /// The active tab's underline.
    pub const UNDERLINE: f32 = 2.0;
    /// The open-request tab strip: the active chip's 1 px border and soft shadow lift it off
    /// the strip, while an inactive chip has no fill at all.
    pub const ACTIVE_SHADOW_Y: f32 = 1.0;
    pub const ACTIVE_SHADOW_BLUR: f32 = 6.0;
    pub const ACTIVE_SHADOW_ALPHA: f32 = 0.45;
    /// How much of its method colour an inactive open-request tab keeps.
    pub const INACTIVE_METHOD_ALPHA: f32 = 0.6;
}

pub mod sidebar {
    //! The collections panel's search field.

    /// Same height as the request editor's inputs.
    pub const SEARCH_HEIGHT: f32 = 28.0;
    pub const SEARCH_ICON: f32 = 13.0;
    /// Between the magnifier and the text, and around both.
    pub const SEARCH_GAP: f32 = 6.0;

    /// One square size for every header action button, so the set aligns.
    pub const HEADER_ACTION: f32 = 28.0;
    /// One glyph size inside a header action button.
    pub const HEADER_ACTION_ICON: f32 = 16.0;
    /// Between two header action buttons.
    pub const HEADER_ACTION_GAP: f32 = 2.0;
}

pub mod request_editor {
    pub const MIN_HEIGHT: f32 = 160.0;
    /// Ceiling for a stored height. The live pane is capped by the window instead (the
    /// divider can drag it nearly full-window), so this only keeps saved values sane.
    pub const MAX_HEIGHT: f32 = 4_000.0;
    /// Content-sized height never takes more than this share of the window.
    pub const AUTO_MAX_FRACTION: f32 = 0.40;
    /// Content-sized floor: the tab bar plus one input row, so an empty tab hugs its "+ Add" row.
    pub const AUTO_MIN_HEIGHT: f32 = 80.0;
    pub const RESIZE_GRIP_HEIGHT: f32 = 6.0;
    /// A 1 px divider (under the tabs, or between the URL bar and the request pane).
    pub const HAIRLINE_HEIGHT: f32 = 1.0;
    /// One line of a section label or hint.
    pub const TEXT_LINE_HEIGHT: f32 = 16.0;
    pub const TAB_BAR_HEIGHT: f32 = super::tabs::HEIGHT;
    /// Open-request tab strip, above the request editor's own tabs: the titlebar band itself,
    /// so its controls centre on the same line as the traffic lights.
    pub const TAB_STRIP_HEIGHT: f32 = super::layout::TITLEBAR;
    pub const TAB_CHIP_HEIGHT: f32 = 26.0;
    pub const TAB_CHIP_MAX_WIDTH: f32 = 240.0;
    pub const TAB_TITLE_MAX_WIDTH: f32 = 150.0;
    /// Characters kept in a tab title before it is shortened in the middle.
    pub const TAB_TITLE_MAX_CHARS: usize = 28;
    pub const TAB_CLOSE_SIZE: f32 = 18.0;
    pub const TAB_ADD_SIZE: f32 = 24.0;
    /// The unsaved-edits dot beside a tab's title.
    pub const TAB_DIRTY_DOT: f32 = 6.0;
    pub const ICON_BUTTON: f32 = 26.0;
    /// The glyph inside a request-tab action button.
    pub const TAB_ACTION_ICON: f32 = 14.0;
    pub const CHECKBOX: f32 = 20.0;
    pub const INPUT_HEIGHT: f32 = 28.0;
    pub const ROW_HEIGHT: f32 = 32.0;
    /// A row's trailing action button (×) at rest: visible enough to read when focused,
    /// brightened while the row is hovered.
    pub const ROW_ACTION_REST_OPACITY: f32 = 0.35;
    pub const FIELD_NAME_WIDTH: f32 = 220.0;
    pub const LABEL_WIDTH: f32 = 76.0;
    pub const MODE_SELECT_WIDTH: f32 = 92.0;
    pub const CONTENT_TYPE_SELECT_WIDTH: f32 = 240.0;
    pub const RAW_BODY_LINE_HEIGHT: f32 = 18.0;
    /// The raw body editor opens at least this many lines tall before it scrolls.
    pub const RAW_BODY_MIN_ROWS: usize = 8;
    pub const MAX_BODY_FORMAT_BYTES: usize = 1_048_576;
    /// GraphQL editors grow with their text between these row counts.
    pub const GRAPHQL_MIN_ROWS: usize = 3;
    pub const GRAPHQL_MAX_ROWS: usize = 10;
    /// The editors sit side by side (query 60%, variables 40%) once the body pane is this wide.
    pub const GRAPHQL_SIDE_BY_SIDE_WIDTH: f32 = 720.0;
    pub const PART_NAME_WIDTH: f32 = 180.0;
    pub const CONTENT_TYPE_MENU_WIDTH: f32 = 320.0;
    /// The eye glyph inside a secret field's reveal button.
    pub const REVEAL_ICON: f32 = 14.0;
    /// A row switched off (its checkbox unchecked) still reads, but clearly inactive.
    pub const DISABLED_OPACITY: f32 = 0.5;
}

pub mod response {
    /// The response pane always keeps this much height; the request pane shrinks first.
    pub const MIN_HEIGHT: f32 = 200.0;
    /// The last reply stays readable while a re-send is in flight, but clearly stale.
    pub const STALE_OPACITY: f32 = 0.55;
    /// Height of the "Sending…" chip row above the stale reply.
    pub const STATUS_HEIGHT: f32 = 36.0;
    /// Height of the "Previous response" disclosure row under an error.
    pub const PREVIOUS_ROW_HEIGHT: f32 = 30.0;
    /// A square action button in the response tab row (wrap, copy, save, cURL).
    pub const ACTION_BUTTON: f32 = 24.0;
    /// The glyph inside an action button.
    pub const ACTION_ICON: f32 = 14.0;
    /// Response tables (headers, cookies): the narrowest each column gets.
    pub const TABLE_NAME_MIN: f32 = 140.0;
    pub const TABLE_VALUE_MIN: f32 = 160.0;
    pub const TABLE_DOMAIN_MIN: f32 = 120.0;
    pub const TABLE_PATH_MIN: f32 = 80.0;
    pub const TABLE_EXPIRES_MIN: f32 = 140.0;
    /// The error card: its width, the danger icon and the action buttons.
    pub const ERROR_CARD_WIDTH: f32 = 440.0;
    pub const ERROR_ICON: f32 = 16.0;
    pub const ERROR_BUTTON_HEIGHT: f32 = 28.0;
    /// The "Truncated" warning tag in the status row, and its hover explanation.
    pub const TRUNCATION_BADGE_HEIGHT: f32 = 18.0;
    pub const TRUNCATION_CARD_WIDTH: f32 = 300.0;
}

pub mod empty {
    //! The "nothing sent yet" card and its action rows.

    pub const CARD_WIDTH: f32 = 360.0;
    pub const ACTION_HEIGHT: f32 = 32.0;
}

pub mod history {
    //! The response history strip and the menu it opens.

    pub const MENU_WIDTH: f32 = 320.0;
}

pub mod request_history {
    //! The global request history table's fixed columns: status, duration and age.

    pub const STATUS_COLUMN: f32 = 36.0;
    pub const TIME_COLUMN: f32 = 64.0;
    pub const AGE_COLUMN: f32 = 64.0;
}

pub mod timing {
    //! The inline timing bar in the response status row, and the breakdown it opens on hover.

    /// The response status row: status, reason, total, size, timing bar and history chip.
    pub const STATUS_ROW_HEIGHT: f32 = 32.0;
    /// The inline waterfall bar.
    pub const BAR_WIDTH: f32 = 120.0;
    pub const BAR_HEIGHT: f32 = 6.0;
    pub const BAR_GAP: f32 = 2.0;
    /// The hover breakdown card.
    pub const CARD_WIDTH: f32 = 280.0;
    pub const CARD_LABEL_WIDTH: f32 = 64.0;
    pub const CARD_BAR_WIDTH: f32 = 120.0;
    pub const CARD_BAR_HEIGHT: f32 = 4.0;
    pub const CARD_ROW_HEIGHT: f32 = 18.0;
    /// The status pill in the row.
    pub const PILL_HEIGHT: f32 = 22.0;
}

pub mod find {
    //! The floating find bar over the response body.

    pub const BAR_WIDTH: f32 = 320.0;
    pub const HEIGHT: f32 = 36.0;
    pub const INPUT_HEIGHT: f32 = 26.0;
    pub const ICON: f32 = 14.0;
    pub const BUTTON: f32 = 22.0;
}

pub mod ai {
    /// Width of the right-side chat panel.
    pub const PANEL_WIDTH: f32 = 360.0;
    pub const PANEL_MIN_WIDTH: f32 = 280.0;
    /// The panel never gets wider than this, whatever the window.
    pub const PANEL_MAX_WIDTH: f32 = 480.0;
    /// Nor wider than this share of the window, so it stays a side panel on small screens.
    pub const PANEL_MAX_FRACTION: f32 = 0.40;
    /// The draggable strip on the panel's leading edge.
    pub const HEADER_HEIGHT: f32 = 44.0;
    /// Tallest the expanded raw-JSON block of a tool card grows before it scrolls.
    pub const TOOL_JSON_MAX_HEIGHT: f32 = 220.0;
    /// The tool card's title row: the disclosure's hit target, so at least 20 px.
    pub const TOOL_TITLE_HEIGHT: f32 = 24.0;
    /// A header action button on the AI panel (new chat, close), and its glyph.
    pub const HEADER_ACTION: f32 = 26.0;
    pub const HEADER_ICON: f32 = 14.0;
    /// A starter prompt chip in the empty transcript.
    pub const STARTER_CHIP_HEIGHT: f32 = 26.0;
}

pub mod environment {
    //! The environments dialog: an environment list beside an editable variable table.

    /// Two panes need room: the list and the key/value table.
    pub const WIDTH: f32 = 760.0;
    pub const MAX_HEIGHT: f32 = 600.0;
    pub const HEADER_HEIGHT: f32 = 52.0;
    pub const FOOTER_HEIGHT: f32 = 52.0;
    pub const ROW_HEIGHT: f32 = 30.0;
    pub const INPUT_HEIGHT: f32 = 30.0;
    pub const LIST_WIDTH: f32 = 220.0;
    /// Preferred height of the two-pane working area: the variable table needs a bounded
    /// height to scroll in, and short windows shrink it so the footer stays visible.
    pub const PANES_HEIGHT: f32 = 380.0;
    pub const VARIABLE_INPUT_HEIGHT: f32 = 24.0;
    /// The enable and secret columns of the variable table.
    pub const CHECK_COLUMN: f32 = 34.0;
    pub const CHECKBOX: f32 = 20.0;
    pub const ICON_BUTTON: f32 = 22.0;
    pub const ICON: f32 = 13.0;
    /// A switched-off variable still reads, but clearly inactive.
    pub const DISABLED_OPACITY: f32 = 0.45;
}

pub mod palette {
    //! The command palette: grouped rows under a search field.

    pub const WIDTH: f32 = 560.0;
    /// A group heading, shorter than a row so groups read as labels.
    pub const GROUP_HEIGHT: f32 = 24.0;
    pub const ROW_HEIGHT: f32 = 36.0;
}

pub mod cheat_sheet {
    //! The keyboard-shortcut dialog: two columns of grouped rows under a search field.

    /// Wide enough for two columns of "title … keycaps".
    pub const WIDTH: f32 = 720.0;
    pub const ROW_HEIGHT: f32 = 26.0;
    /// The search field's row: the text line sits inside it, so this is the hit area.
    pub const SEARCH_HEIGHT: f32 = 30.0;
    /// The scrolling body never shrinks below this, even in a tiny window.
    pub const MIN_BODY_HEIGHT: f32 = 160.0;
    /// Padding, title, search field and their gaps: everything above the body.
    pub const CHROME_HEIGHT: f32 = 132.0;
}

pub mod url_bar {
    //! Method pill, URL field and the Send / Cancel button.

    /// Height of every control in the bar: method pill, URL field and button.
    pub const CONTROL_HEIGHT: f32 = 36.0;
    /// Square size of the sidebar and AI toggle buttons.
    pub const ICON_BUTTON: f32 = 32.0;
    /// Glyph size inside a toggle button.
    pub const ICON: f32 = 18.0;
    /// The method pill's slot, wide enough for `OPTIONS` at the pill font.
    pub const METHOD_WIDTH: f32 = 76.0;
    /// Spinner size in the Cancel button while a request is in flight.
    pub const SPINNER: f32 = 14.0;
    /// The Send button when it shows its keycap hint.
    pub const SEND_WIDTH: f32 = 132.0;
    /// The Send button below `layout::COMPACT_URL_BAR_WIDTH`, without the keycap.
    pub const COMPACT_SEND_WIDTH: f32 = 88.0;
    /// The URL field takes the row's leftover width…
    pub const FIELD_GROW: f32 = 1.0;
    /// …but may clip to nothing, so a long URL never widens the bar.
    pub const FIELD_MIN_WIDTH: f32 = 0.0;
    /// Offset of a focus ring from its control's edge.
    pub const FOCUS_RING_OFFSET: f32 = 1.0;
    /// A focus ring drawn flush with the edge (inside the URL field).
    pub const FOCUS_RING_FLUSH: f32 = 0.0;
}

pub mod alpha {
    //! Opacities applied to a theme colour. Each name says what the layer means, so two
    //! places that paint the same kind of layer share one token even in different views.

    /// No fill at rest: the element only paints a background while hovered or active.
    pub const TRANSPARENT: f32 = 0.0;
    /// Hover on an accent-filled control: primary button, switch, Send.
    pub const ACCENT_HOVER: f32 = 0.85;
    /// A faint wash of a tone colour behind text in that same tone: status pill,
    /// truncation badge, toast action.
    pub const TONE_TINT: f32 = 0.16;
    /// The same wash, a step stronger while hovered.
    pub const TONE_TINT_HOVER: f32 = 0.28;
    /// The drop-into target row in the sidebar.
    pub const DROP_TARGET: f32 = 0.16;
    /// A method pill or tag: its method colour, barely there.
    pub const METHOD_TAG: f32 = 0.14;
    /// Hover on a method pill or tag.
    pub const METHOD_TAG_HOVER: f32 = 0.22;
    /// A destructive button's fill, and its hover.
    pub const DANGER: f32 = 0.14;
    pub const DANGER_HOVER: f32 = 0.22;
    /// A warning border around a warning-tinted badge.
    pub const WARN_BORDER: f32 = 0.4;
    /// The hairline border of a toast, in its tone.
    pub const TOAST_BORDER: f32 = 0.5;
    /// A row that is marked but not the active one: the selection, softened.
    pub const MARKED_ROW: f32 = 0.55;
    /// The selected match in a find result or body search.
    pub const MATCH: f32 = 0.58;
    /// A disabled control that keeps its accent identity, dimmed.
    pub const DISABLED: f32 = 0.45;
}

#[derive(Clone, Copy)]
pub struct MethodColors {
    pub get: Color,
    pub post: Color,
    pub put: Color,
    pub patch: Color,
    pub delete: Color,
    pub other: Color,
}

#[derive(Clone, Copy)]
pub struct StatusColors {
    pub success: Color,
    pub redirect: Color,
    pub client_error: Color,
    pub server_error: Color,
    pub other: Color,
}

#[derive(Clone, Copy)]
pub struct SyntaxColors {
    pub plain: Color,
    pub key: Color,
    pub string: Color,
    pub number: Color,
    pub literal: Color,
    pub punct: Color,
    pub tag: Color,
    pub attr: Color,
    pub comment: Color,
    pub error: Color,
}

#[derive(Clone, Copy)]
pub struct TimingColors {
    pub dns: Color,
    pub connect: Color,
    pub tls: Color,
    pub ttfb: Color,
    pub download: Color,
}

/// Every text style in the app. Each field is one reusable role, never a one-off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Typography {
    pub ui: TextStyle,
    pub ui_medium: TextStyle,
    pub small: TextStyle,
    pub small_medium: TextStyle,
    pub title: TextStyle,
    pub pill: TextStyle,
    pub mono: TextStyle,
    pub mono_url: TextStyle,
    pub numeric: TextStyle,
    pub tag: TextStyle,
    pub keycap: TextStyle,
}

/// The spacing scale. Views only use these steps, never ad-hoc margins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacing {
    pub x_small: f32,
    pub small: f32,
    pub medium: f32,
    pub large: f32,
    pub x_large: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    pub small: f32,
    pub medium: f32,
    pub large: f32,
    pub pill: f32,
}

/// Visual metrics that are safe to reflow. Structural window/editor sizes stay as constants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub hairline_border_width: f32,
    pub focus_ring_width: f32,
    pub focus_ring_gap: f32,
    pub sidebar_row_height: f32,
    pub sidebar_indent: f32,
    pub sidebar_chevron_lane: f32,
    pub sidebar_tag_width: f32,
    pub sidebar_grip_width: f32,
    pub method_menu_width: f32,
    pub toast_max_width: f32,
    /// Draggable strip on the AI panel's leading edge.
    pub ai_grip_width: f32,
    /// Space between transcript messages.
    pub ai_message_gap: f32,
    /// Tallest the AI composer grows before it scrolls.
    pub ai_composer_max_height: f32,
    /// Characters of a tool result the AI transcript shows.
    pub ai_tool_result_preview: f32,
    /// How far one arrow key moves a resize grip.
    pub resize_step: f32,
}

// Tokens the first milestone does not paint yet stay defined so the palette is complete.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color,
    pub surface: Color,
    pub surface_raised: Color,
    pub border: Color,
    pub text: Color,
    pub text_muted: Color,
    pub text_faint: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub focus_ring: Color,
    pub success: Color,
    pub warn: Color,
    pub error: Color,
    pub info: Color,
    pub selection: Color,
    pub hover: Color,
    pub scrim: Color,
    pub method: MethodColors,
    pub status: StatusColors,
    pub syntax: SyntaxColors,
    pub timing: TimingColors,
    pub fonts: Typography,
    pub spacing: Spacing,
    pub radii: Radii,
    pub metrics: Metrics,
}

fn hex(literal: &str) -> Color {
    rune::color::hex(literal).unwrap_or_else(|| panic!("bad color literal {literal}"))
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            ui: TextStyle::new(13.0, 400.0).lh(18.0),
            ui_medium: TextStyle::new(13.0, 500.0).lh(18.0),
            small: TextStyle::new(12.0, 400.0).lh(16.0),
            small_medium: TextStyle::new(12.0, 500.0).lh(16.0),
            title: TextStyle::new(15.0, 600.0).lh(20.0).tracking(-0.1),
            pill: TextStyle::new(12.0, 600.0).lh(16.0).tracking(0.3),
            mono: TextStyle::new(12.5, 400.0)
                .lh(18.0)
                .family(Family::SystemMono),
            mono_url: TextStyle::new(13.5, 400.0)
                .lh(20.0)
                .family(Family::SystemMono),
            numeric: TextStyle::new(12.0, 500.0).lh(16.0).features("'tnum' 1"),
            tag: TextStyle::new(9.5, 700.0).lh(12.0).tracking(0.4),
            keycap: TextStyle::new(11.5, 500.0).lh(16.0).features("'tnum' 1"),
        }
    }
}

impl Default for Spacing {
    fn default() -> Self {
        Self {
            x_small: 4.0,
            small: 8.0,
            medium: 12.0,
            large: 16.0,
            x_large: 24.0,
        }
    }
}

impl Default for Radii {
    fn default() -> Self {
        Self {
            small: 4.0,
            medium: 6.0,
            large: 10.0,
            pill: 999.0,
        }
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            hairline_border_width: 1.0,
            focus_ring_width: 2.0,
            focus_ring_gap: 0.0,
            sidebar_row_height: 28.0,
            sidebar_indent: 14.0,
            sidebar_chevron_lane: 16.0,
            sidebar_tag_width: 48.0,
            sidebar_grip_width: 6.0,
            method_menu_width: 180.0,
            toast_max_width: 520.0,
            ai_grip_width: 6.0,
            ai_message_gap: 8.0,
            ai_composer_max_height: 120.0,
            ai_tool_result_preview: 600.0,
            resize_step: 16.0,
        }
    }
}

impl Theme {
    pub fn dark() -> Self {
        let success = hex("#46c98b");
        let warn = hex("#f2a93b");
        let error = hex("#f2555a");
        let info = hex("#5aa9ff");
        let accent = hex("#7c83ff");
        let text = hex("#ececf0");
        let text_muted = hex("#9a9aa6");
        // 5.2:1 on surface_raised; anything darker drops below 4.5:1.
        let text_faint = hex("#8c8c98");
        Self {
            dark: true,
            bg: hex("#0b0b0d"),
            surface: hex("#111114"),
            surface_raised: hex("#18181c"),
            border: hex("#24242a"),
            text,
            text_muted,
            text_faint,
            accent,
            on_accent: hex("#0b0b0d"),
            focus_ring: hex("#8b92ff"),
            success,
            warn,
            error,
            info,
            selection: accent.alpha(0.28),
            hover: hex("#ffffff").alpha(0.05),
            scrim: hex("#000000").alpha(0.55),
            method: MethodColors {
                get: success,
                post: warn,
                put: info,
                patch: hex("#b48bff"),
                delete: error,
                other: text_muted,
            },
            status: StatusColors {
                success,
                redirect: info,
                client_error: warn,
                server_error: error,
                other: text_muted,
            },
            syntax: SyntaxColors {
                plain: text,
                key: hex("#8fb4ff"),
                string: hex("#98d8a3"),
                number: hex("#f0b36b"),
                literal: hex("#d79bff"),
                punct: hex("#7b7b88"),
                tag: hex("#ff8fa0"),
                attr: hex("#f0b36b"),
                comment: text_faint,
                error,
            },
            timing: TimingColors {
                dns: hex("#7aa2ff"),
                connect: hex("#b48bff"),
                tls: hex("#ff8fc2"),
                ttfb: warn,
                download: success,
            },
            fonts: Typography::default(),
            spacing: Spacing::default(),
            radii: Radii::default(),
            metrics: Metrics::default(),
        }
    }

    #[allow(dead_code)]
    /// Placeholder until a light mode is designed; keeps every token defined and legible.
    pub fn light() -> Self {
        let success = hex("#1f9d62");
        let warn = hex("#c77a0a");
        let error = hex("#d8353b");
        let info = hex("#2573d9");
        let accent = hex("#4f56e8");
        let text = hex("#17171c");
        let text_muted = hex("#5d5d69");
        let text_faint = hex("#6b6b76");
        Self {
            dark: false,
            bg: hex("#fafafb"),
            surface: hex("#ffffff"),
            surface_raised: hex("#f2f2f5"),
            border: hex("#e2e2e8"),
            text,
            text_muted,
            text_faint,
            accent,
            on_accent: hex("#ffffff"),
            focus_ring: hex("#5a61f0"),
            success,
            warn,
            error,
            info,
            selection: accent.alpha(0.18),
            hover: hex("#000000").alpha(0.05),
            scrim: hex("#000000").alpha(0.25),
            method: MethodColors {
                get: success,
                post: warn,
                put: info,
                patch: hex("#8a56e0"),
                delete: error,
                other: text_muted,
            },
            status: StatusColors {
                success,
                redirect: info,
                client_error: warn,
                server_error: error,
                other: text_muted,
            },
            syntax: SyntaxColors {
                plain: text,
                key: hex("#2f5fd0"),
                string: hex("#1a7f45"),
                number: hex("#b3560b"),
                literal: hex("#8a3fc4"),
                punct: hex("#8a8a96"),
                tag: hex("#c42b4a"),
                attr: hex("#b3560b"),
                comment: text_faint,
                error,
            },
            timing: TimingColors {
                dns: hex("#4a78e0"),
                connect: hex("#8a56e0"),
                tls: hex("#d6458f"),
                ttfb: warn,
                download: success,
            },
            fonts: Typography::default(),
            spacing: Spacing::default(),
            radii: Radii::default(),
            metrics: Metrics::default(),
        }
    }

    pub fn method_color(&self, method: &Method) -> Color {
        match method {
            Method::Get => self.method.get,
            Method::Post => self.method.post,
            Method::Put => self.method.put,
            Method::Patch => self.method.patch,
            Method::Delete => self.method.delete,
            Method::Head | Method::Options | Method::Other(_) => self.method.other,
        }
    }

    pub fn status_color(&self, status: u16) -> Color {
        match status {
            200..=299 => self.status.success,
            300..=399 => self.status.redirect,
            400..=499 => self.status.client_error,
            500..=599 => self.status.server_error,
            _ => self.status.other,
        }
    }

    pub fn token_color(&self, token: Token) -> Color {
        let syntax = &self.syntax;
        match token {
            Token::Plain => syntax.plain,
            Token::Key => syntax.key,
            Token::String => syntax.string,
            Token::Number => syntax.number,
            Token::Literal => syntax.literal,
            Token::Punct => syntax.punct,
            Token::Tag => syntax.tag,
            Token::Attr => syntax.attr,
            Token::Comment => syntax.comment,
            Token::Error => syntax.error,
        }
    }

    /// The component kit the few kit widgets (spinner) are drawn with, seeded from this theme.
    pub fn to_kit(self) -> Kit {
        let seed = PaletteSeed {
            bg: self.bg,
            fg: self.text,
            accent: self.accent,
        };
        let mut kit = Kit::from_palette_focus(seed, PaletteFocus::Custom(self.focus_ring));
        kit.c.layer_01 = self.surface;
        kit.c.layer_02 = self.surface_raised;
        kit.c.text_base = self.text;
        kit.c.text_muted = self.text_muted;
        kit.c.text_faint = self.text_faint;
        kit.c.border_base = self.border;
        kit.c.border_focus = self.focus_ring;
        kit.c.hover = self.hover;
        kit
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;

    fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in fs::read_dir(dir).expect("read src dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    fn hex_literals(source: &str) -> Vec<String> {
        let mut found = Vec::new();
        let chars: Vec<char> = source.chars().collect();
        for (at, _) in chars.iter().enumerate().filter(|(_, c)| **c == '#') {
            let digits: String = chars[at + 1..]
                .iter()
                .take_while(|c| c.is_ascii_hexdigit())
                .collect();
            let next = chars.get(at + 1 + digits.len());
            let ends_cleanly = next.is_none_or(|c| !c.is_alphanumeric() && *c != '_');
            if matches!(digits.len(), 3 | 4 | 6 | 8) && ends_cleanly {
                found.push(format!("#{digits}"));
            }
        }
        found
    }

    /// Numeric literals handed to `.alpha(...)`, e.g. `.alpha(0.85)`.
    fn alpha_literals(source: &str) -> Vec<String> {
        let mut found = Vec::new();
        let mut rest = source;
        while let Some(at) = rest.find(".alpha(") {
            let after = &rest[at + ".alpha(".len()..];
            let literal: String = after
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
                .collect();
            if literal.chars().any(|c| c.is_ascii_digit()) {
                found.push(format!(".alpha({literal})"));
            }
            rest = after;
        }
        found
    }

    /// Colour constructors that bypass the theme's named tokens.
    fn color_constructors(source: &str) -> Vec<String> {
        let calls = [
            "Color::hex",
            "Color::rgb",
            "Color::rgba",
            "color::hex",
            "color::rgb",
            "color::rgba",
        ];
        let mut found = Vec::new();
        for call in calls {
            let mut rest = source;
            while let Some(at) = rest.find(call) {
                let next = rest[at + call.len()..].chars().next();
                if next.is_none_or(|c| !c.is_alphanumeric() && c != '_') {
                    found.push(call.to_string());
                    break;
                }
                rest = &rest[at + call.len()..];
            }
        }
        found
    }

    /// CSS colour functions written inside a string literal, e.g. `"rgba(0, 0, 0, 0.5)"`.
    fn css_color_strings(source: &str) -> Vec<String> {
        let mut found = Vec::new();
        let chars: Vec<char> = source.chars().collect();
        let (mut in_string, mut escaped) = (false, false);
        for at in 0..chars.len() {
            let c = chars[at];
            if escaped {
                escaped = false;
            } else if in_string && c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = !in_string;
            } else if in_string {
                let tail: String = chars[at..].iter().take(5).collect();
                if tail.starts_with("rgba(") {
                    found.push("rgba(".to_string());
                }
            }
        }
        found
    }

    #[test]
    fn hex_color_literals_live_only_in_theme_rs() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        let offenders: Vec<String> = files
            .iter()
            .filter(|path| path.file_name().is_some_and(|name| name != "theme.rs"))
            .flat_map(|path| {
                let source = fs::read_to_string(path).expect("read source");
                hex_literals(&source)
                    .into_iter()
                    .map(move |hit| format!("{}: {hit}", path.display()))
            })
            .collect();
        assert!(
            offenders.is_empty(),
            "hex literals outside theme.rs: {offenders:?}"
        );
    }

    #[test]
    fn the_literal_scanner_flags_colors_and_ignores_attributes() {
        assert_eq!(hex_literals("fill(\"#1a2b3c\")"), vec!["#1a2b3c"]);
        assert!(hex_literals("#[derive(Clone)] #![deny(warnings)]").is_empty());
        assert!(hex_literals("see issue #123456789").is_empty());
    }

    #[test]
    fn styling_literals_live_only_in_theme_rs() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        let mut offenders = Vec::new();
        for path in &files {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if name == "theme.rs" {
                continue;
            }
            let source = fs::read_to_string(path).expect("read source");
            let hits = alpha_literals(&source)
                .into_iter()
                .chain(
                    css_color_strings(&source)
                        .into_iter()
                        .map(|hit| format!("\"{hit}\"")),
                )
                .chain(
                    // A user theme file parses its own colour values; nothing else may.
                    (name != "theme_config.rs")
                        .then(|| color_constructors(&source))
                        .into_iter()
                        .flatten(),
                );
            offenders.extend(hits.map(|hit| format!("{}: {hit}", path.display())));
        }
        assert!(
            offenders.is_empty(),
            "styling literals outside theme.rs: {offenders:?}"
        );
    }

    #[test]
    fn the_alpha_scanner_flags_numeric_literals_only() {
        assert_eq!(
            alpha_literals(".fill(t.accent.alpha(0.85))"),
            vec![".alpha(0.85)"]
        );
        assert!(alpha_literals(".alpha(alpha::ACCENT_HOVER)").is_empty());
        assert!(alpha_literals(".alpha(t.selection)").is_empty());
    }

    #[test]
    fn the_constructor_scanner_flags_colour_calls() {
        assert_eq!(
            color_constructors("Color::hex(\"#fff\")"),
            vec!["Color::hex"]
        );
        assert_eq!(
            color_constructors("rune::color::hex(v)"),
            vec!["color::hex"]
        );
        assert!(color_constructors("theme.accent").is_empty());
    }

    #[test]
    fn the_css_scanner_flags_colour_functions_in_strings_only() {
        assert_eq!(
            css_color_strings("fill(\"rgba(0, 0, 0, 0.5)\")"),
            vec!["rgba("]
        );
        assert!(css_color_strings("let rgba = 0;").is_empty());
    }

    #[test]
    fn status_colors_follow_the_class() {
        let theme = Theme::dark();
        assert_eq!(theme.status_color(204), theme.status.success);
        assert_eq!(theme.status_color(301), theme.status.redirect);
        assert_eq!(theme.status_color(404), theme.status.client_error);
        assert_eq!(theme.status_color(503), theme.status.server_error);
        assert_eq!(theme.status_color(0), theme.status.other);
    }

    #[test]
    fn methods_map_to_their_accent_and_unknown_ones_are_muted() {
        let theme = Theme::dark();
        assert_eq!(theme.method_color(&Method::Delete), theme.method.delete);
        assert_eq!(
            theme.method_color(&Method::Other("PURGE".into())),
            theme.method.other
        );
        assert_eq!(theme.method_color(&Method::Head), theme.method.other);
    }

    #[test]
    fn every_syntax_token_has_a_color_in_both_themes() {
        let tokens = [
            Token::Plain,
            Token::Key,
            Token::String,
            Token::Number,
            Token::Literal,
            Token::Punct,
            Token::Tag,
            Token::Attr,
            Token::Comment,
            Token::Error,
        ];
        for theme in [Theme::dark(), Theme::light()] {
            for token in tokens {
                let _ = theme.token_color(token);
            }
        }
    }

    #[test]
    fn the_titlebar_centre_is_where_rune_puts_the_traffic_lights() {
        // Titlebar::mac_chrome: top = (height - TRAFFIC_LIGHT) / 2 rounded, lights 14 pt tall.
        let top = ((layout::TITLEBAR - rune::Chrome::TRAFFIC_LIGHT) / 2.0)
            .max(0.0)
            .round();
        let centre = top + rune::Chrome::TRAFFIC_LIGHT / 2.0;
        assert_eq!(layout::TITLEBAR_CENTER_Y, centre);
    }

    #[test]
    fn the_kit_takes_its_surfaces_from_the_theme() {
        let theme = Theme::dark();
        let kit = theme.to_kit();
        assert!(kit.dark);
        assert_eq!(kit.c.layer_01, theme.surface);
    }

    /// Colors are linear sRGB, so WCAG's relative luminance is a weighted sum.
    fn luminance(color: Color) -> f32 {
        0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        let (high, low) = if la > lb { (la, lb) } else { (lb, la) };
        (high + 0.05) / (low + 0.05)
    }

    #[test]
    fn every_text_token_meets_wcag_contrast_on_every_surface() {
        for theme in [Theme::dark(), Theme::light()] {
            for surface in [theme.bg, theme.surface, theme.surface_raised] {
                for (name, color) in [
                    ("text", theme.text),
                    ("text_muted", theme.text_muted),
                    ("text_faint", theme.text_faint),
                ] {
                    let ratio = contrast(color, surface);
                    assert!(
                        ratio >= 4.5,
                        "{name} is {ratio:.2}:1 on a surface, below the 4.5:1 minimum"
                    );
                }
            }
        }
    }
}
