//! All UI state and the pure transition `apply`. Side effects are returned as `Effect`s and run
//! by `effects.rs`, so every behavior here is testable without a window.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use apix_core::{Method, Request};
use apix_format::Document;
use apix_http::SendError;
use rune::{PointerPress, TextEdit};
use rune_kit::Kit;

use crate::ai::AI_MODELS;
use crate::commands::{self, CommandId};
use crate::effects::Runner;
use crate::environment::{self, EnvironmentSet, VariableEdit};
use crate::history::{self, Entry, History};
use crate::paths::Paths;
use crate::prefs::{self, Preferences};
use crate::redact;
use crate::request_editor::{self, AuthKind, BodyMode, CONTENT_TYPES, Draft, Tab as RequestTab};
use crate::sidebar::{self, LoadedRequest, OpenRequest, PendingSave, Sidebar};
use crate::tabs::{self, OpenTab};
use crate::theme::Theme;
use crate::transport::{Cancel, Reply};

pub const TICK: Duration = Duration::from_millis(100);
/// How long a toast stays up before it dismisses itself.
pub const TOAST_LIFETIME: Duration = Duration::from_secs(4);
/// Commands the palette remembers under Recent.
pub const RECENT_COMMANDS: usize = 5;
/// Typing pause before a find runs, so every keystroke doesn't scan the response.
pub const FIND_DEBOUNCE: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Body,
    Headers,
    Cookies,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseCookie {
    pub name: String,
    pub value: String,
    pub attributes: Vec<(String, Option<String>)>,
    pub raw: String,
}

/// Headers listed on the response Headers tab.
pub fn response_header_count(headers: &[(String, String)]) -> usize {
    headers.len()
}

/// Cookies listed on the response Cookies tab.
pub fn response_cookie_count(headers: &[(String, String)]) -> usize {
    parse_response_cookies(headers).len()
}

pub fn parse_response_cookies(headers: &[(String, String)]) -> Vec<ResponseCookie> {
    headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie"))
        .map(|(_, raw)| {
            let mut parts = raw.split(';');
            let pair = parts.next().unwrap_or_default().trim();
            let (name, value) = pair
                .split_once('=')
                .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
                .unwrap_or_else(|| (String::new(), String::new()));
            let attributes = parts
                .filter_map(|part| {
                    let part = part.trim();
                    if part.is_empty() {
                        return None;
                    }
                    let (name, value) =
                        part.split_once('=').map_or((part, None), |(name, value)| {
                            (name.trim(), Some(value.trim()))
                        });
                    Some((name.to_string(), value.map(str::to_string)))
                })
                .collect();
            ResponseCookie {
                name,
                value,
                attributes,
                raw: raw.clone(),
            }
        })
        .collect()
}

/// An attribute of a `Set-Cookie` value (`Domain`, `Path`, `Expires`, …), empty when absent.
pub fn cookie_attribute(cookie: &ResponseCookie, name: &str) -> String {
    cookie
        .attributes
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .and_then(|(_, value)| value.clone())
        .unwrap_or_default()
}

/// The two tables of the response pane, so a menu row and the view that draws it can never
/// disagree about what a column holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResponseTableKind {
    Headers,
    Cookies,
}

impl ResponseTableKind {
    /// Column titles, in display order.
    pub fn columns(self) -> &'static [&'static str] {
        match self {
            Self::Headers => &["Name", "Value"],
            Self::Cookies => &["Name", "Value", "Domain", "Path", "Expires"],
        }
    }

    /// How many rows the reply has in this table.
    pub fn len(self, reply: &Reply) -> usize {
        match self {
            Self::Headers => reply.response.headers.len(),
            Self::Cookies => response_cookie_count(&reply.response.headers),
        }
    }

    /// Row `index` as one string per column, empty attributes as "".
    pub fn row(self, reply: &Reply, index: usize) -> Option<Vec<String>> {
        match self {
            Self::Headers => reply
                .response
                .headers
                .get(index)
                .map(|(name, value)| vec![name.clone(), value.clone()]),
            Self::Cookies => {
                let cookies = parse_response_cookies(&reply.response.headers);
                let cookie = cookies.get(index)?;
                Some(vec![
                    cookie.name.clone(),
                    cookie.value.clone(),
                    cookie_attribute(cookie, "Domain"),
                    cookie_attribute(cookie, "Path"),
                    cookie_attribute(cookie, "Expires"),
                ])
            }
        }
    }
}

/// An open context menu on a response table: which table, row and column, and where it opened.
#[derive(Clone, Copy, Debug)]
pub struct ResponseTableMenu {
    pub kind: ResponseTableKind,
    pub row: usize,
    pub column: usize,
    pub point: PointerPress,
}

pub enum Flight {
    Idle,
    Sending {
        id: u64,
        clock_start: Option<f64>,
        elapsed: f64,
        /// The request as sent (variables expanded), for the global request history.
        request: Box<Request>,
    },
}

pub enum Outcome {
    Done(Box<Reply>),
    Failed(SendError),
}

/// What the palette is scoped to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteScope {
    All,
    /// Only the workspace's requests, from ⌘P.
    Requests,
}

pub struct Palette {
    pub selected: usize,
    pub scope: PaletteScope,
    /// The rows for the current query and scope, rebuilt on open and on every input change
    /// rather than on every frame and arrow key.
    pub matches: Vec<PaletteEntry>,
}

impl Palette {
    pub fn new(scope: PaletteScope) -> Self {
        Self {
            selected: 0,
            scope,
            matches: Vec::new(),
        }
    }
}

/// What running a palette row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteItem {
    Command(CommandId),
    /// Opens this sidebar row (a request's node id).
    Request(String),
    /// Makes this environment active.
    Environment(String),
}

/// One row of the palette: its group heading, its title and what it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteEntry {
    pub group: String,
    pub title: String,
    pub item: PaletteItem,
}

pub struct ResponseFind {
    pub open: bool,
    /// Which body this search reads: chosen by what has focus when ⌘F opens.
    pub source: FindSource,
    pub query: TextEdit,
    pub hits: Arc<Vec<(usize, Range<usize>)>>,
    /// The request body hits as absolute ranges, for highlighting and selecting in the editor.
    pub request_hits: Arc<Vec<Range<usize>>>,
    pub selected: usize,
    pub results_query: Option<String>,
    pub generation: u64,
    /// The query waiting out the debounce, and when it is due.
    pub pending: Option<PendingFind>,
    /// The element that had focus when find opened, so closing it can hand focus back.
    pub return_to: Option<String>,
}

/// The body a find searches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FindSource {
    #[default]
    Response,
    Request,
}

impl FindSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Response => "response",
            Self::Request => "request body",
        }
    }
}

pub struct PendingFind {
    pub query: String,
    pub source: FindSource,
    /// When to run it; `None` once sent, while its results are on the way.
    pub due: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastTone {
    Info,
    Success,
    Warning,
    Danger,
}

pub struct ToastAction {
    pub label: String,
    pub action: Action,
}

/// A short-lived notice with a tone and an optional action, like "Deleted 'X' · Undo".
pub struct Toast {
    pub text: String,
    pub tone: ToastTone,
    pub action: Option<ToastAction>,
    /// Clock seconds when it goes; `None` while the countdown is paused or not yet armed.
    pub due: Option<f64>,
    /// Seconds left when the pointer froze the countdown; `None` when not paused.
    pub remaining: Option<f64>,
    /// The pointer is over the toast, so the countdown must not run.
    pub hovered: bool,
}

impl Toast {
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: ToastTone::Info,
            action: None,
            due: None,
            remaining: None,
            hovered: false,
        }
    }

    pub fn success(text: impl Into<String>) -> Self {
        Self {
            tone: ToastTone::Success,
            ..Self::info(text)
        }
    }

    pub fn warning(text: impl Into<String>) -> Self {
        Self {
            tone: ToastTone::Warning,
            ..Self::info(text)
        }
    }

    pub fn danger(text: impl Into<String>) -> Self {
        Self {
            tone: ToastTone::Danger,
            ..Self::info(text)
        }
    }

    pub fn with_action(mut self, label: impl Into<String>, action: Action) -> Self {
        self.action = Some(ToastAction {
            label: label.into(),
            action,
        });
        self
    }
}

impl From<&str> for Toast {
    fn from(text: &str) -> Self {
        Self::info(text)
    }
}

impl From<String> for Toast {
    fn from(text: String) -> Self {
        Self::info(text)
    }
}

impl std::ops::Deref for Toast {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

impl Default for ResponseFind {
    fn default() -> Self {
        Self {
            open: false,
            source: FindSource::Response,
            query: TextEdit::new(""),
            hits: Arc::new(Vec::new()),
            request_hits: Arc::new(Vec::new()),
            selected: 0,
            results_query: None,
            generation: 0,
            pending: None,
            return_to: None,
        }
    }
}

impl ResponseFind {
    /// Gives the query a fresh edit history (Rune treats a field it has never focused as newly
    /// requested, so it wins over the field that had focus), selects it all and focuses it.
    pub fn refocus(&mut self) {
        let text = self.query.text.clone();
        let mut query = TextEdit::new(&text);
        query.set_selection(0, text.len());
        query.focused = true;
        self.query = query;
    }

    /// Drops the hits and any queued query; an in-flight search's result is then stale.
    pub fn invalidate_hits(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.hits = Arc::new(Vec::new());
        self.request_hits = Arc::new(Vec::new());
        self.results_query = None;
        self.selected = 0;
        self.pending = None;
    }
}

pub struct State {
    pub theme: Theme,
    pub kit: Kit,
    pub method: Method,
    pub url: TextEdit,
    pub flight: Flight,
    pub next_request_id: u64,
    pub outcome: Option<Outcome>,
    /// The last finished reply, kept on screen (dimmed) while a re-send is in flight and
    /// collapsible under an error.
    pub previous: Option<Reply>,
    /// Whether the previous reply's disclosure under an error is expanded.
    pub previous_open: bool,
    pub find: ResponseFind,
    pub tab: Tab,
    pub request_tab: RequestTab,
    pub draft: Draft,
    pub method_menu: bool,
    pub method_menu_active: usize,
    /// The highlighted row of whichever popup list is open (body mode, content type, header
    /// content type, AI model, response history).
    pub popup_active: usize,
    /// UI scale, `1.0` at the default size.
    pub zoom: f32,
    pub wrap: bool,
    /// `None` has no cap; `Some` is the upper bound the user dragged to. The pane hugs its
    /// content below either.
    pub request_editor_height: Option<f32>,
    pub body_mode_menu: bool,
    pub content_type_menu: bool,
    pub content_type_header_menu: Option<usize>,
    pub palette: Option<Palette>,
    /// The last commands run, newest first, for the palette's Recent group.
    pub recent: Vec<CommandId>,
    /// Lives outside `palette` so the input's edit accessor never has to unwrap.
    pub palette_query: TextEdit,
    pub cheat_sheet: bool,
    /// The cheat sheet's search text.
    pub cheat_query: TextEdit,
    pub notice: Option<Toast>,
    pub runner: Option<Runner>,
    pub cancel: Option<Cancel>,
    /// `None` keeps tests and scenes away from the real disk.
    pub paths: Option<Paths>,
    pub prefs: Preferences,
    pub sidebar: Sidebar,
    pub open: Option<OpenRequest>,
    /// The open-request load the active session is waiting for; results with an older value
    /// belong to a request that is no longer open here and are dropped.
    pub open_generation: u64,
    pub next_open_generation: u64,
    pub autosave: Option<PendingSave>,
    /// Bumped by every action but the per-frame tick and by every text edit, so per-frame work
    /// can skip what has not changed. A theme change is an action too, which is why caches of
    /// themed output may key on it.
    pub revision: u64,
    /// The revision the autosave check last looked at: equal means nothing changed since.
    pub autosave_checked: Option<u64>,
    /// The request body's highlight spans, kept between frames.
    pub body_spans: std::cell::RefCell<crate::request_editor::BodySpans>,
    pub history: History,
    pub history_menu: bool,
    pub request_history: crate::request_history::RequestHistory,
    pub request_history_open: bool,
    /// Search text and selected row (a real index into the history) of the history modal.
    pub request_history_query: TextEdit,
    pub request_history_selected: Option<usize>,
    /// The history file is read on first use, never at startup.
    pub request_history_loaded: bool,
    pub trash_open: bool,
    pub trash_entries: Vec<crate::trash::TrashEntry>,
    /// The "Empty trash?" confirmation is up.
    pub empty_trash_confirm: bool,
    pub environment_editor: bool,
    /// The environment dropdown under the tab row.
    pub environment_menu: bool,
    /// The environment being renamed inline in the dialog's list, and its edit buffer.
    pub environment_rename: Option<String>,
    pub environment_rename_edit: TextEdit,
    pub environments: EnvironmentSet,
    pub environment_path: Option<std::path::PathBuf>,
    pub environment_name: TextEdit,
    pub environment_rows: Vec<VariableEdit>,
    /// Selection and column widths of the dialog's variable table.
    pub environment_table: rune_kit::TableState,
    pub preferences: bool,
    pub kept_edit: TextEdit,
    pub max_edit: TextEdit,
    pub timeout_edit: TextEdit,
    /// Unix seconds; injectable so relative timestamps are stable in tests and scenes.
    pub clock: fn() -> u64,
    pub ai: crate::ai::AiState,
    /// Themes in the picker; read from disk the first time Preferences opens.
    pub themes: Vec<crate::theme_config::ThemeEntry>,
    pub themes_loaded: bool,
    /// Every open request tab; the active one's session is the fields above.
    pub tabs: Vec<OpenTab>,
    pub active_tab: usize,
    /// Tabs closed recently, newest last, so ⌘⇧T can bring them back.
    pub closed_tabs: Vec<OpenTab>,
    /// Closed blocks of the response body currently shown.
    pub folds: crate::fold::FoldState,
    /// The pointer is over the inline timing bar, so its breakdown is open.
    pub timing_hover: bool,
    /// The timing bar was pressed, so its breakdown stays open without the pointer.
    pub timing_open: bool,
    /// Which pane the user last worked in; ⌘F follows it when no text field holds focus.
    pub body_focus: FindSource,
    /// The pointer is over the "Truncated" badge, so its explanation is open.
    pub truncated_hover: bool,
    /// The "Truncated" badge was pressed, so its explanation stays open without the pointer.
    pub truncated_open: bool,
    /// Selection, sort and keyboard cursor of the response Headers table.
    pub response_headers_table: rune_kit::TableState,
    /// The same for the response Cookies table.
    pub response_cookies_table: rune_kit::TableState,
    /// The row context menu of either response table, when open.
    pub response_table_menu: Option<ResponseTableMenu>,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Default for State {
    fn default() -> Self {
        Self::with_theme(Theme::dark())
    }
}

impl State {
    /// Every field's initial value for `theme`. Kept separate from `Default` so a caller that
    /// already loaded a theme builds its kit once instead of building the default one and
    /// dropping it.
    fn with_theme(theme: Theme) -> Self {
        Self {
            kit: theme.to_kit(),
            theme,
            method: Method::Get,
            url: TextEdit::new(""),
            flight: Flight::Idle,
            next_request_id: 0,
            outcome: None,
            previous: None,
            previous_open: false,
            find: ResponseFind::default(),
            tab: Tab::Body,
            request_tab: RequestTab::Headers,
            draft: Draft::default(),
            method_menu: false,
            method_menu_active: 0,
            popup_active: 0,
            zoom: crate::zoom::DEFAULT,
            wrap: true,
            request_editor_height: None,
            body_mode_menu: false,
            content_type_menu: false,
            content_type_header_menu: None,
            palette: None,
            recent: Vec::new(),
            palette_query: TextEdit::new(""),
            cheat_sheet: false,
            cheat_query: TextEdit::new(""),
            notice: None,
            runner: None,
            cancel: None,
            paths: None,
            prefs: Preferences::default(),
            sidebar: Sidebar::new(prefs::DEFAULT_SIDEBAR_WIDTH),
            open: None,
            open_generation: 0,
            next_open_generation: 1,
            autosave: None,
            revision: 0,
            autosave_checked: None,
            body_spans: std::cell::RefCell::default(),
            history: History::default(),
            history_menu: false,
            truncated_hover: false,
            truncated_open: false,
            request_history: crate::request_history::RequestHistory::default(),
            request_history_open: false,
            request_history_query: TextEdit::new(""),
            request_history_selected: None,
            request_history_loaded: false,
            trash_open: false,
            trash_entries: Vec::new(),
            empty_trash_confirm: false,
            environment_editor: false,
            environment_menu: false,
            environment_rename: None,
            environment_rename_edit: TextEdit::new(""),
            environments: EnvironmentSet::default(),
            environment_path: None,
            environment_name: TextEdit::new(""),
            environment_rows: Vec::new(),
            environment_table: rune_kit::TableState::new(),
            preferences: false,
            kept_edit: TextEdit::new(""),
            max_edit: TextEdit::new(""),
            timeout_edit: TextEdit::new(""),
            clock: unix_now,
            ai: crate::ai::AiState::default(),
            themes: Vec::new(),
            themes_loaded: false,
            tabs: vec![OpenTab::default()],
            active_tab: 0,
            closed_tabs: Vec::new(),
            folds: crate::fold::FoldState::default(),
            timing_hover: false,
            timing_open: false,
            body_focus: FindSource::Response,
            response_headers_table: rune_kit::TableState::new().key("headers"),
            response_cookies_table: rune_kit::TableState::new().key("cookies"),
            response_table_menu: None,
        }
    }
}

impl State {
    /// A state wired to a workspace on disk. The tree itself loads after the first frame.
    pub fn with_paths(paths: Paths) -> Self {
        let mut preferences = Preferences::load(&paths.preferences_file());
        // Load only: a theme file is the user's opt-in override, so a file auto-written from
        // old defaults can never freeze the built-in palette. The pre-TOML JSON still counts.
        // The old single theme file becomes an explicit selection in memory so the picker and
        // the startup load agree; nothing is written until the user chooses.
        if preferences.theme.is_none()
            && (paths.theme_file().exists() || paths.legacy_theme_file().exists())
        {
            preferences.theme = Some("theme.toml".to_string());
        }
        let theme = theme_for(&paths, preferences.theme.as_deref());
        let ai_width = preferences.ai_panel_width;
        Self {
            kit: theme.to_kit(),
            theme,
            sidebar: Sidebar::new(preferences.sidebar_width),
            wrap: preferences.wrap_response,
            request_editor_height: preferences.request_editor_height,
            ai: crate::ai::AiState {
                width: ai_width,
                ..crate::ai::AiState::default()
            },
            prefs: preferences,
            paths: Some(paths),
            ..Self::with_theme(theme)
        }
    }

