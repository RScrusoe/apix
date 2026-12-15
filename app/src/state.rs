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

use crate::commands::{self, CommandId};
use crate::effects::Runner;
use crate::environment::{self, EnvironmentSet, VariableEdit};
use crate::history::{self, Entry, History};
use crate::paths::Paths;
use crate::prefs::{self, Preferences};
use crate::request_editor::{self, AuthKind, BodyMode, Draft, Tab as RequestTab};
use crate::sidebar::{self, OpenRequest, PendingSave, Sidebar};
use crate::tabs::{self, OpenTab};
use crate::theme::Theme;
use crate::transport::{Cancel, Reply};

pub const TICK: Duration = Duration::from_millis(100);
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

pub struct Palette {
    pub selected: usize,
}

pub struct ResponseFind {
    pub open: bool,
    pub query: TextEdit,
    pub hits: Arc<Vec<(usize, Range<usize>)>>,
    pub selected: usize,
    pub results_query: Option<String>,
    pub generation: u64,
    /// The query waiting out the debounce, and when it is due.
    pub pending: Option<PendingFind>,
}

pub struct PendingFind {
    pub query: String,
    /// When to run it; `None` once sent, while its results are on the way.
    pub due: Option<f64>,
}

impl Default for ResponseFind {
    fn default() -> Self {
        Self {
            open: false,
            query: TextEdit::new(""),
            hits: Arc::new(Vec::new()),
            selected: 0,
            results_query: None,
            generation: 0,
            pending: None,
        }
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
    pub find: ResponseFind,
    pub tab: Tab,
    pub request_tab: RequestTab,
    pub draft: Draft,
    pub method_menu: bool,
    pub method_menu_active: usize,
    /// UI scale, `1.0` at the default size.
    pub zoom: f32,
    pub wrap: bool,
    pub request_editor_height: f32,
    pub body_mode_menu: bool,
    pub content_type_menu: bool,
    pub content_type_header_menu: Option<usize>,
    pub palette: Option<Palette>,
    /// Lives outside `palette` so the input's edit accessor never has to unwrap.
    pub palette_query: TextEdit,
    pub cheat_sheet: bool,
    pub notice: Option<String>,
    pub runner: Option<Runner>,
    pub cancel: Option<Cancel>,
    /// `None` keeps tests and scenes away from the real disk.
    pub paths: Option<Paths>,
    pub prefs: Preferences,
    pub sidebar: Sidebar,
    pub open: Option<OpenRequest>,
    pub autosave: Option<PendingSave>,
    pub history: History,
    pub history_menu: bool,
    pub request_history: crate::request_history::RequestHistory,
    pub request_history_open: bool,
    /// The history file is read on first use, never at startup.
    pub request_history_loaded: bool,
    pub trash_open: bool,
    pub trash_entries: Vec<crate::trash::TrashEntry>,
    pub environment_editor: bool,
    pub environments: EnvironmentSet,
    pub environment_path: Option<std::path::PathBuf>,
    pub environment_name: TextEdit,
    pub environment_rows: Vec<VariableEdit>,
    pub preferences: bool,
    pub kept_edit: TextEdit,
    pub max_edit: TextEdit,
    /// Unix seconds; injectable so relative timestamps are stable in tests and scenes.
    pub clock: fn() -> u64,
    pub ai: crate::ai::AiState,
    /// Themes in the picker; read from disk the first time Preferences opens.
    pub themes: Vec<crate::theme_config::ThemeEntry>,
    pub themes_loaded: bool,
    /// Every open request tab; the active one's session is the fields above.
    pub tabs: Vec<OpenTab>,
    pub active_tab: usize,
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
            find: ResponseFind::default(),
            tab: Tab::Body,
            request_tab: RequestTab::Headers,
            draft: Draft::default(),
            method_menu: false,
            method_menu_active: 0,
            zoom: crate::zoom::DEFAULT,
            wrap: true,
            request_editor_height: prefs::DEFAULT_REQUEST_EDITOR_HEIGHT,
            body_mode_menu: false,
            content_type_menu: false,
            content_type_header_menu: None,
            palette: None,
            palette_query: TextEdit::new(""),
            cheat_sheet: false,
            notice: None,
            runner: None,
            cancel: None,
            paths: None,
            prefs: Preferences::default(),
            sidebar: Sidebar::new(prefs::DEFAULT_SIDEBAR_WIDTH),
            open: None,
            autosave: None,
            history: History::default(),
            history_menu: false,
            request_history: crate::request_history::RequestHistory::default(),
            request_history_open: false,
            request_history_loaded: false,
            trash_open: false,
            trash_entries: Vec::new(),
            environment_editor: false,
            environments: EnvironmentSet::default(),
            environment_path: None,
            environment_name: TextEdit::new(""),
            environment_rows: Vec::new(),
            preferences: false,
            kept_edit: TextEdit::new(""),
            max_edit: TextEdit::new(""),
            clock: unix_now,
            ai: crate::ai::AiState::default(),
            themes: Vec::new(),
            themes_loaded: false,
            tabs: vec![OpenTab::default()],
            active_tab: 0,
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
}

// Built once per user action and consumed immediately, so the size of the reply variant is harmless.
#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
pub enum Action {
    Run(CommandId),
    FindNext,
    FindPrevious,
    FindClose,
    FindResultsReady {
        query: String,
        generation: u64,
        hits: Vec<(usize, Range<usize>)>,
    },
    Completed {
        id: u64,
        result: Result<Reply, SendError>,
    },
    Tick(f64),
    SelectTab(Tab),
    SelectRequestTab(RequestTab),
    OpenTabNew,
    OpenTabClose(usize),
    OpenTabSelect(usize),
    SetMethod(Method),
    MethodMenu(bool),
    MethodMenuMove(isize),
    MethodMenuChoose,
    PasteCurl(String),
    PostmanFile(Result<String, String>),
    PostmanExported(Result<String, String>),
    AddHeader,
    RemoveHeader(usize),
    ToggleHeader(usize),
    AddParam,
    RemoveParam(usize),
    ToggleParam(usize),
    RemovePathParam(usize),
    TogglePathParam(usize),
    SetAuthKind(AuthKind),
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
    RequestEditorHeightSettled,
    AddFormField,
    RemoveFormField(usize),
    AddPart,
    RemovePart(usize),
    TogglePartFile(usize),
    TogglePart(usize),
    PaletteMove(isize),
    PaletteReset,
    PaletteRunSelected,
    PaletteRun(CommandId),
    Dismiss,
    /// The window is closing: flush anything still waiting to reach disk.
    Quit,
    LoadWorkspace,
    OpenNode(String),
    ClickNode(String),
    RenameCommit,
    RenameCancel,
    ConfirmDelete,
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
    RequestDragStart(String),
    RequestDragTarget(Option<String>),
    RequestDragPoint([f32; 2]),
    RequestDragEnd(bool),
    SidebarWidth(f32),
    SidebarWidthSettled,
    SidebarWidthReset,
    SetKept(u32),
    SetMaxResponseMb(u32),
    CopyThemePrompt,
    CopyThemePath,
    ReloadTheme,
    ResetTheme,
    HistorySelect(usize),
    HistoryMenu(bool),
    EnvironmentMenu(bool),
    RequestHistoryOpen(bool),
    RequestHistoryReopen(usize),
    RequestHistoryClear,
    SetRequestHistoryKept(u32),
    TrashOpen(bool),
    TrashRestore(usize),
    TrashEmpty,
    EnvironmentSelect(String),
    EnvironmentAdd,
    EnvironmentRemove,
    EnvironmentNameCommit,
    AddEnvironmentVariable,
    RemoveEnvironmentVariable(usize),
    TreeKey(String),
    AiToggle,
    AiSend,
    AiCancel,
    AiWidth(f32),
    AiWidthSettled,
    AiWidthReset,
    AiModelMenu(bool),
    AiModelSelect(Option<String>),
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
}

pub enum Effect {
    Send {
        id: u64,
        request: Request,
        max_body_bytes: u64,
    },
    Cancel,
    Copy(String),
    WakeAfter(Duration),
    OpenPostman,
    ExportPostman {
        json: String,
        file_name: String,
    },
    ChooseBinaryFile,
    FindResponse {
        query: String,
        generation: u64,
        lines: Arc<Document>,
    },
    ScrollToResponseLine(usize),
    AiSend {
        text: String,
    },
    AiCancel,
    /// Scan the themes folder off the UI thread.
    LoadThemes,
    DeleteTheme {
        path: std::path::PathBuf,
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
            || self.method_menu
            || self.body_mode_menu
            || self.content_type_menu
            || self.content_type_header_menu.is_some()
            || self.sidebar.context_point.is_some()
            || !self.sidebar.confirm_delete.is_empty()
    }