    /// Records that the editor's inputs may have changed, so per-frame work keyed on
    /// [`State::revision`] runs again. Wrapping is fine: a cache only compares equality.
    pub fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

// Built once per user action and consumed immediately, so the size of the reply variant is harmless.
#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
pub enum Action {
    Run(CommandId),
    /// Open find on a source chosen from where focus is right now.
    FindOpen {
        focused: Option<String>,
    },
    FindNext,
    FindPrevious,
    FindClose,
    FindResultsReady {
        source: FindSource,
        query: String,
        generation: u64,
        hits: Vec<(usize, Range<usize>)>,
        /// The exact request text that was searched, so results from before an edit are dropped.
        text: Option<String>,
    },
    Completed {
        id: u64,
        result: Result<Reply, SendError>,
    },
    Tick(f64),
    SelectTab(Tab),
    ToggleFold(usize),
    FoldAll,
    UnfoldAll,
    /// The request body's folded view: show it or go back to editing.
    ToggleBodyFold,
    ToggleRequestFold(usize),
    RequestFoldAll,
    RequestFoldUnfoldAll,
    TogglePreviousResponse,
    SelectRequestTab(RequestTab),
    OpenTabNew,
    OpenTabClose(usize),
    OpenTabSelect(usize),
    ReopenTab,
    SetMethod(Method),
    MethodMenu(bool),
    MethodMenuMove(isize),
    MethodMenuChoose,
    PasteCurl(String),
    PostmanFile(Result<String, String>),
    PostmanExported(Result<String, String>),
    BodySaved(Result<String, String>),
    AddHeader,
    RemoveHeader(usize),
    ToggleHeader(usize),
    AddParam,
    RemoveParam(usize),
    ToggleParam(usize),
    RemovePathParam(usize),
    TogglePathParam(usize),
    SetAuthKind(AuthKind),
    ToggleAuthReveal,
    ToggleApiKeyLocation,
    SetBodyMode(BodyMode),
    SetContentType(String),
    ContentTypeHeaderMenu(Option<usize>),
    SetHeaderContentType {
        index: usize,
        value: String,
    },
    BodyModeMenu(bool),
    ContentTypeMenu(bool),
    ChooseBinaryFile,
    BinaryFile(Option<std::path::PathBuf>),
    RequestEditorHeight(f32),
    RequestEditorHeightReset,
    RequestEditorHeightSettled,
    AddFormField,
    RemoveFormField(usize),
    AddPart,
    RemovePart(usize),
    SetPartFile {
        index: usize,
        file: bool,
    },
    ChoosePartFile(usize),
    PartFile {
        index: usize,
        path: std::path::PathBuf,
    },
    TogglePart(usize),
    FormatBody,
    PaletteMove(isize),
    PaletteReset,
    PaletteRunSelected,
    PaletteRun(CommandId),
    PaletteRunItem(PaletteItem),
    Dismiss,
    /// The window is closing: flush anything still waiting to reach disk.
    Quit,
    LoadWorkspace,
    /// A worker finished opening a request: formatted draft, environments and history.
    RequestLoaded(crate::sidebar::LoadedRequest),
    OpenNode(String),
    ClickNode(String),
    RenameCommit,
    RenameCancel,
    SidebarContextMenu {
        id: String,
        point: PointerPress,
    },
    DuplicateContextRequest,
    RenameContextRequest,
    DeleteContextRequest,
    CopyItem,
    CutItem,
    PasteItem,
    ItemDragStart(String),
    ItemDragTarget {
        id: Option<String>,
        row: Option<usize>,
        side: crate::sidebar::DropSide,
    },
    ItemDragPoint([f32; 2]),
    ItemDragEnd(bool),
    SidebarWidth(f32),
    SidebarWidthSettled,
    SidebarWidthReset,
    SetKept(u32),
    SetMaxResponseMb(u32),
    /// The cap's +/- buttons: moves it and keeps the input in step.
    StepMaxResponse(i32),
    SetTimeout(u64),
    ToggleVerifyTls,
    ToggleFollowRedirects,
    SetEditorFontSize(f32),
    CopyThemePrompt,
    CopyThemePath,
    ReloadTheme,
    ResetTheme,
    HistorySelect(usize),
    HistoryMenu(bool),
    EnvironmentMenu(bool),
    RequestHistoryOpen(bool),
    RequestHistoryReopen(usize),
    RequestHistorySelect(usize),
    RequestHistoryMove(isize),
    RequestHistorySubmit,
    RequestHistoryClear,
    SetRequestHistoryKept(u32),
    TrashOpen(bool),
    TrashRestore(usize),
    TrashEmpty,
    /// Puts trashed entries back where they came from (the undo toast's action).
    UndoDelete(Vec<crate::trash::TrashEntry>),
    /// Puts a deleted environment back, at its old place and active again.
    UndoEnvironmentRemove {
        index: usize,
        environment: crate::environment::Environment,
    },
    /// Restores the request history a Clear wiped.
    UndoRequestHistoryClear(crate::request_history::RequestHistory),
    /// Asks before emptying Trash for good.
    TrashEmptyAsk,
    EnvironmentSelect(String),
    EnvironmentClear,
    EnvironmentMenuToggle,
    EnvironmentAdd,
    EnvironmentRemove,
    EnvironmentRenameStart(String),
    EnvironmentRenameCommit,
    EnvironmentRenameCancel,
    AddEnvironmentVariable,
    RemoveEnvironmentVariable(usize),
    ToggleEnvironmentVariableEnabled(usize),
    ToggleEnvironmentVariableSecret(usize),
    RevealEnvironmentVariable(usize),
    TreeKey(String),
    /// The sidebar filter box changed; re-applies its text to the tree.
    SidebarFilter,
    AiToggle,
    AiSend,
    AiCancel,
    /// Starts a fresh AI conversation: clears the transcript, session and errors.
    AiNewChat,
    /// A starter prompt: fills the composer with it.
    AiFill(String),
    AiWidth(f32),
    AiWidthSettled,
    AiWidthReset,
    AiModelMenu(bool),
    AiModelSelect(Option<String>),
    /// Open or close the raw-JSON disclosure of one tool card.
    AiToolToggle(String),
    SetAiDisabled(bool),
    ThemeSelect(String),
    ThemeDelete(String),
    ThemesLoaded(Vec<crate::theme_config::ThemeEntry>),
    AiEvent {
        generation: u64,
        event: apix_ai::Event,
    },
    AiSessionEnded {
        generation: u64,
    },
    AiFailed(String),
    /// Copy one cell of a response table (the row menu's "Copy value").
    CopyResponseCell {
        kind: ResponseTableKind,
        row: usize,
        column: usize,
    },
    /// Copy a whole response table row, columns joined by tabs.
    CopyResponseRow {
        kind: ResponseTableKind,
        row: usize,
    },
    /// Copy the error card's text (class, hint and technical detail).
    CopyErrorDetails(String),
    /// The pointer entered or left the toast; the countdown pauses while it is over it.
    ToastHover(bool),
    /// A press on the toast's close button: an action toast has no deadline of its own.
    ToastDismiss,
    /// The pointer entered or left the "Truncated" badge.
    TruncatedHover(bool),
    /// A press on the "Truncated" badge: pins its explanation open or closed.
    TruncatedToggle,
    /// A press on the inline timing bar: pins its breakdown open or closed.
    TimingToggle,
}

pub enum Effect {
    Send {
        id: u64,
        request: Request,
        max_body_bytes: u64,
    },
    Cancel,
    Copy(String),
    /// Read the clipboard and paste it as a cURL request.
    PasteCurl,
    SaveBody {
        text: String,
        file_name: String,
    },
    WakeAfter(Duration),
    OpenPostman,
    ExportPostman {
        json: String,
        file_name: String,
    },
    ChooseBinaryFile,
    ChoosePartFile(usize),
    FindResponse {
        query: String,
        generation: u64,
        lines: Arc<Document>,
    },
    /// Search the request body off the UI thread; it is plain text, not a prepared document.
    FindRequest {
        query: String,
        generation: u64,
        text: String,
    },
    ScrollToResponseLine(usize),
    /// Reveal a visible row of the folded request body.
    ScrollToRequestRow(usize),
    /// Reveal a line of the editable request body.
    ScrollToRequestLine(usize),
    AiSend {
        text: String,
    },
    AiCancel,
    /// Scan the themes folder off the UI thread.
    LoadThemes,
    DeleteTheme {
        path: std::path::PathBuf,
    },
    /// Serialize and write a history snapshot off the UI thread.
    SaveHistory {
        path: std::path::PathBuf,
        entries: Vec<crate::history::Entry>,
        ticket: crate::history::SaveTicket,
    },
    /// Read a request's environments and history and format its body off the UI thread.
    LoadRequest(crate::sidebar::OpenLoad),
    /// Read the whole workspace off the UI thread.
    LoadWorkspace {
        generation: u64,
        paths: crate::paths::Paths,
        now: u64,
    },
    /// Apply a smaller retention limit to every stored history off the UI thread.
    TrimHistories {
        root: std::path::PathBuf,
        keep: usize,
    },
}

impl State {
    pub fn is_sending(&self) -> bool {
        matches!(self.flight, Flight::Sending { .. })
    }

    pub fn elapsed(&self) -> Option<f64> {
        match self.flight {
            Flight::Sending { elapsed, .. } => Some(elapsed),
            Flight::Idle => None,
        }
    }

    pub fn reply(&self) -> Option<&Reply> {
        match &self.outcome {
            Some(Outcome::Done(reply)) => Some(reply),
            _ => None,
        }
    }

    /// The reply the response pane is showing: the previous one while a re-send runs, or under
    /// an error when its disclosure is open, otherwise the finished reply.
    pub fn shown_reply(&self) -> Option<&Reply> {
        if self.is_sending() {
            return self.previous.as_ref();
        }
        match &self.outcome {
            Some(Outcome::Done(reply)) => Some(reply),
            Some(Outcome::Failed(_)) if self.previous_open => self.previous.as_ref(),
            _ => None,
        }
    }

    pub fn has_url(&self) -> bool {
        !self.url.text.trim().is_empty()
    }

    pub fn overlay_open(&self) -> bool {
        self.palette.is_some()
            || self.cheat_sheet
            || self.preferences
            || self.history_menu
            || self.request_history_open
            || self.trash_open
            || self.environment_editor
            || self.environment_menu
            || self.method_menu
            || self.body_mode_menu
            || self.content_type_menu
            || self.content_type_header_menu.is_some()
            || self.sidebar.context_point.is_some()
            || self.empty_trash_confirm
    }

    /// Closes every modal overlay, so opening one can never stack on another.
    pub fn close_overlays(&mut self) {
        self.palette = None;
        self.cheat_sheet = false;
        self.cheat_query.focused = false;
        self.preferences = false;
        self.history_menu = false;
        self.request_history_open = false;
        self.trash_open = false;
        self.environment_editor = false;
        self.environment_menu = false;
        self.method_menu = false;
        self.body_mode_menu = false;
        self.content_type_menu = false;
        self.content_type_header_menu = None;
        self.response_table_menu = None;
        self.ai.model_menu = false;
        self.empty_trash_confirm = false;
        sidebar::close_context_menu(self);
    }

    /// Closes the popup lists anchored to controls (body mode, content type, model, history).
    pub fn close_popups(&mut self) {
        self.body_mode_menu = false;
        self.content_type_menu = false;
        self.content_type_header_menu = None;
        self.ai.model_menu = false;
        self.history_menu = false;
    }

    /// Closes only the overlay drawn on top. Layers paint in `views::view`'s order, so this
    /// walks that order backwards: one Escape closes one thing.
    pub fn dismiss_topmost(&mut self) {
        if self.ai.model_menu {
            self.ai.model_menu = false;
        } else if self.content_type_header_menu.is_some() {
            self.content_type_header_menu = None;
        } else if self.content_type_menu {
            self.content_type_menu = false;
        } else if self.body_mode_menu {
            self.body_mode_menu = false;
        } else if self.method_menu {
            self.method_menu = false;
        } else if self.history_menu {
            self.history_menu = false;
        } else if self.response_table_menu.is_some() {
            self.response_table_menu = None;
        } else if self.truncated_open {
            self.truncated_open = false;
        } else if self.timing_open {
            self.timing_open = false;
        } else if self.environment_menu {
            self.environment_menu = false;
        } else if self.sidebar.context_point.is_some() {
            sidebar::close_context_menu(self);
        } else if self.empty_trash_confirm {
            self.empty_trash_confirm = false;
        } else if self.request_history_open {
            self.request_history_open = false;
        } else if self.trash_open {
            self.trash_open = false;
        } else if self.environment_editor {
            self.environment_editor = false;
        } else if self.preferences {
            self.preferences = false;
        } else if self.cheat_sheet {
            self.cheat_sheet = false;
            self.cheat_query.focused = false;
        } else if self.palette.is_some() {
            self.palette = None;
        } else if self.find.open {
            self.find.open = false;
            self.find.query.focused = false;
            self.find.return_to = None;
        } else {
            self.sidebar.drag_source = None;
            self.sidebar.drag_target = None;
        }
    }

    /// Every row the palette shows, in order, grouped by source: Recent, the command
    /// groups, Requests and Environments. Hidden when disabled, so ↑/↓ never lands on a
    /// row that cannot run.
    pub fn palette_matches(&self) -> Vec<PaletteEntry> {
        use commands::CommandGroup;

        let scope = self
            .palette
            .as_ref()
            .map_or(PaletteScope::All, |palette| palette.scope);
        let query = self.palette_query.text.trim().to_lowercase();
        let mut entries: Vec<PaletteEntry> = Vec::new();
        let mut already: Vec<CommandId> = Vec::new();
        if scope == PaletteScope::All {
            if query.is_empty() {
                for id in &self.recent {
                    if !self.command_available(*id) {
                        continue;
                    }
                    entries.push(PaletteEntry {
                        group: "Recent".into(),
                        title: commands::command(*id).title.into(),
                        item: PaletteItem::Command(*id),
                    });
                    already.push(*id);
                }
            }
            // `ranked` is the scorer: it decides both membership (no loose subsequences)
            // and the order inside each group.
            let ordered = commands::ranked(&query);
            for group in CommandGroup::ALL {
                for command in ordered.iter().filter(|command| {
                    command.group == group
                        && !already.contains(&command.id)
                        && self.command_available(command.id)
                }) {
                    entries.push(PaletteEntry {
                        group: group.title().into(),
                        title: command.title.into(),
                        item: PaletteItem::Command(command.id),
                    });
                }
            }
            for environment in self
                .environments
                .environments
                .iter()
                .filter(|env| query.is_empty() || env.name.to_lowercase().contains(&query))
            {
                entries.push(PaletteEntry {
                    group: "Environments".into(),
                    title: environment.name.clone(),
                    item: PaletteItem::Environment(environment.name.clone()),
                });
            }
        }
        for id in self.sidebar.request_ids() {
            let Some(node) = self.sidebar.tree.get(id) else {
                continue;
            };
            if !query.is_empty() && commands::match_score(&query, &node.name).is_none() {
                continue;
            }
            entries.push(PaletteEntry {
                group: "Requests".into(),
                title: node.name.clone(),
                item: PaletteItem::Request(id.clone()),
            });
        }
        entries
    }

    /// Rebuilds the open palette's rows after its query, scope or request list changed.
    pub fn refresh_palette(&mut self) {
        let matches = self.palette_matches();
        if let Some(palette) = self.palette.as_mut() {
            palette.matches = matches;
        }
    }

    /// Whether a command can run now and is not hidden by a disabled feature.
    fn command_available(&self, id: CommandId) -> bool {
        !(self.prefs.ai_disabled && id.is_ai()) && commands::is_enabled(self, id)
    }

    /// The monospace style, scaled by the editor font size preference.
    pub fn mono_font(&self) -> rune::TextStyle {
        let mut font = self.theme.fonts.mono;
        font.size = self.prefs.editor_font_size;
        font
    }

    fn request(&self) -> Request {
        let base = self
            .open
            .as_ref()
            .map(|open| open.saved.clone())
            .unwrap_or_default();
        request_editor::request_with_draft(
            &base,
            &self.draft,
            &self.method,
            &normalize_url(&self.url.text),
        )
    }
}

fn normalize_url(raw: &str) -> String {
    let url = raw.trim();
    if url.contains("://") {
        url.to_string()
    } else {
        format!("https://{url}")
    }
}

fn clamp_request_editor_height(height: f32) -> f32 {
    height.clamp(
        crate::theme::request_editor::MIN_HEIGHT,
        crate::theme::request_editor::MAX_HEIGHT,
    )
}

pub fn cycle_method(current: &Method, step: isize) -> Method {
    let common = &Method::COMMON;
    let count = common.len() as isize;
    let from = common
        .iter()
        .position(|method| method == current)
        .map_or(0, |at| at as isize);
    common[(from + step).rem_euclid(count) as usize].clone()
}

fn paste_curl(s: &mut State, text: &str) -> Vec<Effect> {
    let source_name = if apix_curl::looks_like_httpie(text) {
        "HTTPie"
    } else {
        "curl"
    };
    match apix_curl::parse(text) {
        Ok(parsed) => {
            let mut request = parsed.request;
            if let Some(open) = &s.open {
                request.name = open.saved.name.clone();
            }
            s.method = request.method.clone();
            s.url = TextEdit::new(&request.url);
            s.draft = Draft::from_request(&request);
            if s.method != Method::Get {
                s.request_tab = RequestTab::Body;
                match s.draft.body.mode {
                    BodyMode::Raw => s.draft.body.raw.focused = true,
                    BodyMode::Graphql => s.draft.body.graphql_query.focused = true,
                    _ => {}
                }
            }
            s.outcome = None;
            s.previous = None;
            s.previous_open = false;
            s.notice = Some(
                if parsed.notes.is_empty() {
                    format!("Pasted {source_name} request")
                } else {
                    parsed.notes.join(" · ")
                }
                .into(),
            );
        }
        Err(error) => s.notice = Some(format!("Could not parse {source_name}: {error}").into()),
    }
    Vec::new()
}

/// The selected request, folder or collection as Postman v2.1 JSON; with no selection,
/// the whole workspace.
fn export_selection(
    node: Option<&crate::workspace::Node>,
    paths: &Paths,
) -> Result<(String, String), String> {
    let Some(node) = node else {
        return export_workspace(paths);
    };
    if node.is_request() {
        let request = node
            .request()
            .cloned()
            .ok_or("Could not read the request")?;
        let json = apix_postman::export_requests(&request.name, std::slice::from_ref(&request))
            .map_err(|error| error.to_string())?;
        return Ok((request.name, json));
    }
    let loaded = apix_store::load_collection(&paths.collection_dir(&node.collection))
        .map_err(|error| format!("Could not read {}: {error}", node.collection))?;
    if node.rel.is_empty() {
        let json = apix_postman::export(&loaded.collection).map_err(|error| error.to_string())?;
        return Ok((loaded.collection.name, json));
    }
    let item = find_item(
        &loaded.paths,
        &loaded.collection.items,
        std::path::Path::new(&node.rel),
    )
    .ok_or_else(|| format!("Could not find {} on disk", node.rel))?;
    match item {
        apix_core::Item::Folder { name, items } => {
            let json =
                apix_postman::export_items(name, items).map_err(|error| error.to_string())?;
            Ok((name.clone(), json))
        }
        apix_core::Item::Request(request) => {
            let json = apix_postman::export_requests(&request.name, std::slice::from_ref(request))
                .map_err(|error| error.to_string())?;
            Ok((request.name.clone(), json))
        }
    }
}

fn find_item<'a>(
    nodes: &'a [apix_store::PathNode],
    items: &'a [apix_core::Item],
    rel: &std::path::Path,
) -> Option<&'a apix_core::Item> {
    for (node, item) in nodes.iter().zip(items) {
        if node.rel_path == rel {
            return Some(item);
        }
        if let apix_core::Item::Folder {
            items: children, ..
        } = item
            && let Some(found) = find_item(&node.children, children, rel)
        {
            return Some(found);
        }
    }
    None
}

fn export_workspace(paths: &Paths) -> Result<(String, String), String> {
    const NAME: &str = "apix workspace";
    let mut items = Vec::new();
    let dirs = std::fs::read_dir(paths.workspace())
        .map_err(|error| format!("Could not read the workspace: {error}"))?;
    for dir in dirs.flatten().filter(|dir| dir.path().is_dir()) {
        if let Ok(loaded) = apix_store::load_collection(&dir.path()) {
            items.push(apix_core::Item::Folder {
                name: loaded.collection.name,
                items: loaded.collection.items,
            });
        }
    }
    let json = apix_postman::export_items(NAME, &items).map_err(|error| error.to_string())?;
    Ok((NAME.to_string(), json))
}

fn import_postman(s: &mut State, result: Result<String, String>) -> Vec<Effect> {
    let json = match result {
        Ok(json) => json,
        Err(error) => {
            s.notice = Some(format!("Could not read the collection: {error}").into());
            return Vec::new();
        }
    };
    let imported = match apix_postman::import(&json) {
        Ok(imported) => imported,
        Err(error) => {
            s.notice = Some(format!("Could not import the collection: {error}").into());
            return Vec::new();
        }
    };
    let Some(paths) = s.paths.clone() else {
        s.notice = Some("There is no workspace to import into".into());
        return Vec::new();
    };
    let name = imported.collection.name.clone();
    let warnings = imported.warnings.len();
    match apix_store::save_collection(&paths.collection_dir(&name), &imported.collection) {
        Ok(()) => {
            let _ = apix_store::append_collection(paths.workspace(), &name);
            sidebar::reload_tree(s, None);
            let note = if warnings == 0 {
                format!("Imported {name}")
            } else {
                format!("Imported {name} · {warnings} warnings")
            };
            s.notice = Some(note.into());
        }
        Err(error) => s.notice = Some(format!("Could not save the import: {error}").into()),
    }
    Vec::new()
}

pub fn apply(s: &mut State, action: Action) -> Vec<Effect> {
    if !matches!(
        action,
        Action::Tick(_)
            | Action::ToastHover(_)
            | Action::TruncatedHover(_)
            | Action::RequestLoaded(_)
    ) {
        s.notice = None;
        s.touch();
    }
    match action {
        Action::Run(id) => run_command(s, id),
        Action::FindOpen { focused } => open_find(s, find_source(s, focused.as_deref())),
        Action::FindNext => step_find(s, false),
        Action::FindPrevious => step_find(s, true),
        Action::FindClose => {
            s.find.open = false;
            s.find.query.focused = false;
            s.find.return_to = None;
            Vec::new()
        }
        Action::FindResultsReady {
            source,
            query,
            generation,
            hits,
            text,
        } => {
            let text_matches = match (&text, source) {
                (Some(searched), FindSource::Request) => *searched == s.draft.body.raw.text,
                (None, FindSource::Response) => true,
                _ => false,
            };
            if s.find.open
                && s.find.generation == generation
                && s.find.query.text == query
                && s.find.source == source
                && text_matches
            {
                s.find.pending = None;
                s.find.results_query = Some(query);
                s.find.hits = Arc::new(hits);
                s.find.request_hits = if source == FindSource::Request {
                    Arc::new(crate::find_text::absolute_ranges(
                        text.as_deref().unwrap_or_default(),
                        &s.find.hits,
                    ))
                } else {
                    Arc::new(Vec::new())
                };
                s.find.selected = 0;
                match source {
                    FindSource::Response => match s.find.hits.first() {
                        Some((line, _)) => vec![Effect::ScrollToResponseLine(*line)],
                        None => Vec::new(),
                    },
                    FindSource::Request => reveal_request_hit(s),
                }
            } else {
                Vec::new()
            }
        }
        Action::Completed { id, result } => complete(s, id, result),
        Action::Tick(now) => tick(s, now),
        Action::SelectTab(tab) => {
            s.tab = tab;
            s.response_table_menu = None;
            s.body_focus = FindSource::Response;
            Vec::new()
        }
        Action::ToggleFold(line) => {
            let lines = s.reply().map(|reply| reply.lines.clone());
            if let Some(lines) = lines {
                s.folds.toggle(&lines, line);
            }
            Vec::new()
        }
        Action::FoldAll => {
            let lines = s.reply().map(|reply| reply.lines.clone());
            if let Some(lines) = lines {
                s.folds.fold_all(&lines);
            }
            Vec::new()
        }
        Action::UnfoldAll => {
            s.folds.unfold_all();
            Vec::new()
        }
        Action::ToggleBodyFold => {
            let body = &mut s.draft.body;
            if body.fold.open {
                body.fold.open = false;
            } else if body.mode == BodyMode::Raw
                && crate::body_fold::is_json(&body.content_type.text)
                && !body.raw.text.trim().is_empty()
                && body.raw.text.len() <= crate::theme::request_editor::MAX_BODY_FORMAT_BYTES
            {
                body.fold.open = true;
                body.raw.focused = false;
                s.body_focus = FindSource::Request;
            } else {
                s.notice = Some(
                    "Folding needs a JSON body under the size cap; the body stays editable".into(),
                );
            }
            Vec::new()
        }
        Action::ToggleRequestFold(line) => {
            if let Some(document) = request_fold_document(s) {
                s.draft.body.fold.toggle(&document, line);
            }
            Vec::new()
        }
        Action::RequestFoldAll => {
            if let Some(document) = request_fold_document(s) {
                s.draft.body.fold.fold_all(&document);
            }
            Vec::new()
        }
        Action::RequestFoldUnfoldAll => {
            s.draft.body.fold.unfold_all();
            Vec::new()
        }
        Action::TogglePreviousResponse => {
            s.previous_open = !s.previous_open;
            Vec::new()
        }
        Action::SelectRequestTab(tab) => {
            if tab == RequestTab::Params {
                let url = normalize_url(&s.url.text);
                request_editor::sync_params_for_url(&mut s.draft, &url);
            }
            s.request_tab = tab;
            Vec::new()
        }
        Action::OpenTabNew => {
            tabs::new_tab(s);
            Vec::new()
        }
        Action::OpenTabClose(index) => {
            if !tabs::close(s, index) {
                s.notice = Some(Toast::warning(
                    "Cancel the running request before closing its tab",
                ));
            }
            Vec::new()
        }
        Action::OpenTabSelect(index) => switch_tab(s, index),
        Action::ReopenTab => {
            tabs::reopen(s);
            Vec::new()
        }
        Action::SetMethod(method) => {
            s.method = method;
            s.method_menu = false;
            Vec::new()
        }
        Action::MethodMenu(open) => {
            s.method_menu = open;
            if open {
                s.method_menu_active = Method::COMMON
                    .iter()
                    .position(|method| method == &s.method)
                    .unwrap_or(0);
            }
            Vec::new()
        }
        Action::MethodMenuMove(delta) => {
            let count = Method::COMMON.len() as isize;
            s.method_menu_active =
                (s.method_menu_active as isize + delta).rem_euclid(count) as usize;
            Vec::new()
        }
        Action::MethodMenuChoose => {
            s.method = Method::COMMON[s.method_menu_active].clone();
            s.method_menu = false;
            Vec::new()
        }
        Action::PasteCurl(text) => paste_curl(s, &text),
        Action::PostmanFile(result) => import_postman(s, result),
        Action::PostmanExported(result) => {
            s.notice = Some(
                match result {
                    Ok(path) => format!("Exported Postman collection to {path}"),
                    Err(error) => format!("Could not export Postman collection: {error}"),
                }
                .into(),
            );
            Vec::new()
        }
        Action::BodySaved(result) => {
            s.notice = Some(
                match result {
                    Ok(path) => format!("Saved response body to {path}"),
                    Err(error) => format!("Could not save response body: {error}"),
                }
                .into(),
            );
            Vec::new()
        }
        Action::AddHeader => {
            s.draft.headers.push(request_editor::Field::new("", ""));
            Vec::new()
        }
        Action::RemoveHeader(at) => {
            if at < s.draft.headers.len() {
                s.draft.headers.remove(at);
            }
            Vec::new()
        }
        Action::ToggleHeader(at) => {
            if let Some(header) = s.draft.headers.get_mut(at) {
                header.enabled = !header.enabled;
            }
            Vec::new()
        }
        Action::AddParam => {
            s.draft.params.push(request_editor::ParamField::new("", ""));
            Vec::new()
        }
        Action::RemoveParam(at) => {
            if at < s.draft.params.len() {
                s.draft.params.remove(at);
            }
            Vec::new()
        }
        Action::ToggleParam(at) => {
            if let Some(param) = s.draft.params.get_mut(at) {
                param.enabled = !param.enabled;
            }
            Vec::new()
        }
        Action::RemovePathParam(at) => {
            if at < s.draft.path_params.len() {
                let updated_url =
                    request_editor::remove_path_parameter(&s.url.text, &s.draft.path_params[at]);
                s.url.text = updated_url.clone();
                s.draft.params_source_url = updated_url;
                s.draft.path_params.remove(at);
            }
            Vec::new()
        }
        Action::TogglePathParam(at) => {
            if let Some(param) = s.draft.path_params.get_mut(at) {
                param.enabled = !param.enabled;
            }
            Vec::new()
        }
        Action::SetAuthKind(kind) => {
            s.draft.auth.kind = kind;
            s.draft.auth.revealed = false;
            Vec::new()
        }
        Action::ToggleAuthReveal => {
            s.draft.auth.revealed = !s.draft.auth.revealed;
            Vec::new()
        }
        Action::ToggleApiKeyLocation => {
            s.draft.auth.in_query = !s.draft.auth.in_query;
            Vec::new()
        }
        Action::SetBodyMode(mode) => {
            s.draft.body.mode = mode;
            if mode == BodyMode::Graphql {
                s.draft.body.content_type = TextEdit::new("application/json");
            }
            s.body_mode_menu = false;
            s.content_type_menu = false;
            s.content_type_header_menu = None;
            Vec::new()
        }
        Action::SetContentType(content_type) => {
            s.draft.body.content_type = TextEdit::new(&content_type);
            s.draft.body.binary_type = TextEdit::new(content_type);
            s.content_type_menu = false;
            Vec::new()
        }
        Action::ContentTypeHeaderMenu(index) => {
            if let Some(at) = index
                && let Some(header) = s.draft.headers.get(at)
            {
                s.popup_active = CONTENT_TYPES
                    .iter()
                    .position(|kind| *kind == header.value.text)
                    .unwrap_or(0);
            }
            s.content_type_header_menu = index;
            Vec::new()
        }
        Action::SetHeaderContentType { index, value } => {
            if let Some(header) = s.draft.headers.get_mut(index) {
                header.value = TextEdit::new(value);
            }
            s.content_type_header_menu = None;
            Vec::new()
        }
        Action::BodyModeMenu(open) => {
            if open {
                s.popup_active = BodyMode::ALL
                    .iter()
                    .position(|mode| *mode == s.draft.body.mode)
                    .unwrap_or(0);
            }
            s.body_mode_menu = open;
            Vec::new()
        }
        Action::ContentTypeMenu(open) => {
            if open {
                s.popup_active = CONTENT_TYPES
                    .iter()
                    .position(|kind| *kind == s.draft.body.content_type.text)
                    .unwrap_or(0);
            }
            s.content_type_menu = open;
            Vec::new()
        }
        Action::ChooseBinaryFile => vec![Effect::ChooseBinaryFile],
        Action::BinaryFile(path) => {
            if let Some(path) = path {
                s.draft.body.binary_path = TextEdit::new(path.to_string_lossy().into_owned());
                s.draft.body.mode = BodyMode::Binary;
            }
            Vec::new()
        }
        Action::RequestEditorHeight(height) => {
            s.request_editor_height = Some(clamp_request_editor_height(height));
            Vec::new()
        }
        Action::RequestEditorHeightReset => {
            s.request_editor_height = None;
            s.prefs.request_editor_height = None;
            save_prefs(s);
            Vec::new()
        }
        Action::RequestEditorHeightSettled => {
            s.prefs.request_editor_height = s.request_editor_height;
            save_prefs(s);
            Vec::new()
        }
        Action::AddFormField => {
            s.draft.body.form.push(request_editor::Field::new("", ""));
            Vec::new()
        }
        Action::RemoveFormField(at) => {
            if at < s.draft.body.form.len() {
                s.draft.body.form.remove(at);
            }
            Vec::new()
        }
        Action::AddPart => {
            s.draft
                .body
                .parts
                .push(request_editor::PartField::new("", "", false));
            Vec::new()
        }
        Action::RemovePart(at) => {
            if at < s.draft.body.parts.len() {
                s.draft.body.parts.remove(at);
            }
            Vec::new()
        }
        Action::SetPartFile { index, file } => {
            if let Some(part) = s.draft.body.parts.get_mut(index) {
                part.file = file;
            }
            Vec::new()
        }
        Action::ChoosePartFile(index) => vec![Effect::ChoosePartFile(index)],
        Action::PartFile { index, path } => {
            if let Some(part) = s.draft.body.parts.get_mut(index) {
                part.file = true;
                part.value = TextEdit::new(path.to_string_lossy().into_owned());
            }
            Vec::new()
        }
        Action::FormatBody => {
            s.draft.format_body();
            Vec::new()
        }
        Action::TogglePart(at) => {
            if let Some(part) = s.draft.body.parts.get_mut(at) {
                part.enabled = !part.enabled;
            }
            Vec::new()
        }
        Action::PaletteMove(delta) => {
            let count = s
                .palette
                .as_ref()
                .map_or(0, |palette| palette.matches.len());
            if let Some(palette) = s.palette.as_mut().filter(|_| count > 0) {
                palette.selected =
                    (palette.selected as isize + delta).rem_euclid(count as isize) as usize;
            }
            Vec::new()
        }
        Action::PaletteReset => {
            if let Some(palette) = s.palette.as_mut() {
                palette.selected = 0;
            }
            s.refresh_palette();
            Vec::new()
        }
        Action::PaletteRunSelected => {
            let selected = s.palette.as_ref().map_or(0, |palette| palette.selected);
            let entry = s
                .palette
                .as_ref()
                .and_then(|palette| palette.matches.get(selected))
                .cloned();
            match entry {
                Some(entry) => match entry.item {
                    PaletteItem::Command(id) => run_from_palette(s, id),
                    item => apply(s, Action::PaletteRunItem(item)),
                },
                None => Vec::new(),
            }
        }
        Action::PaletteRun(id) => run_from_palette(s, id),
        Action::PaletteRunItem(item) => {
            s.palette = None;
            match item {
                PaletteItem::Command(id) => {
                    if commands::is_enabled(s, id) {
                        run_command(s, id)
                    } else {
                        Vec::new()
                    }
                }
                PaletteItem::Request(id) => sidebar::open_node(s, &id),
                PaletteItem::Environment(name) => {
                    s.environment_menu = false;
                    s.environments.active = Some(name);
                    sync_environment_rows(s);
                    persist_environments(s);
                    Vec::new()
                }
            }
        }
        Action::Dismiss => {
            s.dismiss_topmost();
            persist_environments(s);
            Vec::new()
        }
        Action::Quit => {
            sidebar::flush_autosave(s);
            Vec::new()
        }
        Action::LoadWorkspace => sidebar::load_workspace(s),
        Action::RequestLoaded(loaded) => {
            deliver_request_loaded(s, loaded);
            Vec::new()
        }
        Action::OpenNode(id) => sidebar::open_node(s, &id),
        Action::ClickNode(id) => {
            sidebar::cancel_rename(s);
            s.sidebar.keys = true;
            s.sidebar.marked.clear();
            s.sidebar.tree.select(&id);
            sidebar::open_node(s, &id)
        }
        Action::RenameCommit => {
            sidebar::commit_rename(s);
            Vec::new()
        }
        Action::RenameCancel => {
            sidebar::cancel_rename(s);
            Vec::new()
        }
        Action::TrashEmptyAsk => {
            s.empty_trash_confirm = true;
            Vec::new()
        }
        Action::SidebarContextMenu { id, point } => {
            sidebar::open_context_menu(s, &id, point);
            Vec::new()
        }
        Action::DuplicateContextRequest => {
            sidebar::duplicate_context_item(s);
            Vec::new()
        }
        Action::RenameContextRequest => {
            sidebar::rename_context_request(s);
            Vec::new()
        }
        Action::DeleteContextRequest => {
            sidebar::delete_context_request(s);
            Vec::new()
        }
        Action::CopyItem => {
            sidebar::copy_selection(s, false);
            Vec::new()
        }
        Action::CutItem => {
            sidebar::copy_selection(s, true);
            Vec::new()
        }
        Action::PasteItem => {
            sidebar::paste_selection(s);
            Vec::new()
        }
        Action::ItemDragStart(id) => {
            sidebar::item_drag_start(s, &id);
            Vec::new()
        }
        Action::ItemDragTarget { id, row, side } => {
            sidebar::item_drag_target(s, id.as_deref(), row, side);
            Vec::new()
        }
        Action::ItemDragPoint(point) => {
            sidebar::item_drag_point(s, point);
            Vec::new()
        }
        Action::ItemDragEnd(cancelled) => {
            sidebar::item_drag_end(s, cancelled);
            Vec::new()
        }
        Action::SidebarWidth(width) => {
            sidebar::set_width(s, width);
            Vec::new()
        }
        Action::SidebarWidthSettled => {
            save_sidebar_width(s);
            Vec::new()
        }
        Action::SidebarWidthReset => {
            s.sidebar.pane.reset_width();
            save_sidebar_width(s);
            Vec::new()
        }
        Action::SetKept(n) => set_kept(s, n),
        Action::SetMaxResponseMb(mb) => {
            s.prefs.max_response_mb = mb.clamp(prefs::MIN_MAX_RESPONSE_MB, prefs::MAX_RESPONSE_MB);
            save_prefs(s);
            Vec::new()
        }
        Action::StepMaxResponse(delta) => {
            let current = s.prefs.max_response_mb as i32;
            let value = (current + delta).clamp(
                prefs::MIN_MAX_RESPONSE_MB as i32,
                prefs::MAX_RESPONSE_MB as i32,
            ) as u32;
            s.prefs.max_response_mb = value;
            // The stepper is not the text field: rewrite it so the input always shows the
            // value that is actually in effect.
            s.max_edit = TextEdit::new(value.to_string());
            save_prefs(s);
            Vec::new()
        }
        Action::SetTimeout(seconds) => {
            s.prefs.request_timeout_s = seconds.clamp(prefs::MIN_TIMEOUT_S, prefs::MAX_TIMEOUT_S);
            save_prefs(s);
            Vec::new()
        }
        Action::ToggleVerifyTls => {
            s.prefs.verify_tls = !s.prefs.verify_tls;
            save_prefs(s);
            Vec::new()
        }
        Action::ToggleFollowRedirects => {
            s.prefs.follow_redirects = !s.prefs.follow_redirects;
            save_prefs(s);
            Vec::new()
        }
        Action::SetEditorFontSize(size) => {
            s.prefs.editor_font_size =
                size.clamp(prefs::MIN_EDITOR_FONT_SIZE, prefs::MAX_EDITOR_FONT_SIZE);
            save_prefs(s);
            Vec::new()
        }
        Action::CopyThemePrompt => copy_theme_prompt(s),
        Action::CopyThemePath => copy_theme_path(s),
        Action::ReloadTheme => reload_theme(s),
        Action::ResetTheme => reset_theme(s),
        Action::HistorySelect(at) => {
            s.history_menu = false;
            show_history(s, at);
            Vec::new()
        }
        Action::HistoryMenu(open) => {
            if open {
                s.popup_active = s.history.viewing().unwrap_or(0);
            }
            s.history_menu = open && !s.history.is_empty();
            Vec::new()
        }
        Action::RequestHistoryOpen(open) => {
            s.request_history_open = open;
            if open {
                ensure_request_history(s);
                s.request_history_query = TextEdit::new("");
                s.request_history_query.focused = true;
                s.request_history_selected = None;
            }
            Vec::new()
        }
        Action::RequestHistorySelect(at) => {
            s.request_history_selected = Some(at);
            Vec::new()
        }
        Action::RequestHistoryMove(delta) => {
            move_request_history_selection(s, delta);
            Vec::new()
        }
        Action::RequestHistorySubmit => {
            submit_request_history(s);
            Vec::new()
        }
        Action::RequestHistoryReopen(at) => {
            reopen_request_history(s, at);
            Vec::new()
        }
        Action::RequestHistoryClear => {
            ensure_request_history(s);
            let cleared = s.request_history.clone();
            s.request_history.clear();
            s.request_history_selected = None;
            save_request_history(s);
            if !cleared.is_empty() {
                s.notice = Some(
                    Toast::warning("Cleared request history")
                        .with_action("Undo", Action::UndoRequestHistoryClear(cleared)),
                );
            }
            Vec::new()
        }
        Action::SetRequestHistoryKept(n) => {
            set_request_history_kept(s, n);
            Vec::new()
        }
        Action::TrashOpen(open) => {
            s.trash_open = open;
            if open {
                if let Some(paths) = &s.paths {
                    crate::trash::purge(paths, (s.clock)());
                    s.trash_entries = crate::trash::list(paths);
                }
            } else {
                s.trash_entries.clear();
            }
            Vec::new()
        }
        Action::TrashRestore(at) => {
            let Some(entry) = s.trash_entries.get(at).cloned() else {
                return Vec::new();
            };
            let Some(paths) = s.paths.clone() else {
                return Vec::new();
            };
            match crate::trash::restore(&paths, &entry) {
                Ok(rel) => {
                    s.notice = Some(format!("Restored {}", entry.name).into());
                    s.trash_entries = crate::trash::list(&paths);
                    let id = crate::workspace::node_id(&entry.collection, &rel);
                    sidebar::reload_tree(s, Some(&id));
                }
                Err(error) => s.notice = Some(format!("Could not restore: {error}").into()),
            }
            Vec::new()
        }
        Action::TrashEmpty => {
            s.empty_trash_confirm = false;
            if let Some(paths) = &s.paths
                && let Err(error) = crate::trash::empty(paths)
            {
                s.notice = Some(format!("Could not empty Trash: {error}").into());
            }
            s.trash_entries.clear();
            Vec::new()
        }
        Action::UndoDelete(entries) => undo_delete(s, entries),
        Action::UndoEnvironmentRemove { index, environment } => {
            let name = environment.name.clone();
            let at = index.min(s.environments.environments.len());
            s.environments.environments.insert(at, environment);
            s.environments.active = Some(name);
            sync_environment_rows(s);
            persist_environments(s);
            Vec::new()
        }
        Action::UndoRequestHistoryClear(history) => {
            s.request_history = history;
            save_request_history(s);
            Vec::new()
        }
        Action::EnvironmentMenu(open) => {
            s.environment_editor = open;
            s.environment_menu = false;
            if open {
                s.url.focused = false;
                s.environment_name = TextEdit::new("");
                sync_environment_rows(s);
            } else {
                s.environment_rename = None;
                persist_environments(s);
            }
            Vec::new()
        }
        Action::EnvironmentMenuToggle => {
            s.environment_menu = !s.environment_menu;
            Vec::new()
        }
        Action::EnvironmentSelect(name) => {
            s.environment_menu = false;
            s.environments.active = Some(name);
            sync_environment_rows(s);
            persist_environments(s);
            Vec::new()
        }
        Action::EnvironmentClear => {
            s.environment_menu = false;
            s.environments.active = None;
            sync_environment_rows(s);
            persist_environments(s);
            Vec::new()
        }
        Action::EnvironmentAdd => {
            let name = s.environment_name.text.trim().to_string();
            if name.is_empty() {
                s.notice = Some("Give the environment a name first".into());
            } else if s
                .environments
                .environments
                .iter()
                .any(|env| env.name == name)
            {
                s.notice = Some("An environment with that name already exists".into());
            } else {
                s.environments.environments.push(environment::Environment {
                    name: name.clone(),
                    variables: Vec::new(),
                });
                s.environments.active = Some(name);
                s.environment_name = TextEdit::new("");
                sync_environment_rows(s);
                persist_environments(s);
            }
            Vec::new()
        }
        Action::EnvironmentRemove => {
            let Some(active) = s.environments.active.clone() else {
                return Vec::new();
            };
            let Some(index) = s
                .environments
                .environments
                .iter()
                .position(|env| env.name == active)
            else {
                return Vec::new();
            };
            let environment = s.environments.environments.remove(index);
            s.environments.active = None;
            sync_environment_rows(s);
            persist_environments(s);
            s.notice = Some(
                Toast::warning(format!("Deleted environment “{active}”"))
                    .with_action("Undo", Action::UndoEnvironmentRemove { index, environment }),
            );
            Vec::new()
        }
        Action::EnvironmentRenameStart(name) => {
            s.environment_rename = Some(name.clone());
            s.environment_rename_edit = TextEdit::new(&name);
            s.environment_rename_edit.focused = true;
            Vec::new()
        }
        Action::EnvironmentRenameCommit => {
            let Some(from) = s.environment_rename.take() else {
                return Vec::new();
            };
            let new_name = s.environment_rename_edit.text.trim().to_string();
            if new_name.is_empty() || new_name == from {
                return Vec::new();
            }
            if s.environments
                .environments
                .iter()
                .any(|env| env.name == new_name)
            {
                s.notice = Some("An environment with that name already exists".into());
                s.environment_rename = Some(from);
                return Vec::new();
            }
            if let Some(env) = s
                .environments
                .environments
                .iter_mut()
                .find(|env| env.name == from)
            {
                env.name = new_name.clone();
            }
            if s.environments.active.as_deref() == Some(from.as_str()) {
                s.environments.active = Some(new_name);
            }
            persist_environments(s);
            Vec::new()
        }
        Action::EnvironmentRenameCancel => {
            s.environment_rename = None;
            Vec::new()
        }
        Action::AddEnvironmentVariable => {
            let variable = environment::Variable::default();
            if let Some(active) = s.environments.active.clone()
                && let Some(env) = s
                    .environments
                    .environments
                    .iter_mut()
                    .find(|env| env.name == active)
            {
                env.variables.push(variable.clone());
                s.environment_rows
                    .push(VariableEdit::from_variable(&variable));
                persist_environments(s);
            }
            Vec::new()
        }
        Action::ToggleEnvironmentVariableEnabled(at) => {
            if let Some(row) = s.environment_rows.get_mut(at) {
                row.enabled = !row.enabled;
            }
            persist_environments(s);
            Vec::new()
        }
        Action::ToggleEnvironmentVariableSecret(at) => {
            if let Some(row) = s.environment_rows.get_mut(at) {
                row.secret = !row.secret;
                if !row.secret {
                    row.revealed = false;
                }
            }
            persist_environments(s);
            Vec::new()
        }
        Action::RevealEnvironmentVariable(at) => {
            if let Some(row) = s.environment_rows.get_mut(at) {
                row.revealed = !row.revealed;
            }
            Vec::new()
        }
        Action::RemoveEnvironmentVariable(at) => {
            if let Some(active) = s.environments.active.clone()
                && let Some(env) = s
                    .environments
                    .environments
                    .iter_mut()
                    .find(|env| env.name == active)
                && at < env.variables.len()
            {
                env.variables.remove(at);
                s.environment_rows.remove(at);
                persist_environments(s);
            }
            Vec::new()
        }
        Action::TreeKey(id) => sidebar::open_node(s, &id),
        Action::SidebarFilter => {
            sidebar::apply_filter(s);
            Vec::new()
        }
        Action::AiToggle => {
            if s.prefs.ai_disabled {
                return Vec::new();
            }
            s.ai.toggle();
            Vec::new()
        }
        Action::AiSend => {
            let text = s.ai.input.text.trim().to_string();
            if text.is_empty() || s.ai.is_thinking() || s.prefs.ai_disabled {
                return Vec::new();
            }
            s.ai.push_user(&text);
            s.ai.input = TextEdit::new("");
            s.ai.input.focused = true;
            s.ai.status = Some(crate::ai::AiStatus::Thinking);
            s.ai.error = None;
            vec![Effect::AiSend { text }]
        }
        Action::AiNewChat => {
            s.ai.new_chat();
            // End the live CLI session too: its context must not leak into the new chat.
            vec![Effect::AiCancel]
        }
        Action::AiFill(text) => {
            s.ai.input = TextEdit::new(&text);
            s.ai.input.focused = true;
            Vec::new()
        }
        Action::AiWidth(width) => {
            s.ai.width = crate::ai::AiState::requested_width(width);
            Vec::new()
        }
        Action::AiWidthSettled => {
            s.prefs.ai_panel_width = s.ai.width;
            save_prefs(s);
            Vec::new()
        }
        Action::AiWidthReset => {
            s.ai.width = crate::theme::ai::PANEL_WIDTH;
            s.prefs.ai_panel_width = s.ai.width;
            save_prefs(s);
            Vec::new()
        }
        Action::AiModelMenu(open) => {
            if open {
                s.popup_active =
                    s.ai.model_choice
                        .as_deref()
                        .and_then(|choice| AI_MODELS.iter().position(|(_, value)| *value == choice))
                        .unwrap_or(0);
            }
            s.ai.model_menu = open;
            Vec::new()
        }
        Action::AiModelSelect(model) => {
            s.ai.model_choice = model;
            s.ai.model_menu = false;
            Vec::new()
        }
        Action::AiToolToggle(id) => {
            s.ai.tool_open = if s.ai.tool_open.as_deref() == Some(id.as_str()) {
                None
            } else {
                Some(id)
            };
            Vec::new()
        }
        Action::ThemeSelect(id) => select_theme(s, &id),
        Action::ThemeDelete(id) => delete_theme(s, &id),
        Action::ThemesLoaded(themes) => {
            s.themes = themes;
            s.themes_loaded = true;
            Vec::new()
        }
        Action::SetAiDisabled(disabled) => {
            s.prefs.ai_disabled = disabled;
            save_prefs(s);
            if !disabled {
                return Vec::new();
            }
            // Turning it off hides everything and stops a running session.
            s.ai.open = false;
            s.ai.model_menu = false;
            s.ai.status = Some(crate::ai::AiStatus::Idle);
            vec![Effect::AiCancel]
        }
        Action::AiCancel => {
            if !s.ai.is_thinking() {
                return Vec::new();
            }
            s.ai.status = Some(crate::ai::AiStatus::Idle);
            s.ai.notice("Stopped.");
            vec![Effect::AiCancel]
        }
        Action::AiEvent { generation, event } => {
            if generation == s.ai.generation {
                s.ai.apply_event(event);
            }
            Vec::new()
        }
        Action::AiSessionEnded { generation } => {
            if generation == s.ai.generation {
                s.ai.session_ended();
            }
            Vec::new()
        }
        Action::AiFailed(message) => {
            s.ai.status = Some(crate::ai::AiStatus::Idle);
            s.ai.error = Some(message.clone());
            s.ai.notice(message);
            Vec::new()
        }
        Action::CopyResponseCell { kind, row, column } => copy_response_cell(s, kind, row, column),
        Action::CopyResponseRow { kind, row } => copy_response_row(s, kind, row),
        Action::CopyErrorDetails(text) => {
            s.notice = Some("Copied error details".into());
            vec![Effect::Copy(redact::redact(&text).into_owned())]
        }
        Action::ToastHover(hovered) => {
            if let Some(toast) = &mut s.notice {
                toast.hovered = hovered;
            }
            toast_pause(s)
        }
        Action::ToastDismiss => {
            s.notice = None;
            Vec::new()
        }
        Action::TruncatedHover(hovered) => {
            s.truncated_hover = hovered;
            Vec::new()
        }
        Action::TruncatedToggle => {
            s.truncated_open = !s.truncated_open;
            Vec::new()
        }
        Action::TimingToggle => {
            s.timing_open = !s.timing_open;
            Vec::new()
        }
    }
}

/// Applies a finished open to the active session, or to the parked tab that asked for it.
/// The body is only replaced while it still holds what the open put there.
pub(crate) fn deliver_request_loaded(s: &mut State, loaded: LoadedRequest) -> bool {
    if s.open_generation != loaded.generation || s.open.is_none() {
        return crate::tabs::deliver_parked_request_loaded(s, loaded);
    }
    if s.draft.body.same_content(&loaded.baseline_body) {
        s.draft.body = loaded.draft.body;
        // The worker's pretty-printed body replaces the draft: cached highlight spans keyed
        // on the revision must rebuild, or they paint at the old byte offsets.
        s.touch();
    }
    // An environment picked or edited while the file was read is newer than the read.
    if s.environments.active.is_none() && s.environments.environments.is_empty() {
        s.environments = loaded.environments;
        s.environment_path = loaded.environment_path;
        s.environment_rows.clear();
        sync_environment_rows(s);
    }
    // A response that landed while the history was read is newer than everything on disk:
    // keep it on screen and let the next open pick the stored entries up again.
    if s.history.is_empty() {
        s.history = loaded.history;
        if let Some(entry) = s.history.show_newest() {
            s.outcome = Some(Outcome::Done(Box::new(entry.reply())));
        }
    }
    true
}

/// Freezes the toast countdown while the pointer is over it and resumes it with the time
/// that was left. Nothing is scheduled while it is paused, so a hovered toast costs no wakes.
fn toast_pause(s: &mut State) -> Vec<Effect> {
    let now = (s.clock)() as f64;
    let Some(toast) = &mut s.notice else {
        return Vec::new();
    };
    if toast.action.is_some() {
        return Vec::new();
    }
    if toast.hovered {
        if let Some(due) = toast.due.take() {
            toast.remaining = Some((due - now).max(0.0));
        }
        return Vec::new();
    }
    let remaining = toast
        .remaining
        .take()
        .unwrap_or(TOAST_LIFETIME.as_secs_f64());
    toast.due = Some(now + remaining);
    vec![Effect::WakeAfter(Duration::from_secs_f64(remaining))]
}

fn copy_response_cell(
    s: &mut State,
    kind: ResponseTableKind,
    row: usize,
    column: usize,
) -> Vec<Effect> {
    s.response_table_menu = None;
    let Some(reply) = s.shown_reply() else {
        return Vec::new();
    };
    let Some(cells) = kind.row(reply, row) else {
        return Vec::new();
    };
    cells
        .get(column)
        .map(|value| vec![Effect::Copy(value.clone())])
        .unwrap_or_default()
}

fn copy_response_row(s: &mut State, kind: ResponseTableKind, row: usize) -> Vec<Effect> {
    s.response_table_menu = None;
    let Some(reply) = s.shown_reply() else {
        return Vec::new();
    };
    kind.row(reply, row)
        .map(|cells| vec![Effect::Copy(cells.join("\t"))])
        .unwrap_or_default()
}

fn save_sidebar_width(s: &mut State) {
    s.prefs.sidebar_width = s.sidebar.pane.width();
    save_prefs(s);
}

fn save_prefs(s: &State) {
    if let Some(paths) = &s.paths {
        let _ = s.prefs.save(&paths.preferences_file());
    }
}

fn copy_theme_prompt(s: &mut State) -> Vec<Effect> {
    let Some(path) = s.paths.as_ref().map(Paths::theme_file) else {
        return Vec::new();
    };
    let prompt = crate::theme_config::ThemeConfig::load_or_create(&path).prompt(&path);
    s.notice = Some("Copied the theme prompt".into());
    vec![Effect::Copy(prompt)]
}

fn copy_theme_path(s: &mut State) -> Vec<Effect> {
    let Some(path) = s.paths.as_ref().map(Paths::theme_file) else {
        return Vec::new();
    };
    let path = path.display().to_string();
    s.notice = Some("Copied the theme file path".into());
    vec![Effect::Copy(path)]
}

fn reload_theme(s: &mut State) -> Vec<Effect> {
    let Some(paths) = s.paths.clone() else {
        return Vec::new();
    };
    let id = resolved_theme_id(s);
    let theme = theme_for(&paths, id.as_deref());
    s.theme = theme;
    s.kit = theme.to_kit();
    s.notice = Some(Toast::success("Theme reloaded"));
    // The picker's names and swatches may have changed on disk too.
    s.themes_loaded = false;
    vec![Effect::LoadThemes]
}

/// Restores the built-in palette. Custom theme files are renamed to backups, never deleted.
fn reset_theme(s: &mut State) -> Vec<Effect> {
    let mut backups = Vec::new();
    if let Some(paths) = s.paths.as_ref() {
        for file in [paths.theme_file(), paths.legacy_theme_file()] {
            if !file.exists() {
                continue;
            }
            let backup = free_backup_path(&file);
            if let Err(error) = std::fs::rename(&file, &backup) {
                s.notice = Some(format!("Could not back up the theme file: {error}").into());
                return Vec::new();
            }
            backups.push(backup.file_name().map_or_else(
                || backup.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            ));
        }
    }
    s.notice = Some(
        if backups.is_empty() {
            "Theme reset to default".to_string()
        } else {
            format!(
                "Theme reset to default. Your file is saved as {}",
                backups.join(", ")
            )
        }
        .into(),
    );
    s.theme = crate::theme::Theme::dark();
    s.kit = s.theme.to_kit();
    s.prefs.theme = None;
    save_prefs(s);
    Vec::new()
}

/// The theme named by a preference id: the two built-ins, or a file in the themes folder.
fn theme_for(paths: &Paths, id: Option<&str>) -> crate::theme::Theme {
    match id {
        Some("light") => crate::theme::Theme::light(),
        Some("dark") | None => crate::theme::Theme::dark(),
        Some(file) => crate::theme_config::ThemeConfig::load_with_legacy(
            &paths.themes_dir().join(file),
            &paths.legacy_theme_file(),
        )
        .to_theme(),
    }
}

/// What the picker should show as selected, including the pre-picker theme file.
fn resolved_theme_id(s: &State) -> Option<String> {
    if s.prefs.theme.is_none()
        && let Some(paths) = &s.paths
        && (paths.theme_file().exists() || paths.legacy_theme_file().exists())
    {
        return Some("theme.toml".to_string());
    }
    s.prefs.theme.clone()
}

fn select_theme(s: &mut State, id: &str) -> Vec<Effect> {
    let theme = s
        .themes
        .iter()
        .find(|entry| entry.id == id)
        .map(crate::theme_config::ThemeEntry::theme)
        .unwrap_or_else(|| match s.paths.as_ref() {
            Some(paths) => theme_for(paths, Some(id)),
            None if id == "light" => crate::theme::Theme::light(),
            None => crate::theme::Theme::dark(),
        });
    s.theme = theme;
    s.kit = theme.to_kit();
    s.prefs.theme = (id != "dark").then(|| id.to_string());
    save_prefs(s);
    Vec::new()
}

/// Removes a custom theme file. The built-ins have no file, so they can never be deleted.
fn delete_theme(s: &mut State, id: &str) -> Vec<Effect> {
    let Some(path) = s
        .themes
        .iter()
        .find(|entry| entry.id == id)
        .and_then(|entry| entry.path.clone())
    else {
        return Vec::new();
    };
    let mut effects = Vec::new();
    if s.prefs.theme.as_deref() == Some(id) {
        effects.extend(select_theme(s, "dark"));
    }
    effects.push(Effect::DeleteTheme { path });
    effects
}

/// `theme.backup.toml`, then `theme.backup-2.toml`, ...: an existing backup is never overwritten.
fn free_backup_path(file: &std::path::Path) -> std::path::PathBuf {
    let extension = file
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("toml");
    let mut n = 1;
    loop {
        let name = if n == 1 {
            format!("theme.backup.{extension}")
        } else {
            format!("theme.backup-{n}.{extension}")
        };
        let candidate = file.with_file_name(name);
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

fn sync_environment_rows(s: &mut State) {
    let active = s.environments.active.clone();
    let rows = active
        .as_deref()
        .and_then(|name| {
            s.environments
                .environments
                .iter()
                .find(|env| env.name == name)
        })
        .map(|env| {
            env.variables
                .iter()
                .map(VariableEdit::from_variable)
                .collect()
        })
        .unwrap_or_default();
    s.environment_rows = rows;
}

fn sync_environment_variables(s: &mut State) {
    let Some(active) = s.environments.active.clone() else {
        return;
    };
    if let Some(env) = s
        .environments
        .environments
        .iter_mut()
        .find(|env| env.name == active)
    {
        env.variables = s
            .environment_rows
            .iter()
            .map(VariableEdit::to_variable)
            .collect();
    }
}

fn ensure_request_history(s: &mut State) {
    if s.request_history_loaded {
        return;
    }
    s.request_history_loaded = true;
    if let Some(paths) = &s.paths {
        s.request_history = crate::request_history::load(&paths.request_history_file());
    }
}

fn save_request_history(s: &mut State) {
    let Some(paths) = &s.paths else { return };
    if let Err(error) =
        crate::request_history::save(&paths.request_history_file(), &s.request_history)
    {
        s.notice = Some(format!("Could not save request history: {error}").into());
    }
}

fn record_request_history(s: &mut State, request: Option<Request>, reply: &Reply) {
    let Some(request) = request else { return };
    ensure_request_history(s);
    let entry = crate::request_history::Entry::new(
        (s.clock)(),
        request,
        reply.response.status,
        reply.response.headers.clone(),
        reply.lines.text().to_string(),
        reply.response.timing.total.as_millis() as u64,
    );
    s.request_history
        .push(entry, s.prefs.request_history_kept as usize);
    save_request_history(s);
}

fn set_request_history_kept(s: &mut State, n: u32) {
    let n = n.min(prefs::MAX_REQUEST_HISTORY_KEPT);
    s.prefs.request_history_kept = n;
    save_prefs(s);
    ensure_request_history(s);
    s.request_history.trim(n as usize);
    save_request_history(s);
}

/// The history entries the modal's search leaves visible, as real indices.
fn request_history_visible(s: &State) -> Vec<usize> {
    crate::request_history::matches(&s.request_history, &s.request_history_query.text)
        .into_iter()
        .map(|(at, _)| at)
        .collect()
}

/// The highlighted row: the selected one when the search still shows it, else the first.
fn request_history_cursor(s: &State, visible: &[usize]) -> Option<usize> {
    crate::request_history::cursor(visible, s.request_history_selected)
}

fn move_request_history_selection(s: &mut State, delta: isize) {
    let visible = request_history_visible(s);
    let Some(current) = request_history_cursor(s, &visible) else {
        s.request_history_selected = None;
        return;
    };
    let position = visible.iter().position(|at| *at == current).unwrap_or(0);
    let next = (position as isize + delta).clamp(0, visible.len() as isize - 1) as usize;
    s.request_history_selected = Some(visible[next]);
}

fn submit_request_history(s: &mut State) {
    let visible = request_history_visible(s);
    if let Some(at) = request_history_cursor(s, &visible) {
        reopen_request_history(s, at);
    }
}

/// Opens a saved exchange as a draft: the request is editable and its response is shown.
fn reopen_request_history(s: &mut State, at: usize) {
    ensure_request_history(s);
    let Some(entry) = s.request_history.entries().get(at).cloned() else {
        return;
    };
    s.request_history_open = false;
    s.open = None;
    s.autosave = None;
    s.history = History::default();
    s.method = entry.request.method.clone();
    s.url = TextEdit::new(&entry.request.url);
    s.draft = Draft::from_request(&entry.request);
    s.previous = None;
    s.previous_open = false;
    reset_inline_disclosures(s);
    s.outcome = Some(Outcome::Done(Box::new(reply_from_history(&entry))));
}

fn reply_from_history(entry: &crate::request_history::Entry) -> Reply {
    let content_type = entry
        .response_headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.clone());
    let body = entry.response_body.as_bytes().to_vec();
    let lines = Document::prepare(content_type.as_deref(), &body);
    let secure = entry
        .request
        .url
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("https:");
    Reply {
        response: apix_core::Response {
            status: entry.status,
            reason: String::new(),
            headers: entry.response_headers.clone(),
            body,
            body_truncated: entry.body_truncated,
            timing: apix_core::Timing {
                total: Duration::from_millis(entry.timing_ms),
                ..Default::default()
            },
            ..Default::default()
        },
        secure,
        lines: Arc::new(lines),
    }
}

fn persist_environments(s: &mut State) {
    sync_environment_variables(s);
    if let Some(path) = &s.environment_path {
        let _ = s.environments.save(path);
    }
}

/// Applies a new limit, trimming what is kept in memory and on disk.
fn set_kept(s: &mut State, n: u32) -> Vec<Effect> {
    let n = n.min(prefs::MAX_KEPT);
    s.prefs.responses_kept = n;
    s.history.trim(n as usize);
    let mut effects: Vec<Effect> = persist_history(s).into_iter().collect();
    if let Some(paths) = s.paths.clone() {
        let root = paths.history_root();
        if s.runner.is_some() {
            effects.push(Effect::TrimHistories {
                root,
                keep: n as usize,
            });
        } else {
            history::trim_all(&root, n as usize);
        }
    }
    save_prefs(s);
    effects
}

fn persist_history(s: &State) -> Option<Effect> {
    let (Some(paths), Some(open)) = (&s.paths, &s.open) else {
        return None;
    };
    let path = paths.history_file(&open.collection, &open.rel);
    if s.runner.is_none() {
        // No worker (plain unit tests): write it here, exactly as before.
        let _ = history::save(&path, &s.history);
        return None;
    }
    let (entries, ticket) = history::stage(&path, &s.history);
    Some(Effect::SaveHistory {
        path,
        entries,
        ticket,
    })
}

pub fn show_history(s: &mut State, at: usize) {
    if let Some(entry) = s.history.select(at) {
        let reply = entry.reply();
        invalidate_response_find(s);
        reset_inline_disclosures(s);
        s.previous = None;
        s.previous_open = false;
        s.outcome = Some(Outcome::Done(Box::new(reply)));
    }
}

fn step_history(s: &mut State, older: bool) {
    if let Some(entry) = s.history.step(older) {
        let reply = entry.reply();
        invalidate_response_find(s);
        reset_inline_disclosures(s);
        s.previous = None;
        s.previous_open = false;
        s.outcome = Some(Outcome::Done(Box::new(reply)));
    }
}

/// Closes the pinned timing and truncation disclosures: they describe one reply, so a newly
/// shown reply starts with both closed.
fn reset_inline_disclosures(s: &mut State) {
    s.timing_hover = false;
    s.timing_open = false;
    s.truncated_hover = false;
    s.truncated_open = false;
}

fn invalidate_response_find(s: &mut State) {
    if s.find.source == FindSource::Response {
        s.find.invalidate_hits();
    }
}

fn run_from_palette(s: &mut State, id: CommandId) -> Vec<Effect> {
    s.palette = None;
    if commands::is_enabled(s, id) {
        run_command(s, id)
    } else {
        Vec::new()
    }
}

/// Which body ⌘F searches: the request while its editor (or folded view) has focus, else the
/// response; with no response yet, a request body is the only thing there is to search.
pub fn find_source(s: &State, focused: Option<&str>) -> FindSource {
    if focused.is_some_and(focus_is_in_request_editor) {
        return FindSource::Request;
    }
    if s.reply().is_some() {
        return FindSource::Response;
    }
    let has_request_body = !s.draft.body.raw.text.trim().is_empty()
        || !s.draft.body.graphql_query.text.trim().is_empty();
    if has_request_body {
        FindSource::Request
    } else {
        s.body_focus
    }
}

/// Whether `key` names a control of the request editor's body surfaces (editable or folded).
fn focus_is_in_request_editor(key: &str) -> bool {
    key.starts_with("body-")
        || key.starts_with("graphql-")
        || key.starts_with("request-body")
        || key.starts_with("request-fold")
        || key == "req-tab-body"
}

/// Opens find on `source`, or refocuses its query when it is already open.
fn open_find(s: &mut State, source: FindSource) -> Vec<Effect> {
    s.find.open = true;
    s.find.source = source;
    s.url.focused = false;
    s.find.refocus();
    s.find.invalidate_hits();
    step_find(s, false)
}

/// Searches or steps the body find. The source was chosen when ⌘F opened; a query with no
/// results yet is sent to the worker (the response) or scanned off the UI thread (the request).
fn step_find(s: &mut State, previous: bool) -> Vec<Effect> {
    let query = s.find.query.text.clone();
    if query.is_empty() || !s.find.open {
        return Vec::new();
    }
    if s.find.results_query.as_deref() != Some(query.as_str()) {
        s.find.generation = s.find.generation.wrapping_add(1);
        s.find.results_query = None;
        s.find.hits = Arc::new(Vec::new());
        s.find.request_hits = Arc::new(Vec::new());
        s.find.selected = 0;
        // Marks the query as sent so the debounce waits for its results instead of re-sending.
        s.find.pending = Some(PendingFind {
            query: query.clone(),
            source: s.find.source,
            due: None,
        });
        let generation = s.find.generation;
        return match s.find.source {
            FindSource::Response => s
                .reply()
                .map(|reply| Effect::FindResponse {
                    query,
                    generation,
                    lines: reply.lines.clone(),
                })
                .into_iter()
                .collect(),
            FindSource::Request => vec![Effect::FindRequest {
                query,
                generation,
                text: s.draft.body.raw.text.clone(),
            }],
        };
    }
    if s.find.hits.is_empty() {
        return Vec::new();
    }
    let count = s.find.hits.len();
    s.find.selected = if previous {
        (s.find.selected + count - 1) % count
    } else {
        (s.find.selected + 1) % count
    };
    match s.find.source {
        FindSource::Response => vec![Effect::ScrollToResponseLine(s.find.hits[s.find.selected].0)],
        FindSource::Request => reveal_request_hit(s),
    }
}

/// Selects the current request-body hit and brings it on screen: in the folded view the block
/// hiding it reopens and its row scrolls into view; the editable field scrolls to its line.
fn reveal_request_hit(s: &mut State) -> Vec<Effect> {
    let Some((line, _)) = s.find.hits.get(s.find.selected) else {
        return Vec::new();
    };
    let line = *line;
    select_request_hit(s);
    if !s.draft.body.fold.open {
        return vec![Effect::ScrollToRequestLine(line)];
    }
    let Some(document) = request_fold_document(s) else {
        return Vec::new();
    };
    s.draft.body.fold.reveal(&document, line);
    let row = s.draft.body.fold.snapshot(&document).row_of(line);
    vec![Effect::ScrollToRequestRow(row)]
}

/// Selects the current request-body hit in the editable body, so Enter lands on a match.
fn select_request_hit(s: &mut State) {
    if let Some(range) = s.find.request_hits.get(s.find.selected).cloned() {
        s.draft.body.raw.set_selection(range.start, range.end);
    }
}

/// The folded document of the current body, if it can be folded right now.
fn request_fold_document(s: &State) -> Option<Arc<Document>> {
    s.draft
        .body
        .fold
        .document(&s.draft.body.content_type.text, &s.draft.body.raw.text)
}

/// Switches tabs, saying why when a send holds the current one.
fn switch_tab(s: &mut State, index: usize) -> Vec<Effect> {
    if !tabs::select(s, index) && s.is_sending() && index != s.active_tab && index < s.tabs.len() {
        s.notice = Some(Toast::warning(
            "Cancel the running request before switching tabs",
        ));
    }
    Vec::new()
}

fn cycle_tabs(s: &mut State, forward: bool) -> Vec<Effect> {
    if !tabs::cycle(s, forward) && s.is_sending() && s.tabs.len() > 1 {
        s.notice = Some(Toast::warning(
            "Cancel the running request before switching tabs",
        ));
    }
    Vec::new()
}

fn run_command(s: &mut State, id: CommandId) -> Vec<Effect> {
    s.recent.retain(|recent| *recent != id);
    s.recent.insert(0, id);
    s.recent.truncate(RECENT_COMMANDS);
    match id {
        CommandId::Send => send(s),
        CommandId::Retry => send(s),
        CommandId::PasteCurl => vec![Effect::PasteCurl],
        CommandId::Cancel => cancel(s),
        CommandId::FocusUrl => {
            // The popup trigger keeps Rune's focus until the popup closes, so Enter would
            // choose a menu row instead of reaching the URL field.
            s.close_popups();
            s.sidebar.keys = false;
            let end = s.url.text.len();
            s.url.set_selection(0, end);
            s.url.focused = true;
            Vec::new()
        }
        CommandId::NextMethod => step_method(s, 1),
        CommandId::PrevMethod => step_method(s, -1),
        CommandId::CopyBody => match s.reply() {
            Some(reply) => {
                let text = reply.lines.text().to_string();
                s.notice = Some("Copied response body".into());
                vec![Effect::Copy(text)]
            }
            None => Vec::new(),
        },
        CommandId::CopyAsCurl => {
            let secrets = s.environments.secret_values();
            let secret_refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
            let plain = apix_curl::to_curl(&s.request());
            let curl = redact::redact_with(&plain, &secret_refs);
            s.notice = Some("Copied request as cURL (secrets redacted)".into());
            vec![Effect::Copy(curl.into_owned())]
        }
        CommandId::SaveBody => match s.reply() {
            Some(reply) => {
                let text = reply.lines.text().to_string();
                let file_name = response_file_name(s);
                s.notice = Some("Choose where to save the response body".into());
                vec![Effect::SaveBody { text, file_name }]
            }
            None => Vec::new(),
        },
        CommandId::ImportPostman => {
            s.sidebar.pane.set_open(true);
            s.notice = Some("Choose a Postman collection".into());
            vec![Effect::OpenPostman]
        }
        CommandId::ExportPostman => {
            sidebar::flush_autosave(s);
            let Some(paths) = s.paths.clone() else {
                return Vec::new();
            };
            let selected = s.sidebar.cursor().cloned();
            match export_selection(selected.as_ref(), &paths) {
                Ok((name, json)) => {
                    s.notice = Some(format!("Choose where to export {name}").into());
                    vec![Effect::ExportPostman {
                        json,
                        file_name: format!("{name}.postman_collection.json"),
                    }]
                }
                Err(error) => {
                    s.notice = Some(error.into());
                    Vec::new()
                }
            }
        }
        CommandId::ToggleWrap => {
            s.wrap = !s.wrap;
            s.prefs.wrap_response = s.wrap;
            save_prefs(s);
            Vec::new()
        }
        CommandId::Find => {
            if s.find.open {
                s.find.refocus();
                Vec::new()
            } else {
                open_find(s, find_source(s, None))
            }
        }
        CommandId::FindNext => step_find(s, false),
        CommandId::FindPrevious => step_find(s, true),
        CommandId::Palette | CommandId::PaletteRequests => {
            let opening = s.palette.is_none();
            s.close_overlays();
            s.url.focused = false;
            s.palette_query = TextEdit::new("");
            s.palette_query.focused = opening;
            let scope = if id == CommandId::PaletteRequests {
                PaletteScope::Requests
            } else {
                PaletteScope::All
            };
            s.palette = opening.then_some(Palette::new(scope));
            s.refresh_palette();
            Vec::new()
        }
        CommandId::CheatSheet => {
            let opening = !s.cheat_sheet;
            s.close_overlays();
            s.url.focused = false;
            s.cheat_sheet = opening;
            s.cheat_query = TextEdit::new("");
            s.cheat_query.focused = s.cheat_sheet;
            Vec::new()
        }
        CommandId::ToggleSidebar => {
            sidebar::toggle(s);
            Vec::new()
        }
        CommandId::NewTab => {
            tabs::new_tab(s);
            Vec::new()
        }
        CommandId::CloseTab => {
            let index = s.active_tab;
            if !tabs::close(s, index) {
                s.notice = Some(Toast::warning(
                    "Cancel the running request before closing its tab",
                ));
            }
            Vec::new()
        }
        CommandId::DuplicateTab => {
            tabs::duplicate(s);
            Vec::new()
        }
        CommandId::SaveRequest => {
            if s.open.is_some() {
                sidebar::flush_autosave(s);
                s.notice = Some(Toast::success("Saved"));
            } else {
                sidebar::save_as_new(s);
            }
            Vec::new()
        }
        CommandId::NextTab => cycle_tabs(s, true),
        CommandId::PrevTab => cycle_tabs(s, false),
        CommandId::SelectTab(n) => switch_tab(s, n - 1),
        CommandId::ReopenTab => {
            tabs::reopen(s);
            Vec::new()
        }
        CommandId::FocusSidebar => {
            sidebar::focus(s);
            Vec::new()
        }
        CommandId::NewRequest => {
            sidebar::new_request(s);
            Vec::new()
        }
        CommandId::NewFolder => {
            sidebar::new_folder(s);
            Vec::new()
        }
        CommandId::RenameItem => {
            sidebar::begin_rename(s);
            Vec::new()
        }
        CommandId::DeleteItem => {
            sidebar::begin_delete(s);
            Vec::new()
        }
        CommandId::CopyItem => {
            sidebar::copy_selection(s, false);
            Vec::new()
        }
        CommandId::CutItem => {
            sidebar::copy_selection(s, true);
            Vec::new()
        }
        CommandId::PasteItem => {
            sidebar::paste_selection(s);
            Vec::new()
        }
        CommandId::DuplicateItem => {
            sidebar::duplicate_context_item(s);
            Vec::new()
        }
        CommandId::CollapseAll => {
            sidebar::collapse_all(s);
            Vec::new()
        }
        CommandId::CollapseChildren => {
            sidebar::collapse_children(s);
            Vec::new()
        }
        CommandId::HistoryPrev => {
            step_history(s, true);
            Vec::new()
        }
        CommandId::HistoryNext => {
            step_history(s, false);
            Vec::new()
        }
        CommandId::Environments => {
            let opening = !s.environment_editor;
            s.palette = None;
            s.cheat_sheet = false;
            s.preferences = false;
            s.history_menu = false;
            s.url.focused = false;
            apply(s, Action::EnvironmentMenu(opening))
        }
        CommandId::OpenRequestHistory => {
            let opening = !s.request_history_open;
            s.palette = None;
            s.cheat_sheet = false;
            s.preferences = false;
            s.environment_editor = false;
            s.trash_open = false;
            s.url.focused = false;
            apply(s, Action::RequestHistoryOpen(opening));
            Vec::new()
        }
        CommandId::OpenTrash => {
            let opening = !s.trash_open;
            s.palette = None;
            s.cheat_sheet = false;
            s.preferences = false;
            s.environment_editor = false;
            s.url.focused = false;
            apply(s, Action::TrashOpen(opening));
            Vec::new()
        }
        CommandId::Preferences => {
            s.palette = None;
            s.cheat_sheet = false;
            s.url.focused = false;
            s.kept_edit = TextEdit::new(s.prefs.responses_kept.to_string());
            s.max_edit = TextEdit::new(s.prefs.max_response_mb.to_string());
            s.timeout_edit = TextEdit::new(s.prefs.request_timeout_s.to_string());
            s.preferences = !s.preferences;
            if s.preferences && !s.themes_loaded {
                vec![Effect::LoadThemes]
            } else {
                Vec::new()
            }
        }
        CommandId::ZoomIn => {
            s.zoom = crate::zoom::stepped(s.zoom, 1);
            Vec::new()
        }
        CommandId::ZoomOut => {
            s.zoom = crate::zoom::stepped(s.zoom, -1);
            Vec::new()
        }
        CommandId::ZoomReset => {
            s.zoom = crate::zoom::reset();
            Vec::new()
        }
        CommandId::AiToggle => apply(s, Action::AiToggle),
        CommandId::AiCancel => apply(s, Action::AiCancel),
        CommandId::AiNewChat => apply(s, Action::AiNewChat),
        CommandId::ResetRequestEditorHeight => apply(s, Action::RequestEditorHeightReset),
        CommandId::ResetSidebarWidth => apply(s, Action::SidebarWidthReset),
        CommandId::ResetAiPanelWidth => apply(s, Action::AiWidthReset),
        CommandId::FoldAll => apply(s, Action::FoldAll),
        CommandId::UnfoldAll => apply(s, Action::UnfoldAll),
        CommandId::TogglePreviousResponse => apply(s, Action::TogglePreviousResponse),
        CommandId::FormatBody => apply(s, Action::FormatBody),
    }
}

fn response_file_name(s: &State) -> String {
    let content_type = s.reply().and_then(|reply| {
        reply
            .response
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .map(|(_, value)| value.to_ascii_lowercase())
    });
    let extension = match content_type.as_deref() {
        Some(kind) if kind.contains("json") => "json",
        Some(kind) if kind.contains("xml") => "xml",
        Some(kind) if kind.contains("html") => "html",
        _ => "txt",
    };
    format!("response.{extension}")
}

fn step_method(s: &mut State, step: isize) -> Vec<Effect> {
    s.method = cycle_method(&s.method, step);
    Vec::new()
}

fn send(s: &mut State) -> Vec<Effect> {
    if s.is_sending() || !s.has_url() {
        return Vec::new();
    }
    if s.draft.body.mode == BodyMode::Graphql {
        let valid_variables =
            serde_json::from_str::<serde_json::Value>(&s.draft.body.graphql_variables.text)
                .is_ok_and(|value| value.is_object());
        if !valid_variables {
            s.notice = Some("GraphQL variables must be a JSON object".into());
            return Vec::new();
        }
    }
    let expanded = environment::expand_request(&s.request(), &s.environments.active_variables());
    if !expanded.unresolved.is_empty() {
        let names = expanded.unresolved.join(", ");
        s.notice = Some(Toast::warning(format!("Unresolved variables: {names}")));
    }
    s.next_request_id += 1;
    invalidate_response_find(s);
    s.truncated_hover = false;
    s.truncated_open = false;
    s.timing_open = false;
    let id = s.next_request_id;
    s.previous = match s.outcome.take() {
        Some(Outcome::Done(reply)) => Some(*reply),
        _ => None,
    };
    s.previous_open = false;
    s.flight = Flight::Sending {
        id,
        clock_start: None,
        elapsed: 0.0,
        request: Box::new(expanded.request.clone()),
    };
    vec![
        Effect::Send {
            id,
            request: expanded.request,
            max_body_bytes: u64::from(s.prefs.max_response_mb) * 1024 * 1024,
        },
        Effect::WakeAfter(Duration::ZERO),
    ]
}

pub fn cancel(s: &mut State) -> Vec<Effect> {
    if !s.is_sending() {
        return Vec::new();
    }
    s.flight = Flight::Idle;
    s.previous_open = false;
    s.outcome = Some(match s.previous.take() {
        Some(reply) => Outcome::Done(Box::new(reply)),
        None => Outcome::Failed(SendError::Cancelled),
    });
    vec![Effect::Cancel]
}

fn complete(s: &mut State, id: u64, result: Result<Reply, SendError>) -> Vec<Effect> {
    let sent = match &s.flight {
        Flight::Sending {
            id: sending,
            request,
            ..
        } if *sending == id => Some(request.as_ref().clone()),
        _ => None,
    };
    if sent.is_none() {
        return Vec::new();
    }
    s.flight = Flight::Idle;
    s.cancel = None;
    let mut effects = Vec::new();
    match result {
        Ok(reply) => {
            effects = remember(s, &reply);
            record_request_history(s, sent, &reply);
            s.previous = None;
            s.previous_open = false;
            s.outcome = Some(Outcome::Done(Box::new(reply)));
        }
        Err(SendError::Cancelled) => match s.previous.take() {
            Some(reply) => {
                s.previous_open = false;
                s.outcome = Some(Outcome::Done(Box::new(reply)));
            }
            None => {
                s.history.clear_view();
                s.outcome = Some(Outcome::Failed(SendError::Cancelled));
            }
        },
        Err(error) => {
            s.history.clear_view();
            s.outcome = Some(Outcome::Failed(error));
        }
    }
    effects
}

fn remember(s: &mut State, reply: &Reply) -> Vec<Effect> {
    if s.open.is_none() || s.prefs.responses_kept == 0 {
        return Vec::new();
    }
    let entry = Entry::new((s.clock)(), reply.clone(), false);
    s.history.push(entry, s.prefs.responses_kept as usize);
    persist_history(s).into_iter().collect()
}

fn tick(s: &mut State, now: f64) -> Vec<Effect> {
    let mut effects = sidebar::autosave_tick(s, now);
    effects.extend(find_tick(s, now));
    effects.extend(toast_tick(s));
    let Flight::Sending {
        clock_start,
        elapsed,
        ..
    } = &mut s.flight
    else {
        return effects;
    };
    let start = *clock_start.get_or_insert(now);
    *elapsed = (now - start).max(0.0);
    effects.push(Effect::WakeAfter(TICK));
    effects
}

/// Runs the find once typing pauses. Each change restarts the wait, and the wait is one
/// scheduled wake, never a repeating timer.
fn find_tick(s: &mut State, now: f64) -> Vec<Effect> {
    if !s.find.open {
        s.find.pending = None;
        return Vec::new();
    }
    let query = s.find.query.text.clone();
    if query.is_empty() || s.find.results_query.as_deref() == Some(query.as_str()) {
        s.find.pending = None;
        return Vec::new();
    }
    match &s.find.pending {
        Some(pending) if pending.query == query && pending.source == s.find.source => {
            match pending.due {
                Some(due) if now >= due => {
                    s.find.pending = Some(PendingFind {
                        query: query.clone(),
                        source: s.find.source,
                        due: None,
                    });
                    step_find(s, false)
                }
                _ => Vec::new(),
            }
        }
        _ => {
            s.find.pending = Some(PendingFind {
                query,
                source: s.find.source,
                due: Some(now + FIND_DEBOUNCE.as_secs_f64()),
            });
            vec![Effect::WakeAfter(FIND_DEBOUNCE)]
        }
    }
}

/// Puts trashed entries back and reloads the tree to the last restored row.
fn undo_delete(s: &mut State, entries: Vec<crate::trash::TrashEntry>) -> Vec<Effect> {
    let Some(paths) = s.paths.clone() else {
        return Vec::new();
    };
    let mut restored = 0;
    let mut selected = None;
    for entry in &entries {
        // Deleting the last collection makes the workspace seed a fresh empty one on reload;
        // an empty directory must not push the undo onto a "-restored" name.
        if entry.collection.is_empty() {
            let target = paths.workspace().join(&entry.rel);
            let only_meta = std::fs::read_dir(&target)
                .map(|mut dir| {
                    dir.all(|child| {
                        child
                            .map(|child| child.file_name().to_string_lossy() == "_folder.toml")
                            .unwrap_or(false)
                    })
                })
                .unwrap_or(false);
            if only_meta {
                let _ = std::fs::remove_dir_all(&target);
            }
        }
        match crate::trash::restore(&paths, entry) {
            Ok(rel) => {
                restored += 1;
                selected = Some(crate::workspace::node_id(&entry.collection, &rel));
            }
            Err(error) => s.notice = Some(format!("Could not restore: {error}").into()),
        }
    }
    if let Some(id) = selected {
        sidebar::reload_tree(s, Some(&id));
    }
    if restored > 0 {
        s.notice = Some(
            if restored == 1 {
                "Restored the deleted item".to_string()
            } else {
                format!("Restored {restored} items")
            }
            .into(),
        );
    }
    if s.trash_open {
        s.trash_entries = crate::trash::list(&paths);
    }
    Vec::new()
}

/// Arms and expires the toast's deadline. A wake is only scheduled while a toast is up, so
/// once it dismisses nothing runs again: idle CPU stays at zero.
fn toast_tick(s: &mut State) -> Vec<Effect> {
    let now = (s.clock)() as f64;
    let Some(toast) = &mut s.notice else {
        return Vec::new();
    };
    // A toast with an action waits for that action (or the next action, which clears the
    // notice) instead of expiring: Tab can land on its button without a key event the view
    // ever sees, so a deadline could unmount the button while it holds focus.
    if toast.action.is_some() {
        toast.due = None;
        return Vec::new();
    }
    if toast.hovered {
        if let Some(due) = toast.due.take() {
            toast.remaining = Some((due - now).max(0.0));
        }
        return Vec::new();
    }
    match toast.due {
        Some(due) if now >= due => {
            s.notice = None;
            Vec::new()
        }
        Some(due) => vec![Effect::WakeAfter(Duration::from_secs_f64(
            (due - now).max(0.05),
        ))],
        None => {
            let remaining = toast
                .remaining
                .take()
                .unwrap_or(TOAST_LIFETIME.as_secs_f64());
            toast.due = Some(now + remaining);
            vec![Effect::WakeAfter(Duration::from_secs_f64(remaining))]
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use apix_core::Response;
    use apix_format::{Document, Kind};

    use super::*;

    fn reply(body: &str) -> Reply {
        Reply {
            secure: false,
            response: Response {
                status: 200,
                reason: "OK".into(),
                ..Response::default()
            },
            lines: Arc::new(Document::from_text(Kind::Text, body)),
        }
    }

    fn typed(url: &str) -> State {
        State {
            url: TextEdit::new(url),
            ..State::default()
        }
    }

    fn sending(s: &State) -> u64 {
        match s.flight {
            Flight::Sending { id, .. } => id,
            Flight::Idle => panic!("expected a request in flight"),
        }
    }

    #[test]
    fn send_normalizes_the_url_and_emits_one_send_effect() {
        let mut s = typed("  example.com/api ");
        let effects = apply(&mut s, Action::Run(CommandId::Send));
        assert!(s.is_sending());
        let sends: Vec<_> = effects
            .iter()
            .filter_map(|e| match e {
                Effect::Send { request, .. } => Some(request),
                _ => None,
            })
            .collect();
        assert_eq!(sends.len(), 1);
        assert_eq!(sends[0].url, "https://example.com/api");
        assert_eq!(sends[0].method, Method::Get);
    }

    #[test]
    fn response_cookies_preserve_original_header_and_parse_attributes() {
        let headers = vec![
            (
                "Set-Cookie".to_string(),
                "session=abc=123; Path=/; HttpOnly; SameSite=None; Expires=Wed, 21 Oct 2030 07:28:00 GMT".to_string(),
            ),
            ("set-cookie".to_string(), "theme=dark; Secure".to_string()),
            ("x-cookie".to_string(), "ignored=value".to_string()),
        ];
        let cookies = parse_response_cookies(&headers);
        assert_eq!(cookies.len(), 2);
        assert_eq!(cookies[0].name, "session");
        assert_eq!(cookies[0].value, "abc=123");
        assert_eq!(
            cookies[0].attributes,
            vec![
                ("Path".into(), Some("/".into())),
                ("HttpOnly".into(), None),
                ("SameSite".into(), Some("None".into())),
                (
                    "Expires".into(),
                    Some("Wed, 21 Oct 2030 07:28:00 GMT".into())
                ),
            ]
        );
        assert_eq!(cookies[0].raw, headers[0].1);
        assert_eq!(cookies[1].name, "theme");
        assert_eq!(cookies[1].attributes, vec![("Secure".into(), None)]);
    }

    #[test]
    fn response_table_menu_copies_one_cell_and_the_whole_row() {
        let mut s = typed("https://api.test/cookies");
        let mut r = reply("");
        r.response.headers = vec![(
            "Set-Cookie".into(),
            "session=abc; Domain=example.com; Path=/api".into(),
        )];
        s.outcome = Some(Outcome::Done(Box::new(r)));
        let effects = apply(
            &mut s,
            Action::CopyResponseCell {
                kind: ResponseTableKind::Cookies,
                row: 0,
                column: 2,
            },
        );
        assert!(matches!(effects.as_slice(), [Effect::Copy(value)] if value == "example.com"));
        let effects = apply(
            &mut s,
            Action::CopyResponseRow {
                kind: ResponseTableKind::Cookies,
                row: 0,
            },
        );
        assert!(
            matches!(effects.as_slice(), [Effect::Copy(value)] if value == "session\tabc\texample.com\t/api\t")
        );
    }

    #[test]
    fn shown_reply_is_the_previous_one_while_a_resend_runs() {
        let mut s = typed("https://api.test/again");
        s.outcome = Some(Outcome::Done(Box::new(reply("old"))));
        assert_eq!(s.shown_reply().map(|r| r.response.status), Some(200));
        s.previous = s.outcome.take().and_then(|outcome| match outcome {
            Outcome::Done(reply) => Some(*reply),
            _ => None,
        });
        s.flight = Flight::Sending {
            id: 1,
            clock_start: None,
            elapsed: 0.0,
            request: Box::new(Request::default()),
        };
        assert!(s.shown_reply().is_some(), "the previous reply stays shown");
        s.previous = None;
        assert!(s.shown_reply().is_none());
    }

    #[test]
    fn response_tab_counts_only_count_what_is_there() {
        let headers = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Set-Cookie".to_string(), "a=1".to_string()),
            ("set-cookie".to_string(), "b=2".to_string()),
        ];
        assert_eq!(response_header_count(&headers), 3);
        assert_eq!(response_cookie_count(&headers), 2);
        assert_eq!(response_header_count(&[]), 0);
        assert_eq!(response_cookie_count(&[]), 0);
    }

    #[test]
    fn send_is_ignored_without_a_url_or_while_in_flight() {
        let mut s = typed("   ");
        assert!(apply(&mut s, Action::Run(CommandId::Send)).is_empty());
        assert!(!s.is_sending());

        let mut s = typed("http://a.test");
        apply(&mut s, Action::Run(CommandId::Send));
        assert!(apply(&mut s, Action::Run(CommandId::Send)).is_empty());
        assert_eq!(s.next_request_id, 1);
    }

    #[test]
    fn completion_stores_the_reply_and_ends_the_flight() {
        let mut s = typed("http://a.test");
        apply(&mut s, Action::Run(CommandId::Send));
        let id = sending(&s);
        apply(
            &mut s,
            Action::Completed {
                id,
                result: Ok(reply("hi")),
            },
        );
        assert!(!s.is_sending());
        assert!(s.reply().is_some());
    }

    #[test]
    fn a_failed_send_keeps_the_error_for_the_error_panel() {
        let mut s = typed("http://a.test");
        apply(&mut s, Action::Run(CommandId::Send));
        let id = sending(&s);
        apply(
            &mut s,
            Action::Completed {
                id,
                result: Err(SendError::Timeout),
            },
        );
        assert!(matches!(
            s.outcome,
            Some(Outcome::Failed(SendError::Timeout))
        ));
    }

    #[test]
    fn cancel_returns_to_idle_and_a_late_completion_is_ignored() {
        let mut s = typed("http://a.test");
        apply(&mut s, Action::Run(CommandId::Send));
        let id = sending(&s);
        let effects = apply(&mut s, Action::Run(CommandId::Cancel));
        assert!(matches!(effects.as_slice(), [Effect::Cancel]));
        assert!(!s.is_sending());
        assert!(matches!(
            s.outcome,
            Some(Outcome::Failed(SendError::Cancelled))
        ));

        apply(
            &mut s,
            Action::Completed {
                id,
                result: Ok(reply("late")),
            },
        );
        assert!(matches!(
            s.outcome,
            Some(Outcome::Failed(SendError::Cancelled))
        ));
    }

    #[test]
    fn cancel_does_nothing_when_idle() {
        let mut s = State::default();
        assert!(apply(&mut s, Action::Run(CommandId::Cancel)).is_empty());
        assert!(s.outcome.is_none());
    }

    #[test]
    fn a_stale_completion_never_overwrites_a_newer_request() {
        let mut s = typed("http://a.test");
        apply(&mut s, Action::Run(CommandId::Send));
        let first = sending(&s);
        apply(&mut s, Action::Run(CommandId::Cancel));
        apply(&mut s, Action::Run(CommandId::Send));
        apply(
            &mut s,
            Action::Completed {
                id: first,
                result: Ok(reply("old")),
            },
        );
        assert!(s.is_sending());
    }

    #[test]
    fn elapsed_counts_from_the_first_tick_and_only_while_sending() {
        let mut s = typed("http://a.test");
        assert!(
            apply(&mut s, Action::Tick(5.0)).is_empty(),
            "idle ticks schedule nothing"
        );
        assert_eq!(s.elapsed(), None);

        apply(&mut s, Action::Run(CommandId::Send));
        let first = apply(&mut s, Action::Tick(10.0));
        assert!(matches!(first.as_slice(), [Effect::WakeAfter(d)] if *d == TICK));
        apply(&mut s, Action::Tick(10.75));
        assert_eq!(s.elapsed(), Some(0.75));
    }

    #[test]
    fn methods_cycle_forward_and_back_and_wrap() {
        assert_eq!(cycle_method(&Method::Get, 1), Method::Post);
        assert_eq!(cycle_method(&Method::Get, -1), Method::Options);
        assert_eq!(cycle_method(&Method::Options, 1), Method::Get);
        assert_eq!(
            cycle_method(&Method::Other("PURGE".into()), 1),
            Method::Post
        );
    }

    #[test]
    fn focus_url_selects_the_whole_address() {
        let mut s = typed("http://a.test");
        apply(&mut s, Action::Run(CommandId::FocusUrl));
        assert!(s.url.focused);
        assert_eq!(s.url.range(), (0, "http://a.test".len()));
    }

    #[test]
    fn copy_body_emits_the_text_and_confirms() {
        let mut s = typed("http://a.test");
        apply(&mut s, Action::Run(CommandId::Send));
        let id = sending(&s);
        apply(
            &mut s,
            Action::Completed {
                id,
                result: Ok(reply("line1\nline2")),
            },
        );
        let effects = apply(&mut s, Action::Run(CommandId::CopyBody));
        assert!(matches!(effects.as_slice(), [Effect::Copy(text)] if text == "line1\nline2"));
        assert_eq!(s.notice.as_deref(), Some("Copied response body"));
        apply(&mut s, Action::SelectTab(Tab::Headers));
        assert!(s.notice.is_none(), "any later action clears the notice");
    }

    #[test]
    fn toggling_wrap_flips_the_flag() {
        let mut s = State::default();
        assert!(s.wrap, "wrapping is on for a new workspace");
        apply(&mut s, Action::Run(CommandId::ToggleWrap));
        assert!(!s.wrap);
        assert!(!s.prefs.wrap_response);
        apply(&mut s, Action::Run(CommandId::ToggleWrap));
        assert!(s.wrap);
    }

    #[test]
    fn response_find_uses_worker_results_and_wraps_match_navigation() {
        let mut s = typed("https://api.test/find");
        s.outcome = Some(Outcome::Done(Box::new(reply("alpha\nbeta alpha"))));
        s.find.open = true;
        s.find.query = TextEdit::new("alpha");

        let effects = apply(&mut s, Action::FindNext);
        let [
            Effect::FindResponse {
                query,
                generation,
                lines,
            },
        ] = effects.as_slice()
        else {
            panic!("search should be prepared for the worker");
        };
        assert_eq!(query, "alpha");
        assert_eq!(*generation, 1);
        assert_eq!(lines.line_count(), 2);

        let hits = lines.find(query, true);
        let effects = apply(
            &mut s,
            Action::FindResultsReady {
                source: FindSource::Response,
                query: query.clone(),
                generation: *generation,
                hits,
                text: None,
            },
        );
        assert!(matches!(
            effects.as_slice(),
            [Effect::ScrollToResponseLine(0)]
        ));
        assert_eq!(s.find.hits.len(), 2);
        assert_eq!(s.find.selected, 0);

        let effects = apply(&mut s, Action::FindNext);
        assert_eq!(s.find.selected, 1);
        assert!(matches!(
            effects.as_slice(),
            [Effect::ScrollToResponseLine(1)]
        ));
        let effects = apply(&mut s, Action::FindNext);
        assert_eq!(s.find.selected, 0, "next wraps to the first match");
        assert!(matches!(
            effects.as_slice(),
            [Effect::ScrollToResponseLine(0)]
        ));
        apply(&mut s, Action::Dismiss);
        assert!(!s.find.open);
    }

    #[test]
    fn response_find_ignores_stale_worker_results() {
        let mut s = typed("https://api.test/find");
        s.outcome = Some(Outcome::Done(Box::new(reply("first second"))));
        s.find.open = true;
        s.find.query = TextEdit::new("second");
        apply(&mut s, Action::FindNext);
        let effects = apply(
            &mut s,
            Action::FindResultsReady {
                source: FindSource::Response,
                query: "first".into(),
                generation: 0,
                hits: vec![(0, 0..5)],
                text: None,
            },
        );
        assert!(effects.is_empty());
        assert!(s.find.hits.is_empty());
        assert!(s.find.results_query.is_none());
    }

    #[test]
    fn the_request_editor_starts_in_auto_height() {
        assert_eq!(State::default().request_editor_height, None);
    }

    #[test]
    fn request_editor_height_is_clamped_and_saved() {
        let mut s = State::default();
        apply(&mut s, Action::RequestEditorHeight(10_000.0));
        assert_eq!(
            s.request_editor_height,
            Some(crate::theme::request_editor::MAX_HEIGHT)
        );
        apply(&mut s, Action::RequestEditorHeightSettled);
        assert_eq!(s.prefs.request_editor_height, s.request_editor_height);
        apply(&mut s, Action::RequestEditorHeightReset);
        assert_eq!(s.request_editor_height, None);
        assert_eq!(s.prefs.request_editor_height, None);
    }

    #[test]
    fn pressing_the_inline_disclosures_pins_and_unpins_them() {
        let mut s = State::default();
        assert!(!s.timing_open && !s.truncated_open);
        apply(&mut s, Action::TimingToggle);
        apply(&mut s, Action::TruncatedToggle);
        assert!(s.timing_open && s.truncated_open);
        apply(&mut s, Action::TimingToggle);
        apply(&mut s, Action::TruncatedToggle);
        assert!(!s.timing_open && !s.truncated_open);
    }

    #[test]
    fn the_width_reset_commands_restore_the_defaults() {
        let mut s = State::default();
        apply(&mut s, Action::SidebarWidth(320.0));
        apply(&mut s, Action::AiWidth(420.0));
        apply(
            &mut s,
            Action::Run(crate::commands::CommandId::ResetSidebarWidth),
        );
        assert_eq!(s.sidebar.pane.width(), s.sidebar.pane.default_width());
        apply(
            &mut s,
            Action::Run(crate::commands::CommandId::ResetAiPanelWidth),
        );
        assert_eq!(s.ai.width, crate::theme::ai::PANEL_WIDTH);
    }

    #[test]
    fn choosing_a_binary_file_sets_the_binary_body_path() {
        let mut s = State::default();
        apply(
            &mut s,
            Action::BinaryFile(Some(std::path::PathBuf::from("/tmp/payload.bin"))),
        );
        assert_eq!(s.draft.body.mode, BodyMode::Binary);
        assert_eq!(s.draft.body.binary_path.text, "/tmp/payload.bin");
    }

    #[test]
    fn sending_graphql_with_invalid_variables_is_blocked_with_a_notice() {
        let mut s = typed("https://api.test/graphql");
        apply(
            &mut s,
            Action::SetBodyMode(request_editor::BodyMode::Graphql),
        );
        s.draft.body.graphql_variables = TextEdit::new("{ invalid");
        let effects = apply(&mut s, Action::Run(CommandId::Send));
        assert!(effects.is_empty());
        assert_eq!(
            s.notice.as_deref(),
            Some("GraphQL variables must be a JSON object")
        );
        assert!(!s.is_sending());
    }

    #[test]
    fn removing_a_path_parameter_removes_its_url_segment() {
        let mut s = State::default();
        s.url = TextEdit::new("https://api.test/users/:id?active=true");
        s.draft = Draft::from_request(&Request {
            url: s.url.text.clone(),
            ..Request::default()
        });
        apply(&mut s, Action::RemovePathParam(0));
        assert_eq!(s.url.text, "https://api.test/users?active=true");
        assert!(s.draft.path_params.is_empty());
        assert_eq!(s.draft.params_source_url, s.url.text);
    }

    #[test]
    fn palette_and_cheat_sheet_are_exclusive_toggles() {
        let mut s = State::default();
        apply(&mut s, Action::Run(CommandId::Palette));
        assert!(s.palette.is_some());
        apply(&mut s, Action::Run(CommandId::CheatSheet));
        assert!(s.palette.is_none() && s.cheat_sheet);
        apply(&mut s, Action::Run(CommandId::CheatSheet));
        assert!(!s.overlay_open());
        apply(&mut s, Action::Run(CommandId::Palette));
        apply(&mut s, Action::Run(CommandId::Palette));
        assert!(!s.overlay_open());
    }

    #[test]
    fn palette_selection_wraps_and_runs_the_highlighted_command() {
        let mut s = State::default();
        apply(&mut s, Action::Run(CommandId::Palette));
        s.palette_query = TextEdit::new("next");
        apply(&mut s, Action::PaletteReset);
        apply(&mut s, Action::PaletteMove(1));
        apply(&mut s, Action::PaletteMove(-1));
        apply(&mut s, Action::PaletteRunSelected);
        assert!(s.palette.is_none());
        assert_eq!(s.method, Method::Post);
    }

    #[test]
    fn the_palette_lists_recent_first_and_each_group_once() {
        let s = State {
            recent: vec![CommandId::ZoomIn],
            palette: Some(Palette::new(PaletteScope::All)),
            ..State::default()
        };
        let entries = s.palette_matches();
        assert_eq!(entries[0].group, "Recent");
        assert_eq!(entries[0].title, "Zoom in");
        assert_eq!(
            entries
                .iter()
                .filter(|entry| matches!(entry.item, PaletteItem::Command(CommandId::ZoomIn)))
                .count(),
            1,
            "a recent command is not listed again under its own group"
        );
        let mut groups: Vec<&str> = Vec::new();
        for entry in &entries {
            if groups.last() != Some(&entry.group.as_str()) {
                assert!(
                    !groups.contains(&entry.group.as_str()),
                    "{} split",
                    entry.group
                );
                groups.push(&entry.group);
            }
        }
    }

    #[test]
    fn the_requests_scope_hides_commands_and_environments() {
        let s = State {
            palette: Some(Palette::new(PaletteScope::Requests)),
            ..State::default()
        };
        assert!(
            s.palette_matches()
                .iter()
                .all(|entry| matches!(entry.item, PaletteItem::Request(_)))
        );
    }

    #[test]
    fn a_disabled_palette_command_closes_the_palette_without_running() {
        let mut s = State::default();
        apply(&mut s, Action::Run(CommandId::Palette));
        let effects = apply(&mut s, Action::PaletteRun(CommandId::Send));
        assert!(effects.is_empty());
        assert!(s.palette.is_none());
        assert!(!s.is_sending());
    }

    #[test]
    fn dismiss_closes_any_overlay() {
        let mut s = State::default();
        apply(&mut s, Action::Run(CommandId::CheatSheet));
        apply(&mut s, Action::Dismiss);
        assert!(!s.overlay_open());
    }

    #[test]
    fn dismiss_closes_only_the_topmost_overlay() {
        let mut s = State {
            preferences: true,
            palette: Some(Palette::new(PaletteScope::All)),
            ..State::default()
        };
        apply(&mut s, Action::Dismiss);
        assert!(!s.preferences, "the sheet painted on top goes first");
        assert!(s.palette.is_some(), "the palette under it stays");
        apply(&mut s, Action::Dismiss);
        assert!(s.palette.is_none());
    }

    #[test]
    fn opening_the_palette_closes_the_sheet_under_it() {
        let mut s = State::default();
        apply(&mut s, Action::Run(CommandId::Preferences));
        assert!(s.preferences);
        apply(&mut s, Action::Run(CommandId::Palette));
        assert!(s.palette.is_some());
        assert!(!s.preferences, "only one overlay is ever open");
    }

    #[test]
    fn delete_and_rename_wait_for_the_sidebar_to_own_the_keys() {
        let (_dir, mut s) = with_open_request();
        s.sidebar.keys = false;
        assert!(!commands::is_enabled(&s, CommandId::DeleteItem));
        assert!(!commands::is_enabled(&s, CommandId::RenameItem));
        s.sidebar.keys = true;
        assert!(commands::is_enabled(&s, CommandId::DeleteItem));
        assert!(commands::is_enabled(&s, CommandId::RenameItem));
    }

    #[test]
    fn find_needs_a_body_to_search() {
        assert!(!commands::is_enabled(&State::default(), CommandId::Find));
        let mut s = State::default();
        s.draft.body.raw = TextEdit::new("{}");
        assert!(commands::is_enabled(&s, CommandId::Find));
    }

    /// A workspace with Scratch/ping.toml open, ready to send.
    fn with_open_request() -> (tempfile::TempDir, State) {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = Paths::under(dir.path());
        let scratch = paths.collection_dir("Scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        apix_store::create_request(
            &scratch,
            std::path::Path::new(""),
            &apix_core::Request {
                name: "ping".into(),
                url: "http://a.test".into(),
                ..apix_core::Request::default()
            },
        )
        .unwrap();
        let mut s = State::with_paths(paths);
        sidebar::load_workspace(&mut s);
        s.sidebar.tree.set_expanded("Scratch", true);
        sidebar::open_node(&mut s, "Scratch/ping.toml");
        (dir, s)
    }

    fn send_and_complete(s: &mut State, body: &str) {
        apply(s, Action::Run(CommandId::Send));
        let id = sending(s);
        apply(
            s,
            Action::Completed {
                id,
                result: Ok(reply(body)),
            },
        );
    }

    fn history_file(dir: &tempfile::TempDir) -> std::path::PathBuf {
        Paths::under(dir.path()).history_file("Scratch", "ping.toml")
    }

    #[test]
    fn completed_sends_of_an_open_request_enter_history_and_persist() {
        let (dir, mut s) = with_open_request();
        send_and_complete(&mut s, "one");
        send_and_complete(&mut s, "two");
        assert_eq!(s.history.len(), 2);
        assert_eq!(s.history.viewing(), Some(0));
        assert_eq!(history::load(&history_file(&dir)).len(), 2);
    }

    #[test]
    fn a_request_not_from_the_sidebar_leaves_no_history() {
        let mut s = typed("http://a.test");
        send_and_complete(&mut s, "x");
        assert!(s.history.is_empty());
    }

    #[test]
    fn history_keeps_only_the_configured_count() {
        let (_dir, mut s) = with_open_request();
        apply(&mut s, Action::SetKept(2));
        for body in ["a", "b", "c"] {
            send_and_complete(&mut s, body);
        }
        assert_eq!(s.history.len(), 2);
    }

    #[test]
    fn keeping_zero_responses_records_nothing() {
        let (dir, mut s) = with_open_request();
        apply(&mut s, Action::SetKept(0));
        send_and_complete(&mut s, "a");
        assert!(s.history.is_empty());
        assert!(!history_file(&dir).exists());
    }

    #[test]
    fn stepping_back_and_forward_shows_older_and_newer_responses() {
        let (_dir, mut s) = with_open_request();
        for body in ["one", "two", "three"] {
            send_and_complete(&mut s, body);
        }
        let shown = |s: &State| s.reply().unwrap().lines.text().to_string();
        assert_eq!(shown(&s), "three");
        apply(&mut s, Action::Run(CommandId::HistoryPrev));
        assert_eq!(s.history.viewing(), Some(1));
        assert_eq!(shown(&s), "two");
        apply(&mut s, Action::Run(CommandId::HistoryPrev));
        assert_eq!(s.history.viewing(), Some(2));
        apply(&mut s, Action::Run(CommandId::HistoryPrev));
        assert_eq!(s.history.viewing(), Some(2), "stops at the oldest");
        apply(&mut s, Action::Run(CommandId::HistoryNext));
        apply(&mut s, Action::Run(CommandId::HistoryNext));
        assert_eq!(s.history.viewing(), Some(0));
        assert_eq!(shown(&s), "three");
        apply(&mut s, Action::HistorySelect(2));
        assert_eq!(s.history.viewing(), Some(2));
    }

    #[test]
    fn lowering_the_kept_count_trims_memory_and_every_history_on_disk() {
        let (dir, mut s) = with_open_request();
        for body in ["a", "b", "c", "d"] {
            send_and_complete(&mut s, body);
        }
        let other = Paths::under(dir.path()).history_file("Scratch", "other.toml");
        let mut elsewhere = History::default();
        for at in 1..=4 {
            elsewhere.push(Entry::new(at, reply("x"), false), 5);
        }
        history::save(&other, &elsewhere).unwrap();

        apply(&mut s, Action::SetKept(2));
        assert_eq!(s.history.len(), 2);
        assert_eq!(history::load(&history_file(&dir)).len(), 2);
        assert_eq!(history::load(&other).len(), 2);
    }

    #[test]
    fn the_kept_count_clamps_and_survives_a_restart() {
        let (dir, mut s) = with_open_request();
        apply(&mut s, Action::SetKept(500));
        assert_eq!(s.prefs.responses_kept, prefs::MAX_KEPT);
        apply(&mut s, Action::SetKept(7));
        let again = State::with_paths(Paths::under(dir.path()));
        assert_eq!(again.prefs.responses_kept, 7);
    }

    #[test]
    fn typing_in_find_waits_for_a_pause_before_searching() {
        let mut s = typed("https://api.test/find");
        s.outcome = Some(Outcome::Done(Box::new(reply("alpha beta"))));
        s.find.open = true;
        s.find.query = TextEdit::new("alpha");

        let effects = apply(&mut s, Action::Tick(1.0));
        assert!(matches!(effects.as_slice(), [Effect::WakeAfter(d)] if *d == FIND_DEBOUNCE));
        assert!(
            apply(&mut s, Action::Tick(1.05)).is_empty(),
            "still waiting"
        );

        s.find.query = TextEdit::new("alphab");
        let effects = apply(&mut s, Action::Tick(1.1));
        assert!(
            matches!(effects.as_slice(), [Effect::WakeAfter(d)] if *d == FIND_DEBOUNCE),
            "each change restarts the wait"
        );
        assert!(apply(&mut s, Action::Tick(1.2)).is_empty());
        let effects = apply(&mut s, Action::Tick(1.3));
        assert!(matches!(
            effects.as_slice(),
            [Effect::FindResponse { query, .. }] if query == "alphab"
        ));

        let generation = s.find.generation;
        apply(
            &mut s,
            Action::FindResultsReady {
                source: FindSource::Response,
                query: "alphab".into(),
                generation,
                hits: Vec::new(),
                text: None,
            },
        );
        assert!(
            apply(&mut s, Action::Tick(2.0)).is_empty(),
            "no repeat search"
        );
    }

    #[test]
    fn quitting_flushes_a_pending_autosave_to_disk() {
        let (dir, mut s) = with_open_request();
        s.url = TextEdit::new("http://a.test/flushed");
        let effects = sidebar::autosave_tick(&mut s, 1.0);
        assert!(matches!(effects.as_slice(), [Effect::WakeAfter(_)]));
        let file = dir.path().join("collections/Scratch/ping.toml");
        assert!(!std::fs::read_to_string(&file).unwrap().contains("flushed"));

        apply(&mut s, Action::Quit);
        assert!(s.autosave.is_none());
        assert!(std::fs::read_to_string(&file).unwrap().contains("flushed"));
    }

    #[test]
    fn the_theme_file_is_read_at_startup_and_reloaded_live() {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = Paths::under(dir.path());
        let mut s = State::with_paths(paths.clone());
        assert_eq!(s.theme.bg.hex(), Theme::dark().bg.hex());

        let toml = format!("background_color = \"{}\"", Theme::light().bg.hex());
        std::fs::create_dir_all(paths.theme_file().parent().unwrap()).unwrap();
        std::fs::write(paths.theme_file(), toml).unwrap();
        apply(&mut s, Action::ReloadTheme);
        assert_eq!(s.theme.bg.hex(), Theme::light().bg.hex());
        assert_eq!(
            s.kit.c.layer_01, s.theme.surface,
            "the kit follows the theme"
        );
        assert_eq!(s.notice.as_deref(), Some("Theme reloaded"));

        let again = State::with_paths(paths);
        assert_eq!(again.theme.bg.hex(), Theme::light().bg.hex());
    }

    #[test]
    fn resetting_the_theme_backs_up_the_custom_file_and_restores_the_default() {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = Paths::under(dir.path());
        let mut s = State::with_paths(paths.clone());
        let toml = format!("background_color = \"{}\"", Theme::light().bg.hex());
        std::fs::create_dir_all(paths.theme_file().parent().unwrap()).unwrap();
        std::fs::write(paths.theme_file(), &toml).unwrap();
        apply(&mut s, Action::ReloadTheme);
        assert_eq!(s.theme.bg.hex(), Theme::light().bg.hex());

        apply(&mut s, Action::ResetTheme);
        assert_eq!(s.theme.bg.hex(), Theme::dark().bg.hex());
        assert!(!paths.theme_file().exists());
        let backup = paths.theme_file().with_file_name("theme.backup.toml");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), toml);
        assert!(s.notice.as_deref().unwrap().contains("theme.backup.toml"));

        std::fs::write(&backup, "first").unwrap();
        std::fs::write(paths.theme_file(), "second").unwrap();
        apply(&mut s, Action::ResetTheme);
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "first");
        let second = paths.theme_file().with_file_name("theme.backup-2.toml");
        assert_eq!(std::fs::read_to_string(second).unwrap(), "second");
    }