    pub fn palette_matches(&self) -> Vec<&'static commands::Command> {
        commands::ranked(&self.palette_query.text)
            .into_iter()
            .filter(|command| !(self.prefs.ai_disabled && command.id.is_ai()))
            .collect()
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
            s.notice = Some(if parsed.notes.is_empty() {
                format!("Pasted {source_name} request")
            } else {
                parsed.notes.join(" · ")
            });
        }
        Err(error) => s.notice = Some(format!("Could not parse {source_name}: {error}")),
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
            s.notice = Some(format!("Could not read the collection: {error}"));
            return Vec::new();
        }
    };
    let imported = match apix_postman::import(&json) {
        Ok(imported) => imported,
        Err(error) => {
            s.notice = Some(format!("Could not import the collection: {error}"));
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
            sidebar::reload_tree(s, None);
            let note = if warnings == 0 {
                format!("Imported {name}")
            } else {
                format!("Imported {name} · {warnings} warnings")
            };
            s.notice = Some(note);
        }
        Err(error) => s.notice = Some(format!("Could not save the import: {error}")),
    }
    Vec::new()
}

pub fn apply(s: &mut State, action: Action) -> Vec<Effect> {
    if !matches!(action, Action::Tick(_)) {
        s.notice = None;
    }
    match action {
        Action::Run(id) => run_command(s, id),
        Action::FindNext => step_response_find(s, false),
        Action::FindPrevious => step_response_find(s, true),
        Action::FindClose => {
            s.find.open = false;
            s.find.query.focused = false;
            Vec::new()
        }
        Action::FindResultsReady {
            query,
            generation,
            hits,
        } => {
            if s.find.open && s.find.generation == generation && s.find.query.text == query {
                s.find.pending = None;
                s.find.results_query = Some(query);
                s.find.hits = Arc::new(hits);
                s.find.selected = 0;
                if let Some((line, _)) = s.find.hits.first() {
                    vec![Effect::ScrollToResponseLine(*line)]
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            }
        }
        Action::Completed { id, result } => complete(s, id, result),
        Action::Tick(now) => tick(s, now),
        Action::SelectTab(tab) => {
            s.tab = tab;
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
                s.notice = Some("Cancel the running request before closing its tab".to_string());
            }
            Vec::new()
        }
        Action::OpenTabSelect(index) => {
            tabs::select(s, index);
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
            s.notice = Some(match result {
                Ok(path) => format!("Exported Postman collection to {path}"),
                Err(error) => format!("Could not export Postman collection: {error}"),
            });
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
            s.body_mode_menu = open;
            Vec::new()
        }
        Action::ContentTypeMenu(open) => {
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
            s.request_editor_height = clamp_request_editor_height(height);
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
        Action::TogglePartFile(at) => {
            if let Some(part) = s.draft.body.parts.get_mut(at) {
                part.file = !part.file;
            }
            Vec::new()
        }
        Action::TogglePart(at) => {
            if let Some(part) = s.draft.body.parts.get_mut(at) {
                part.enabled = !part.enabled;
            }
            Vec::new()
        }
        Action::PaletteMove(delta) => {
            let count = s.palette_matches().len();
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
            Vec::new()
        }
        Action::PaletteRunSelected => {
            let matches = s.palette_matches();
            let selected = s.palette.as_ref().map_or(0, |palette| palette.selected);
            match matches.get(selected) {
                Some(command) => run_from_palette(s, command.id),
                None => Vec::new(),
            }
        }
        Action::PaletteRun(id) => run_from_palette(s, id),
        Action::Dismiss => {
            s.palette = None;
            s.cheat_sheet = false;
            s.preferences = false;
            s.history_menu = false;
            s.request_history_open = false;
            s.trash_open = false;
            s.environment_editor = false;
            s.method_menu = false;
            s.body_mode_menu = false;
            s.content_type_menu = false;
            s.find.open = false;
            s.find.query.focused = false;
            sidebar::close_context_menu(s);
            s.sidebar.drag_source = None;
            s.sidebar.drag_target = None;
            s.sidebar.confirm_delete.clear();
            persist_environments(s);
            Vec::new()
        }
        Action::Quit => {
            sidebar::flush_autosave(s);
            Vec::new()
        }
        Action::LoadWorkspace => {
            sidebar::load_workspace(s);
            Vec::new()
        }
        Action::OpenNode(id) => sidebar::open_node(s, &id),
        Action::ClickNode(id) => {
            sidebar::cancel_rename(s);
            s.sidebar.keys = false;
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
        Action::ConfirmDelete => {
            sidebar::confirm_delete(s);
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
        Action::RequestDragStart(id) => {
            sidebar::request_drag_start(s, &id);
            Vec::new()
        }
        Action::RequestDragTarget(id) => {
            sidebar::request_drag_target(s, id.as_deref());
            Vec::new()
        }
        Action::RequestDragPoint(point) => {
            sidebar::request_drag_point(s, point);
            Vec::new()
        }
        Action::RequestDragEnd(cancelled) => {
            sidebar::request_drag_end(s, cancelled);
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
        Action::SetKept(n) => {
            set_kept(s, n);
            Vec::new()
        }
        Action::SetMaxResponseMb(mb) => {
            s.prefs.max_response_mb = mb.clamp(prefs::MIN_MAX_RESPONSE_MB, prefs::MAX_RESPONSE_MB);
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
            s.history_menu = open && !s.history.is_empty();
            Vec::new()
        }
        Action::RequestHistoryOpen(open) => {
            s.request_history_open = open;
            if open {
                ensure_request_history(s);
            }
            Vec::new()
        }
        Action::RequestHistoryReopen(at) => {
            reopen_request_history(s, at);
            Vec::new()
        }
        Action::RequestHistoryClear => {
            ensure_request_history(s);
            s.request_history.clear();
            save_request_history(s);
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
                    s.notice = Some(format!("Restored {}", entry.name));
                    s.trash_entries = crate::trash::list(&paths);
                    let id = crate::workspace::node_id(&entry.collection, &rel);
                    sidebar::reload_tree(s, Some(&id));
                }
                Err(error) => s.notice = Some(format!("Could not restore: {error}")),
            }
            Vec::new()
        }
        Action::TrashEmpty => {
            if let Some(paths) = &s.paths
                && let Err(error) = crate::trash::empty(paths)
            {
                s.notice = Some(format!("Could not empty Trash: {error}"));
            }
            s.trash_entries.clear();
            Vec::new()
        }
        Action::EnvironmentMenu(open) => {
            s.environment_editor = open;
            if open {
                s.url.focused = false;
                s.environment_name = TextEdit::new("");
                sync_environment_rows(s);
            } else {
                persist_environments(s);
            }
            Vec::new()
        }
        Action::EnvironmentSelect(name) => {
            s.environments.active = Some(name);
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
            s.environments.environments.retain(|env| env.name != active);
            s.environments.active = None;
            sync_environment_rows(s);
            persist_environments(s);
            Vec::new()
        }
        Action::EnvironmentNameCommit => {
            let new_name = s.environment_name.text.trim().to_string();
            if new_name.is_empty() {
                sync_environment_rows(s);
                return Vec::new();
            }
            let old_name = s.environments.active.clone();
            if let Some(active) = old_name.clone()
                && let Some(env) = s
                    .environments
                    .environments
                    .iter_mut()
                    .find(|env| env.name == active)
            {
                env.name = new_name.clone();
            }
            s.environments.active = Some(new_name);
            s.environment_name = TextEdit::new("");
            persist_environments(s);
            Vec::new()
        }
        Action::AddEnvironmentVariable => {
            if let Some(active) = s.environments.active.clone()
                && let Some(env) = s
                    .environments
                    .environments
                    .iter_mut()
                    .find(|env| env.name == active)
            {
                env.variables.push(environment::Variable {
                    name: String::new(),
                    value: String::new(),
                });
                s.environment_rows.push(VariableEdit {
                    name: TextEdit::new(""),
                    value: TextEdit::new(""),
                });
                persist_environments(s);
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
        Action::AiWidth(width) => {
            s.ai.width = crate::ai::AiState::clamp_width(width);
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
            s.ai.model_menu = open;
            Vec::new()
        }
        Action::AiModelSelect(model) => {
            s.ai.model_choice = model;
            s.ai.model_menu = false;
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
    }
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
    s.notice = Some("Theme reloaded".into());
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
                s.notice = Some(format!("Could not back up the theme file: {error}"));
                return Vec::new();
            }
            backups.push(backup.file_name().map_or_else(
                || backup.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            ));
        }
    }
    s.notice = Some(if backups.is_empty() {
        "Theme reset to default".into()
    } else {
        format!(
            "Theme reset to default. Your file is saved as {}",
            backups.join(", ")
        )
    });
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
        s.notice = Some(format!("Could not save request history: {error}"));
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
fn set_kept(s: &mut State, n: u32) {
    let n = n.min(prefs::MAX_KEPT);
    s.prefs.responses_kept = n;
    s.history.trim(n as usize);
    persist_history(s);
    if let Some(paths) = s.paths.clone() {
        history::trim_all(&paths.history_root(), n as usize);
    }
    save_prefs(s);
}

fn persist_history(s: &State) {
    let (Some(paths), Some(open)) = (&s.paths, &s.open) else {
        return;
    };
    let _ = history::save(&paths.history_file(&open.collection, &open.rel), &s.history);
}

pub fn show_history(s: &mut State, at: usize) {
    if let Some(entry) = s.history.select(at) {
        let reply = entry.reply.clone();
        invalidate_response_find(s);
        s.outcome = Some(Outcome::Done(Box::new(reply)));
    }
}

fn step_history(s: &mut State, older: bool) {
    if let Some(entry) = s.history.step(older) {
        let reply = entry.reply.clone();
        invalidate_response_find(s);
        s.outcome = Some(Outcome::Done(Box::new(reply)));
    }
}

fn invalidate_response_find(s: &mut State) {
    s.find.generation = s.find.generation.wrapping_add(1);
    s.find.hits = Arc::new(Vec::new());
    s.find.results_query = None;
    s.find.selected = 0;
    s.find.pending = None;
}

fn run_from_palette(s: &mut State, id: CommandId) -> Vec<Effect> {
    s.palette = None;
    if commands::is_enabled(s, id) {
        run_command(s, id)
    } else {
        Vec::new()
    }
}

fn step_response_find(s: &mut State, previous: bool) -> Vec<Effect> {
    let query = s.find.query.text.clone();
    if query.is_empty() || !s.find.open {
        return Vec::new();
    }
    if s.find.results_query.as_deref() != Some(query.as_str()) {
        let Some(lines) = s.reply().map(|reply| reply.lines.clone()) else {
            return Vec::new();
        };
        s.find.generation = s.find.generation.wrapping_add(1);
        s.find.results_query = None;
        s.find.hits = Arc::new(Vec::new());
        s.find.selected = 0;
        // Marks the query as sent so the debounce waits for its results instead of re-sending.
        s.find.pending = Some(PendingFind {
            query: query.clone(),
            due: None,
        });
        return vec![Effect::FindResponse {
            query,
            generation: s.find.generation,
            lines,
        }];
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
    vec![Effect::ScrollToResponseLine(s.find.hits[s.find.selected].0)]
}

fn run_command(s: &mut State, id: CommandId) -> Vec<Effect> {
    match id {
        CommandId::Send => send(s),
        CommandId::Cancel => cancel(s),
        CommandId::FocusUrl => {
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
            let curl = apix_curl::to_curl(&s.request());
            s.notice = Some("Copied request as curl".into());
            vec![Effect::Copy(curl)]
        }
        CommandId::ImportPostman => {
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
                    s.notice = Some(format!("Choose where to export {name}"));
                    vec![Effect::ExportPostman {
                        json,
                        file_name: format!("{name}.postman_collection.json"),
                    }]
                }
                Err(error) => {
                    s.notice = Some(error);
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
                s.find.open = false;
                s.find.query.focused = false;
                Vec::new()
            } else {
                s.find.open = true;
                s.find.query.focused = true;
                s.find.results_query = None;
                step_response_find(s, false)
            }
        }
        CommandId::Palette => {
            let opening = s.palette.is_none();
            s.cheat_sheet = false;
            s.url.focused = false;
            s.palette_query = TextEdit::new("");
            s.palette_query.focused = opening;
            s.palette = opening.then_some(Palette { selected: 0 });
            Vec::new()
        }
        CommandId::CheatSheet => {
            s.palette = None;
            s.url.focused = false;
            s.cheat_sheet = !s.cheat_sheet;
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
                s.notice = Some("Cancel the running request before closing its tab".to_string());
            }
            Vec::new()
        }
        CommandId::SaveRequest => {
            if s.open.is_some() {
                sidebar::flush_autosave(s);
                s.notice = Some("Saved".to_string());
            } else {
                sidebar::save_as_new(s);
            }
            Vec::new()
        }
        CommandId::NextTab => {
            tabs::cycle(s, true);
            Vec::new()
        }
        CommandId::PrevTab => {
            tabs::cycle(s, false);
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
            s.environment_editor = opening;
            if opening {
                s.environment_name = TextEdit::new("");
                sync_environment_rows(s);
            } else {
                persist_environments(s);
            }
            Vec::new()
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
    }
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
        s.notice = Some(format!("Unresolved variables: {names}"));
    }
    s.next_request_id += 1;
    invalidate_response_find(s);
    let id = s.next_request_id;
    s.outcome = None;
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
    s.outcome = Some(Outcome::Failed(SendError::Cancelled));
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
    s.outcome = Some(match result {
        Ok(reply) => {
            remember(s, &reply);
            record_request_history(s, sent, &reply);
            Outcome::Done(Box::new(reply))
        }
        Err(error) => {
            s.history.clear_view();
            Outcome::Failed(error)
        }
    });
    Vec::new()
}

fn remember(s: &mut State, reply: &Reply) {
    if s.open.is_none() || s.prefs.responses_kept == 0 {
        return;
    }
    let entry = Entry {
        at: (s.clock)(),
        reply: reply.clone(),
        truncated: false,
    };
    s.history.push(entry, s.prefs.responses_kept as usize);
    persist_history(s);
}

fn tick(s: &mut State, now: f64) -> Vec<Effect> {
    let mut effects = sidebar::autosave_tick(s, now);
    effects.extend(find_tick(s, now));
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
        Some(pending) if pending.query == query => match pending.due {
            Some(due) if now >= due => {
                s.find.pending = Some(PendingFind {
                    query: query.clone(),
                    due: None,
                });
                step_response_find(s, false)
            }
            _ => Vec::new(),
        },
        _ => {
            s.find.pending = Some(PendingFind {
                query,
                due: Some(now + FIND_DEBOUNCE.as_secs_f64()),
            });
            vec![Effect::WakeAfter(FIND_DEBOUNCE)]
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
        assert_eq!(s.notice, None, "any later action clears the notice");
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
                query: query.clone(),
                generation: *generation,
                hits,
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
                query: "first".into(),
                generation: 0,
                hits: vec![(0, 0..5)],
            },
        );
        assert!(effects.is_empty());
        assert!(s.find.hits.is_empty());
        assert!(s.find.results_query.is_none());
    }

    #[test]
    fn the_default_split_is_half_the_space_below_the_titlebar() {
        assert_eq!(
            State::default().request_editor_height,
            (crate::theme::layout::DEFAULT_WINDOW_HEIGHT - crate::theme::layout::TITLEBAR) / 2.0
        );
    }

    #[test]
    fn request_editor_height_is_clamped_and_saved() {
        let mut s = State::default();
        apply(&mut s, Action::RequestEditorHeight(10_000.0));
        assert_eq!(
            s.request_editor_height,
            crate::theme::request_editor::MAX_HEIGHT
        );
        apply(&mut s, Action::RequestEditorHeightSettled);
        assert_eq!(s.prefs.request_editor_height, s.request_editor_height);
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
            elsewhere.push(
                Entry {
                    at,
                    reply: reply("x"),
                    truncated: false,
                },
                5,
            );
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
                query: "alphab".into(),
                generation,
                hits: Vec::new(),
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
        assert_eq!(s.notice.as_deref(), Some("Copied request as curl"));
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
        apply(&mut s, Action::TogglePartFile(0));
        assert!(s.draft.body.parts[0].file);
        apply(&mut s, Action::TogglePart(0));
        assert!(!s.draft.body.parts[0].enabled);
        apply(&mut s, Action::TogglePartFile(9));
        apply(&mut s, Action::TogglePart(9));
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
}