    #[test]
    fn copying_the_theme_path_copies_the_file_path() {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = Paths::under(dir.path());
        let mut s = State::with_paths(paths.clone());
        let effects = apply(&mut s, Action::CopyThemePath);
        let [Effect::Copy(copied)] = effects.as_slice() else {
            panic!("expected the path to be copied");
        };
        assert_eq!(copied, &paths.theme_file().display().to_string());
        assert!(copied.ends_with("themes/theme.toml"));
    }

    #[test]
    fn copying_the_theme_prompt_names_the_file() {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = Paths::under(dir.path());
        let mut s = State::with_paths(paths.clone());
        let effects = apply(&mut s, Action::CopyThemePrompt);
        let [Effect::Copy(prompt)] = effects.as_slice() else {
            panic!("expected the prompt to be copied");
        };
        assert!(prompt.contains(&paths.theme_file().display().to_string()));
        assert!(prompt.contains("timing_colors"));
        assert!(paths.theme_file().exists());
    }

    #[test]
    fn the_response_cap_clamps_and_survives_a_restart() {
        let (dir, mut s) = with_open_request();
        apply(&mut s, Action::SetMaxResponseMb(900));
        assert_eq!(s.prefs.max_response_mb, prefs::MAX_RESPONSE_MB);
        apply(&mut s, Action::SetMaxResponseMb(64));
        let again = State::with_paths(Paths::under(dir.path()));
        assert_eq!(again.prefs.max_response_mb, 64);
    }

    #[test]
    fn zoom_commands_step_clamp_and_reset() {
        let mut s = State::default();
        apply(&mut s, Action::Run(CommandId::ZoomIn));
        assert!((s.zoom - 1.1).abs() < 1e-5);
        for _ in 0..20 {
            apply(&mut s, Action::Run(CommandId::ZoomIn));
        }
        assert_eq!(s.zoom, crate::zoom::MAX);
        apply(&mut s, Action::Run(CommandId::ZoomOut));
        assert!(s.zoom < crate::zoom::MAX);
        apply(&mut s, Action::Run(CommandId::ZoomReset));
        assert_eq!(s.zoom, crate::zoom::DEFAULT);
    }

    #[test]
    fn the_preferences_command_toggles_the_sheet_and_dismiss_closes_it() {
        let mut s = State::default();
        apply(&mut s, Action::Run(CommandId::Preferences));
        assert!(s.preferences && s.overlay_open());
        apply(&mut s, Action::Run(CommandId::Preferences));
        assert!(!s.preferences);
        apply(&mut s, Action::Run(CommandId::Preferences));
        apply(&mut s, Action::Dismiss);
        assert!(!s.preferences);
    }

    #[test]
    fn pasting_curl_fills_method_url_headers_and_body() {
        let mut s = State::default();
        let curl = "curl -X PUT 'https://api.test/items/1' -H 'X-Trace: abc' -d '{\"a\":1}'";
        apply(&mut s, Action::PasteCurl(curl.into()));
        assert_eq!(s.method, Method::Put);
        assert_eq!(s.url.text, "https://api.test/items/1");
        assert_eq!(s.draft.headers.len(), 1);
        assert_eq!(s.draft.headers[0].name.text, "X-Trace");
        assert_eq!(s.draft.body.mode, request_editor::BodyMode::Raw);
        assert_eq!(s.draft.body.raw.text, "{\n  \"a\": 1\n}");
        assert_eq!(s.request_tab, RequestTab::Body);
        assert!(s.draft.body.raw.focused);
        assert_eq!(s.notice.as_deref(), Some("Pasted curl request"));

        let effects = apply(&mut s, Action::Run(CommandId::Send));
        let sends: Vec<_> = effects
            .iter()
            .filter_map(|e| match e {
                Effect::Send { request, .. } => Some(request),
                _ => None,
            })
            .collect();
        assert_eq!(sends.len(), 1);
        assert_eq!(sends[0].method, Method::Put);
        assert_eq!(sends[0].headers.len(), 1);
        assert!(matches!(sends[0].body, apix_core::Body::Raw { .. }));
    }

    #[test]
    fn pasting_a_get_command_keeps_the_headers_tab() {
        let mut s = State::default();
        apply(
            &mut s,
            Action::PasteCurl("curl 'https://api.test/items'".into()),
        );
        assert_eq!(s.method, Method::Get);
        assert_eq!(s.request_tab, RequestTab::Headers);
    }

    #[test]
    fn pasting_httpie_fills_method_url_headers_and_json_body() {
        let mut s = State::default();
        apply(
            &mut s,
            Action::PasteCurl(
                "http POST https://api.test/items X-Trace:abc name=Ada active:=true".into(),
            ),
        );
        assert_eq!(s.method, Method::Post);
        assert_eq!(s.url.text, "https://api.test/items");
        assert_eq!(s.draft.headers[0].name.text, "X-Trace");
        assert_eq!(s.draft.headers[0].value.text, "abc");
        assert_eq!(s.draft.body.mode, request_editor::BodyMode::Raw);
        assert_eq!(s.draft.body.content_type.text, "application/json");
        assert_eq!(s.notice.as_deref(), Some("Pasted HTTPie request"));
    }

    #[test]
    fn draft_edits_are_sent_and_copy_as_curl_uses_them() {
        let mut s = typed("https://api.test/x");
        apply(&mut s, Action::AddHeader);
        s.draft.headers[0].name = TextEdit::new("X-Key");
        s.draft.headers[0].value = TextEdit::new("secret");
        apply(&mut s, Action::SetBodyMode(request_editor::BodyMode::Raw));
        s.draft.body.raw = TextEdit::new("{\"ok\":true}");

        let effects = apply(&mut s, Action::Run(CommandId::CopyAsCurl));
        let copied: Vec<_> = effects
            .iter()
            .filter_map(|e| match e {
                Effect::Copy(text) => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(copied.len(), 1);
        assert!(copied[0].contains("-H 'X-Key: secret'"));
        assert!(copied[0].contains("--data-raw"));
        assert_eq!(
            s.notice.as_deref(),
            Some("Copied request as cURL (secrets redacted)")
        );
    }

    #[test]
    fn copy_as_curl_redacts_auth_headers_and_environment_secrets() {
        let mut s = typed("https://api.test/x?key=env-secret-456");
        apply(&mut s, Action::AddHeader);
        s.draft.headers[0].name = TextEdit::new("Authorization");
        s.draft.headers[0].value = TextEdit::new("Bearer secret-token-123");
        s.environments = EnvironmentSet {
            active: Some("Local".into()),
            environments: vec![environment::Environment {
                name: "Local".into(),
                variables: vec![environment::Variable {
                    name: "apiKey".into(),
                    value: "env-secret-456".into(),
                    secret: true,
                    enabled: true,
                }],
            }],
        };

        let effects = apply(&mut s, Action::Run(CommandId::CopyAsCurl));
        let [Effect::Copy(copied)] = effects.as_slice() else {
            panic!("expected one copied curl");
        };
        assert!(!copied.contains("secret-token-123"), "{copied}");
        assert!(!copied.contains("env-secret-456"), "{copied}");
        assert!(copied.contains("Authorization: ••••"), "{copied}");
    }

    #[test]
    fn method_menu_selects_from_the_list_and_escape_closes_it() {
        let mut s = State::default();
        apply(&mut s, Action::MethodMenu(true));
        assert!(s.method_menu && s.overlay_open());
        assert_eq!(s.method_menu_active, 0);
        apply(&mut s, Action::MethodMenuMove(2));
        apply(&mut s, Action::MethodMenuChoose);
        assert_eq!(s.method, Method::Put);
        assert!(!s.method_menu);

        apply(&mut s, Action::MethodMenu(true));
        apply(&mut s, Action::Dismiss);
        assert!(!s.method_menu);
    }

    #[test]
    fn importing_a_postman_collection_writes_it_and_reloads_the_tree() {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = Paths::under(dir.path());
        let mut s = State::with_paths(paths);
        apply(&mut s, Action::LoadWorkspace);
        let json = r#"{
            "info": {"name": "Imported", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
            "item": [{"name": "Ping", "request": {"method": "GET", "url": "https://a.test/ping"}}]
        }"#;
        apply(&mut s, Action::PostmanFile(Ok(json.into())));
        assert!(dir.path().join("collections/Imported").exists());
        assert!(dir.path().join("collections/Imported/ping.toml").exists());
        assert!(s.notice.as_deref().is_some_and(|n| n.contains("Imported")));
        assert!(s.sidebar.tree.get("Imported/ping.toml").is_some());
    }

    #[test]
    fn environments_are_created_saved_and_expanded_into_the_sent_request() {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = Paths::under(dir.path());
        let mut s = State::with_paths(paths.clone());
        s.environment_path = Some(paths.environments_file("Scratch"));

        apply(&mut s, Action::EnvironmentAdd);
        assert_eq!(
            s.notice.as_deref(),
            Some("Give the environment a name first")
        );
        s.environment_name = TextEdit::new("Local");
        apply(&mut s, Action::EnvironmentAdd);
        assert_eq!(s.environments.active.as_deref(), Some("Local"));

        apply(&mut s, Action::AddEnvironmentVariable);
        s.environment_rows[0].name = TextEdit::new("host");
        s.environment_rows[0].value = TextEdit::new("api.test");
        apply(&mut s, Action::Dismiss);

        let saved =
            crate::environment::EnvironmentSet::load(&paths.environments_file("Scratch")).unwrap();
        assert_eq!(saved.active.as_deref(), Some("Local"));
        assert_eq!(saved.environments[0].variables[0].name, "host");

        s.url = TextEdit::new("https://{{host}}/users");
        let effects = apply(&mut s, Action::Run(CommandId::Send));
        let sent: Vec<_> = effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Send { request, .. } => Some(request),
                _ => None,
            })
            .collect();
        assert_eq!(sent[0].url, "https://api.test/users");
    }

    #[test]
    fn unresolved_variables_are_reported_but_the_request_still_sends() {
        let mut s = typed("https://{{missing}}/users");
        let effects = apply(&mut s, Action::Run(CommandId::Send));
        assert_eq!(s.notice.as_deref(), Some("Unresolved variables: missing"));
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::Send { .. }))
        );
    }

    #[test]
    fn export_postman_command_exports_the_selected_request_after_flushing_the_editor() {
        let (_dir, mut s) = with_open_request();
        s.url.text = "https://api.test/edited".into();
        let effects = apply(&mut s, Action::Run(CommandId::ExportPostman));
        assert!(matches!(
            effects.as_slice(),
            [Effect::ExportPostman { json, file_name }]
                if file_name == "ping.postman_collection.json"
                    && json.contains("https://api.test/edited")
        ));
        assert_eq!(
            s.open.as_ref().unwrap().saved.url,
            "https://api.test/edited"
        );
    }

    #[test]
    fn export_postman_wraps_a_selected_folder() {
        let (dir, mut s) = with_open_request();
        let paths = Paths::under(dir.path());
        apix_store::create_folder(
            &paths.collection_dir("Scratch"),
            std::path::Path::new(""),
            "group",
        )
        .unwrap();
        apply(&mut s, Action::LoadWorkspace);
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/group");
        let effects = apply(&mut s, Action::Run(CommandId::ExportPostman));
        assert!(matches!(
            effects.as_slice(),
            [Effect::ExportPostman { json, file_name }]
                if file_name == "group.postman_collection.json"
                    && apix_postman::import(json).is_ok()
        ));
    }

    #[test]
    fn save_body_command_names_the_file_after_the_content_type() {
        let mut s = typed("https://api.test/users");
        apply(&mut s, Action::Run(CommandId::Send));
        let id = sending(&s);
        let mut answer = reply("{\"a\":1}");
        answer.response.headers = vec![("content-type".into(), "application/json".into())];
        apply(
            &mut s,
            Action::Completed {
                id,
                result: Ok(answer),
            },
        );
        let effects = apply(&mut s, Action::Run(CommandId::SaveBody));
        assert!(matches!(
            effects.as_slice(),
            [Effect::SaveBody { text, file_name }]
                if text == "{\"a\":1}" && file_name == "response.json"
        ));
        assert_eq!(
            s.notice.as_deref(),
            Some("Choose where to save the response body")
        );
    }

    #[test]
    fn header_row_actions_add_toggle_and_remove_with_bounds_checks() {
        let mut s = State::default();
        apply(&mut s, Action::AddHeader);
        assert_eq!(s.draft.headers.len(), 1);
        assert!(s.draft.headers[0].enabled);
        apply(&mut s, Action::ToggleHeader(0));
        assert!(!s.draft.headers[0].enabled);
        apply(&mut s, Action::ToggleHeader(9));
        assert_eq!(s.draft.headers.len(), 1, "an out-of-range index is ignored");
        apply(&mut s, Action::RemoveHeader(0));
        assert!(s.draft.headers.is_empty());
        apply(&mut s, Action::RemoveHeader(9));
    }

    #[test]
    fn param_row_actions_add_toggle_and_remove() {
        let mut s = State::default();
        apply(&mut s, Action::AddParam);
        assert_eq!(s.draft.params.len(), 1);
        apply(&mut s, Action::ToggleParam(0));
        assert!(!s.draft.params[0].enabled);
        apply(&mut s, Action::ToggleParam(9));
        apply(&mut s, Action::RemoveParam(0));
        assert!(s.draft.params.is_empty());
        apply(&mut s, Action::RemoveParam(9));
    }

    #[test]
    fn path_param_toggle_disables_replacement() {
        let mut s = typed("https://a.test/users/{id}");
        s.draft = request_editor::Draft::from_request(&Request {
            url: s.url.text.clone(),
            ..Request::default()
        });
        s.draft.path_params[0].value = TextEdit::new("42");
        apply(&mut s, Action::TogglePathParam(0));
        assert!(!s.draft.path_params[0].enabled);
        apply(&mut s, Action::TogglePathParam(9));
    }

    #[test]
    fn auth_kind_and_api_key_location_edit_the_draft() {
        let mut s = State::default();
        apply(
            &mut s,
            Action::SetAuthKind(crate::request_editor::AuthKind::ApiKey),
        );
        assert_eq!(s.draft.auth.kind, crate::request_editor::AuthKind::ApiKey);
        assert!(!s.draft.auth.in_query);
        apply(&mut s, Action::ToggleApiKeyLocation);
        assert!(s.draft.auth.in_query);
        apply(&mut s, Action::ToggleApiKeyLocation);
        assert!(!s.draft.auth.in_query);
    }

    #[test]
    fn content_type_actions_set_the_body_type_and_close_their_menus() {
        let mut s = State {
            content_type_menu: true,
            ..State::default()
        };
        apply(&mut s, Action::SetContentType("application/xml".into()));
        assert_eq!(s.draft.body.content_type.text, "application/xml");
        assert_eq!(s.draft.body.binary_type.text, "application/xml");
        assert!(!s.content_type_menu);

        s.body_mode_menu = true;
        apply(
            &mut s,
            Action::SetBodyMode(crate::request_editor::BodyMode::Graphql),
        );
        assert!(!s.body_mode_menu);
        assert_eq!(s.draft.body.content_type.text, "application/json");
    }

    #[test]
    fn body_mode_and_content_type_menus_open_and_close() {
        let mut s = State::default();
        apply(&mut s, Action::BodyModeMenu(true));
        assert!(s.body_mode_menu);
        apply(&mut s, Action::ContentTypeMenu(true));
        assert!(s.content_type_menu);
        apply(&mut s, Action::BodyModeMenu(false));
        apply(&mut s, Action::ContentTypeMenu(false));
        assert!(!s.body_mode_menu && !s.content_type_menu);
    }

    #[test]
    fn header_content_type_menu_targets_its_row() {
        let mut s = State::default();
        apply(&mut s, Action::AddHeader);
        apply(&mut s, Action::ContentTypeHeaderMenu(Some(0)));
        assert_eq!(s.content_type_header_menu, Some(0));
        apply(
            &mut s,
            Action::SetHeaderContentType {
                index: 0,
                value: "text/html".into(),
            },
        );
        assert_eq!(s.draft.headers[0].value.text, "text/html");
        assert_eq!(s.content_type_header_menu, None);
        apply(
            &mut s,
            Action::SetHeaderContentType {
                index: 9,
                value: "ignored".into(),
            },
        );
    }

    #[test]
    fn a_chosen_binary_file_fills_the_path_and_switches_the_mode() {
        let mut s = State::default();
        assert!(matches!(
            apply(&mut s, Action::ChooseBinaryFile).as_slice(),
            [Effect::ChooseBinaryFile]
        ));
        apply(&mut s, Action::BinaryFile(Some("/tmp/a.bin".into())));
        assert_eq!(s.draft.body.binary_path.text, "/tmp/a.bin");
        assert_eq!(s.draft.body.mode, crate::request_editor::BodyMode::Binary);
        let before = s.draft.body.binary_path.text.clone();
        apply(&mut s, Action::BinaryFile(None));
        assert_eq!(s.draft.body.binary_path.text, before, "a cancelled pick");
    }

    #[test]
    fn form_field_and_part_actions_add_remove_and_toggle() {
        let mut s = State::default();
        apply(&mut s, Action::AddFormField);
        assert_eq!(s.draft.body.form.len(), 1);
        apply(&mut s, Action::RemoveFormField(0));
        assert!(s.draft.body.form.is_empty());
        apply(&mut s, Action::RemoveFormField(9));

        apply(&mut s, Action::AddPart);
        assert_eq!(s.draft.body.parts.len(), 1);
        assert!(!s.draft.body.parts[0].file);
        apply(
            &mut s,
            Action::SetPartFile {
                index: 0,
                file: true,
            },
        );
        assert!(s.draft.body.parts[0].file);
        apply(&mut s, Action::TogglePart(0));
        assert!(!s.draft.body.parts[0].enabled);
        apply(
            &mut s,
            Action::SetPartFile {
                index: 9,
                file: true,
            },
        );
        apply(&mut s, Action::TogglePart(9));
        assert!(matches!(
            apply(&mut s, Action::ChoosePartFile(0)).as_slice(),
            [Effect::ChoosePartFile(0)]
        ));
        apply(
            &mut s,
            Action::PartFile {
                index: 0,
                path: "/tmp/a.txt".into(),
            },
        );
        assert!(s.draft.body.parts[0].file);
        assert_eq!(s.draft.body.parts[0].value.text, "/tmp/a.txt");
        apply(&mut s, Action::RemovePart(0));
        assert!(s.draft.body.parts.is_empty());
        apply(&mut s, Action::RemovePart(9));
    }

    #[test]
    fn selecting_a_request_tab_and_method_updates_the_state() {
        let mut s = State::default();
        apply(
            &mut s,
            Action::SelectRequestTab(crate::request_editor::Tab::Headers),
        );
        assert_eq!(s.request_tab, crate::request_editor::Tab::Headers);
        apply(&mut s, Action::SetMethod(Method::Patch));
        assert_eq!(s.method, Method::Patch);
    }

    #[test]
    fn new_tab_parks_the_session_and_switching_restores_it() {
        let mut s = State {
            url: TextEdit::new("https://one.test"),
            method: Method::Post,
            ..State::default()
        };
        apply(&mut s, Action::OpenTabNew);
        assert_eq!(s.tabs.len(), 2);
        assert_eq!(s.active_tab, 1);
        assert!(s.url.text.is_empty());
        s.url = TextEdit::new("https://two.test");
        apply(&mut s, Action::OpenTabSelect(0));
        assert_eq!(s.url.text, "https://one.test");
        assert_eq!(s.method, Method::Post);
        apply(&mut s, Action::OpenTabSelect(1));
        assert_eq!(s.url.text, "https://two.test");
    }

    #[test]
    fn closing_the_active_tab_falls_back_to_its_neighbour() {
        let mut s = State {
            url: TextEdit::new("one"),
            ..State::default()
        };
        apply(&mut s, Action::OpenTabNew);
        s.url = TextEdit::new("two");
        apply(&mut s, Action::OpenTabNew);
        s.url = TextEdit::new("three");
        apply(&mut s, Action::OpenTabClose(2));
        assert_eq!(s.tabs.len(), 2);
        assert_eq!(s.active_tab, 1);
        assert_eq!(s.url.text, "two");
        apply(&mut s, Action::OpenTabClose(0));
        assert_eq!(s.tabs.len(), 1);
        assert_eq!(s.active_tab, 0);
        assert_eq!(s.url.text, "two");
    }

    #[test]
    fn closing_the_last_tab_keeps_an_empty_one() {
        let mut s = State {
            url: TextEdit::new("only"),
            ..State::default()
        };
        apply(&mut s, Action::OpenTabClose(0));
        assert_eq!(s.tabs.len(), 1);
        assert!(s.url.text.is_empty());
    }

    #[test]
    fn ai_send_appends_the_message_and_clears_the_composer() {
        let mut s = State::default();
        s.ai.open = true;
        s.ai.input = TextEdit::new("find users");
        let effects = apply(&mut s, Action::AiSend);
        assert_eq!(s.ai.messages.len(), 1);
        assert_eq!(s.ai.messages[0].text, "find users");
        assert_eq!(s.ai.input.text, "");
        assert!(matches!(
            effects.as_slice(),
            [Effect::AiSend { text }] if text == "find users"
        ));
    }

    #[test]
    fn ai_send_ignores_an_empty_composer_or_a_running_turn() {
        let mut s = State::default();
        assert!(apply(&mut s, Action::AiSend).is_empty());
        s.ai.input = TextEdit::new("hi");
        s.ai.status = Some(crate::ai::AiStatus::Thinking);
        assert!(apply(&mut s, Action::AiSend).is_empty());
        assert!(s.ai.messages.is_empty());
    }

    #[test]
    fn ai_width_and_model_actions_are_clamped_and_recorded() {
        let mut s = State::default();
        apply(&mut s, Action::AiWidth(100.0));
        assert_eq!(s.ai.width, crate::theme::ai::PANEL_MIN_WIDTH);
        apply(&mut s, Action::AiModelMenu(true));
        assert!(s.ai.model_menu);
        apply(&mut s, Action::AiModelSelect(Some("sonnet".into())));
        assert_eq!(s.ai.model_choice.as_deref(), Some("sonnet"));
        assert!(!s.ai.model_menu);
        apply(&mut s, Action::AiWidthSettled);
    }

    #[test]
    fn disabling_ai_closes_the_panel_and_cancels_the_session() {
        let mut s = State {
            ai: crate::ai::AiState {
                open: true,
                model_menu: true,
                status: Some(crate::ai::AiStatus::Thinking),
                ..crate::ai::AiState::default()
            },
            ..State::default()
        };
        let effects = apply(&mut s, Action::SetAiDisabled(true));
        assert!(s.prefs.ai_disabled);
        assert!(!s.ai.open);
        assert!(!s.ai.model_menu);
        assert!(!s.ai.is_thinking());
        assert!(matches!(effects.as_slice(), [Effect::AiCancel]));

        // The shortcut and the send path are off while it is disabled.
        assert!(!commands::is_enabled(&s, CommandId::AiToggle));
        assert!(apply(&mut s, Action::AiToggle).is_empty());
        s.ai.input = TextEdit::new("hi");
        assert!(apply(&mut s, Action::AiSend).is_empty());

        assert!(apply(&mut s, Action::SetAiDisabled(false)).is_empty());
        assert!(!s.prefs.ai_disabled);
        assert!(commands::is_enabled(&s, CommandId::AiToggle));
    }

    #[test]
    fn selecting_a_theme_applies_it_and_remembers_it() {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = Paths::under(dir.path());
        let mut s = State::with_paths(paths);
        assert_eq!(s.theme.bg.hex(), Theme::dark().bg.hex());

        apply(&mut s, Action::ThemeSelect("light".into()));
        assert_eq!(s.theme.bg.hex(), Theme::light().bg.hex());
        assert_eq!(s.kit.c.layer_01, s.theme.surface, "the kit follows");
        assert_eq!(s.prefs.theme.as_deref(), Some("light"));

        apply(&mut s, Action::ThemeSelect("dark".into()));
        assert_eq!(s.prefs.theme, None);
        assert_eq!(s.theme.bg.hex(), Theme::dark().bg.hex());
    }

    #[test]
    fn stale_session_messages_are_ignored() {
        let mut s = State {
            ai: crate::ai::AiState {
                status: Some(crate::ai::AiStatus::Thinking),
                generation: 3,
                ..crate::ai::AiState::default()
            },
            ..State::default()
        };
        apply(&mut s, Action::AiSessionEnded { generation: 2 });
        apply(
            &mut s,
            Action::AiEvent {
                generation: 2,
                event: apix_ai::Event::AssistantText { text: "old".into() },
            },
        );
        assert!(s.ai.is_thinking());
        assert!(s.ai.messages.is_empty());

        apply(
            &mut s,
            Action::AiEvent {
                generation: 3,
                event: apix_ai::Event::AssistantText { text: "new".into() },
            },
        );
        apply(&mut s, Action::AiSessionEnded { generation: 3 });
        assert!(s.ai.messages.iter().any(|m| m.text == "new"));
        assert!(!s.ai.is_thinking());
    }

    #[test]
    fn ai_cancel_stops_a_running_turn_once() {
        let mut s = State {
            ai: crate::ai::AiState {
                status: Some(crate::ai::AiStatus::Thinking),
                ..crate::ai::AiState::default()
            },
            ..State::default()
        };
        let effects = apply(&mut s, Action::AiCancel);
        assert!(!s.ai.is_thinking());
        assert!(matches!(effects.as_slice(), [Effect::AiCancel]));
        assert!(apply(&mut s, Action::AiCancel).is_empty());
    }

    #[test]
    fn find_close_hides_the_bar_and_drops_focus() {
        let mut s = State::default();
        s.find.open = true;
        s.find.query.focused = true;
        apply(&mut s, Action::FindClose);
        assert!(!s.find.open);
        assert!(!s.find.query.focused);
        apply(&mut s, Action::FindPrevious);
        apply(&mut s, Action::FindNext);
    }

    #[test]
    fn delivering_a_pretty_printed_request_body_bumps_the_revision() {
        let mut s = typed("https://api.test/items");
        s.open = Some(OpenRequest {
            collection: "Scratch".into(),
            rel: "items.toml".into(),
            saved: Request::default(),
        });
        s.open_generation = 7;
        s.draft.body.mode = BodyMode::Raw;
        s.draft.body.content_type = TextEdit::new("application/json");
        s.draft.body.raw = TextEdit::new(r#"{"a":1}"#);
        let baseline_body = s.draft.body.clone();
        let before = s.revision;

        let mut draft = Draft::default();
        draft.body.mode = BodyMode::Raw;
        draft.body.content_type = TextEdit::new("application/json");
        draft.body.raw = TextEdit::new("{\n  \"a\": 1\n}");
        let loaded = LoadedRequest {
            generation: 7,
            draft,
            baseline_body,
            environments: EnvironmentSet::default(),
            environment_path: None,
            history: History::default(),
        };

        assert!(deliver_request_loaded(&mut s, loaded));
        assert_eq!(s.draft.body.raw.text, "{\n  \"a\": 1\n}");
        assert_ne!(
            s.revision, before,
            "a replaced body invalidates the span cache keyed on the revision"
        );
    }

    #[test]
    fn find_follows_focus_then_the_surface_with_content() {
        let mut s = typed("https://api.test/x");
        s.draft.body.raw = TextEdit::new("{\"a\":1}");
        assert_eq!(find_source(&s, Some("body-raw-input")), FindSource::Request);

        s.outcome = Some(Outcome::Done(Box::new(reply("{}"))));
        assert_eq!(
            find_source(&s, Some("body")),
            FindSource::Response,
            "a non-body focus follows the response"
        );

        let empty = typed("https://api.test/x");
        assert_eq!(find_source(&empty, Some("url")), FindSource::Response);

        let mut body_only = typed("https://api.test/x");
        body_only.draft.body.raw = TextEdit::new("{\"a\":1}");
        assert_eq!(
            find_source(&body_only, Some("url")),
            FindSource::Request,
            "with no response, the body is the only surface"
        );
    }

    static TOAST_NOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn toast_clock() -> u64 {
        TOAST_NOW.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[test]
    fn a_toast_schedules_one_wake_then_stops_once_it_is_gone() {
        use std::sync::atomic::Ordering;

        TOAST_NOW.store(1000, Ordering::Relaxed);
        let mut s = State {
            clock: toast_clock,
            notice: Some(Toast::info("Deleted “x”")),
            ..State::default()
        };

        let armed = apply(&mut s, Action::Tick(1000.0));
        assert!(matches!(armed.as_slice(), [Effect::WakeAfter(d)] if *d == TOAST_LIFETIME));

        TOAST_NOW.store(1002, Ordering::Relaxed);
        let waiting = apply(&mut s, Action::Tick(1002.0));
        assert!(
            matches!(waiting.as_slice(), [Effect::WakeAfter(d)] if *d == Duration::from_secs(2))
        );

        TOAST_NOW.store(1004, Ordering::Relaxed);
        assert!(apply(&mut s, Action::Tick(1004.0)).is_empty());
        assert!(s.notice.is_none());
        assert!(
            apply(&mut s, Action::Tick(1005.0)).is_empty(),
            "no wake is scheduled after the toast is gone"
        );
    }

    static HOVER_NOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn hover_clock() -> u64 {
        HOVER_NOW.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[test]
    fn hovering_the_toast_pauses_its_countdown_and_leaving_resumes_it() {
        use std::sync::atomic::Ordering;

        HOVER_NOW.store(1000, Ordering::Relaxed);
        let mut s = State {
            clock: hover_clock,
            notice: Some(Toast::info("Deleted “x”")),
            ..State::default()
        };
        apply(&mut s, Action::Tick(1000.0));

        HOVER_NOW.store(1001, Ordering::Relaxed);
        assert!(apply(&mut s, Action::ToastHover(true)).is_empty());
        assert!(s.notice.is_some(), "hovering must not dismiss the toast");

        HOVER_NOW.store(1003, Ordering::Relaxed);
        assert!(
            apply(&mut s, Action::Tick(1003.0)).is_empty(),
            "no wake is scheduled while the pointer holds the toast"
        );

        let resumed = apply(&mut s, Action::ToastHover(false));
        assert!(
            matches!(resumed.as_slice(), [Effect::WakeAfter(d)] if *d == Duration::from_secs(3)),
            "leaving resumes the three seconds that were left"
        );

        HOVER_NOW.store(1006, Ordering::Relaxed);
        assert!(apply(&mut s, Action::Tick(1006.0)).is_empty());
        assert!(s.notice.is_none());
    }

    #[test]
    fn an_action_toast_waits_for_its_action_instead_of_expiring() {
        use std::sync::atomic::Ordering;

        HOVER_NOW.store(2000, Ordering::Relaxed);
        let mut s = State {
            clock: hover_clock,
            notice: Some(
                Toast::danger("Deleted “x”").with_action("Undo", Action::UndoDelete(Vec::new())),
            ),
            ..State::default()
        };
        assert!(
            apply(&mut s, Action::Tick(2000.0)).is_empty(),
            "an action toast arms no deadline, so no wake is scheduled"
        );
        assert!(s.notice.as_ref().and_then(|toast| toast.due).is_none());

        HOVER_NOW.store(9999, Ordering::Relaxed);
        assert!(apply(&mut s, Action::Tick(9999.0)).is_empty());
        assert!(
            s.notice.is_some(),
            "Undo stays until it runs or another action dismisses the toast"
        );

        assert!(
            apply(&mut s, Action::ToastDismiss).is_empty(),
            "closing the toast schedules nothing"
        );
        assert!(s.notice.is_none(), "the close button dismisses it");
    }
}
