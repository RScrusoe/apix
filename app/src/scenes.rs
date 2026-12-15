//! Fixed states for `--scene` rendering and snapshot tests.

use std::sync::Arc;
use std::time::Duration;

use apix_core::{Body, KeyValue, Method, Request, Response, Size, Timing};
use apix_format::{Document, Kind};
use apix_http::SendError;
use rune::{PointerPress, TextEdit};
use rune_kit::PaneState;

use crate::environment::{Environment, EnvironmentSet, Variable, VariableEdit};
use crate::history::Entry;
use crate::prefs::DEFAULT_SIDEBAR_WIDTH;
use crate::request_editor::{self, Tab as RequestTab};
use crate::sidebar::OpenRequest;
use crate::state::{Outcome, State};
use crate::transport::Reply;
use crate::trash::TrashEntry;
use crate::workspace::{self, Kind as NodeKind, Node};

pub const SAMPLE_URL: &str = "https://api.example.com/v1/users?limit=2";

const SAMPLE_BODY: &str = r#"{
  "users": [
    {
      "id": 1042,
      "name": "Ada Lovelace",
      "email": "ada@example.com",
      "active": true,
      "plan": "pro",
      "last_login": null
    },
    {
      "id": 1043,
      "name": "Grace Hopper",
      "email": "grace@example.com",
      "active": false,
      "plan": "free",
      "last_login": "2026-12-01T09:30:00Z"
    }
  ],
  "next_cursor": "dXNlcjoxMDQz",
  "took_ms": 12.5
}"#;

pub fn reply_with_body(body: &str) -> Reply {
    let ms = Duration::from_millis;
    let response = Response {
        status: 200,
        reason: "OK".into(),
        http_version: "HTTP/2".into(),
        headers: vec![
            (
                "content-type".into(),
                "application/json; charset=utf-8".into(),
            ),
            ("cache-control".into(), "no-store".into()),
            (
                "x-request-id".into(),
                "7f3a9c1e-52b4-4e0a-9d61-0c2e8b7a41f5".into(),
            ),
            (
                "access-control-allow-credentials-and-cross-origin-policy".into(),
                "true".into(),
            ),
        ],
        body: Vec::new(),
        body_truncated: false,
        timing: Timing {
            dns: Some(ms(8)),
            connect: Some(ms(21)),
            tls: Some(ms(34)),
            ttfb: ms(96),
            download: ms(11),
            total: ms(170),
        },
        size: Size {
            headers: 312,
            body_wire: body.len() as u64 / 2,
            body_decoded: body.len() as u64,
        },
    };
    Reply {
        response,
        secure: true,
        lines: Arc::new(Document::from_text(Kind::Json, body)),
    }
}

pub fn sample_reply() -> Reply {
    reply_with_body(SAMPLE_BODY)
}

pub fn empty(s: &mut State) {
    s.sidebar.pane = PaneState::new(DEFAULT_SIDEBAR_WIDTH).collapsed();
}

pub fn success(s: &mut State) {
    s.sidebar.pane = PaneState::new(DEFAULT_SIDEBAR_WIDTH).collapsed();
    s.url = TextEdit::new(SAMPLE_URL);
    s.method = Method::Get;
    s.next_request_id = 1;
    s.outcome = Some(Outcome::Done(Box::new(sample_reply())));
}

pub fn response_cookies(s: &mut State) {
    success(s);
    if let Some(Outcome::Done(reply)) = &mut s.outcome {
        reply.response.headers.extend([
            (
                "set-cookie".into(),
                "session=abc123; Path=/; HttpOnly; SameSite=Lax".into(),
            ),
            (
                "set-cookie".into(),
                "theme=dark; Path=/; Secure; Max-Age=86400".into(),
            ),
        ]);
    }
    s.tab = crate::state::Tab::Cookies;
}

pub fn response_find(s: &mut State) {
    success(s);
    let Some(Outcome::Done(reply)) = &s.outcome else {
        return;
    };
    s.find.open = true;
    s.find.query = TextEdit::new("Ada");
    s.find.results_query = Some("Ada".into());
    s.find.hits = Arc::new(reply.lines.find("Ada", true));
    s.find.selected = 0;
}

pub fn error(s: &mut State) {
    s.sidebar.pane = PaneState::new(DEFAULT_SIDEBAR_WIDTH).collapsed();
    s.url = TextEdit::new("https://api.exmple.com/v1/users");
    s.next_request_id = 1;
    s.outcome = Some(Outcome::Failed(SendError::Dns("api.exmple.com".into())));
}

pub fn request_headers(s: &mut State) {
    empty(s);
    s.url = TextEdit::new(SAMPLE_URL);
    s.request_tab = RequestTab::Headers;
    s.draft = request_editor::Draft::from_request(&Request {
        headers: vec![
            KeyValue::new("Accept", "application/json"),
            KeyValue::new("Content-Type", "application/json"),
            KeyValue::new("X-Api-Key", "demo-key"),
        ],
        ..Request::default()
    });
}

pub fn request_body(s: &mut State) {
    empty(s);
    s.url = TextEdit::new("https://api.example.com/v1/users");
    s.method = Method::Post;
    s.request_tab = RequestTab::Body;
    s.draft = request_editor::Draft::from_request(&Request {
        method: Method::Post,
        body: Body::Raw {
            text: "{\n  \"name\": \"Ada\",\n  \"plan\": \"pro\"\n}".into(),
            content_type: "application/json".into(),
        },
        ..Request::default()
    });
}

pub fn graphql_body(s: &mut State) {
    empty(s);
    s.url = TextEdit::new("https://api.example.com/graphql");
    s.method = Method::Post;
    s.request_tab = RequestTab::Body;
    s.draft = request_editor::Draft::from_request(&Request {
        method: Method::Post,
        body: Body::Raw {
            text: r#"{"query":"query User($id: ID!) { user(id: $id) { name email } }","variables":{"id":"1042"}}"#.into(),
            content_type: "application/json".into(),
        },
        ..Request::default()
    });
}

pub fn request_params(s: &mut State) {
    empty(s);
    let request = Request {
        url: "https://api.example.com/users/{user_id}?limit=20&cursor=next%2fpage#results".into(),
        ..Request::default()
    };
    s.url = TextEdit::new(&request.url);
    s.request_tab = RequestTab::Params;
    s.draft = request_editor::Draft::from_request(&request);
    s.draft.path_params[0].value = TextEdit::new("1042");
}

pub fn method_menu(s: &mut State) {
    success(s);
    s.method_menu = true;
    s.method_menu_active = 1;
}

const SCENE_NOW: u64 = 1_800_000_000;

fn scene_clock() -> u64 {
    SCENE_NOW
}

fn sample_node(collection: &str, rel: &str, name: &str, kind: NodeKind) -> Node {
    Node {
        name: name.into(),
        kind,
        collection: collection.into(),
        rel: rel.into(),
    }
}

fn sample_request(name: &str, method: Method, url: &str) -> NodeKind {
    NodeKind::Request(Box::new(Request {
        name: name.into(),
        method,
        url: url.into(),
        ..Request::default()
    }))
}

/// A small workspace in memory, so scenes never read the disk.
fn sample_workspace(s: &mut State) {
    let mut tree = workspace::new_tree();
    let mut add = |parent: Option<&str>, node: Node| {
        let id = node.id();
        tree.insert(parent, id, node);
    };
    add(
        None,
        sample_node("Scratch", "", "Scratch", NodeKind::Collection),
    );
    add(
        Some("Scratch"),
        sample_node("Scratch", "users", "Users", NodeKind::Folder),
    );
    add(
        Some("Scratch/users"),
        sample_node(
            "Scratch",
            "users/list-users.toml",
            "List users",
            sample_request("List users", Method::Get, SAMPLE_URL),
        ),
    );
    add(
        Some("Scratch/users"),
        sample_node(
            "Scratch",
            "users/create-user.toml",
            "Create user",
            sample_request(
                "Create user",
                Method::Post,
                "https://api.example.com/v1/users",
            ),
        ),
    );
    add(
        Some("Scratch/users"),
        sample_node(
            "Scratch",
            "users/delete-user.toml",
            "Delete user",
            sample_request(
                "Delete user",
                Method::Delete,
                "https://api.example.com/v1/users/7",
            ),
        ),
    );
    add(
        Some("Scratch"),
        sample_node(
            "Scratch",
            "ping.toml",
            "Ping",
            sample_request("Ping", Method::Get, "https://api.example.com/ping"),
        ),
    );
    add(
        Some("Scratch"),
        sample_node(
            "Scratch",
            "update-profile.toml",
            "Update profile",
            sample_request(
                "Update profile",
                Method::Patch,
                "https://api.example.com/v1/me",
            ),
        ),
    );
    tree.expand_to("Scratch/users/list-users.toml");
    s.sidebar.tree = tree;
    s.sidebar.loaded = true;
    s.clock = scene_clock;
}

fn open_sample_request(s: &mut State) {
    sample_workspace(s);
    s.sidebar.tree.select("Scratch/users/list-users.toml");
    s.open = Some(OpenRequest {
        collection: "Scratch".into(),
        rel: "users/list-users.toml".into(),
        saved: Request {
            name: "List users".into(),
            method: Method::Get,
            url: SAMPLE_URL.into(),
            ..Request::default()
        },
    });
    s.url = TextEdit::new(SAMPLE_URL);
}

fn sample_history(s: &mut State) {
    for (age, body) in [
        (7_200, "{\"v\": 1}"),
        (300, "{\"v\": 2}"),
        (20, SAMPLE_BODY),
    ] {
        let entry = Entry {
            at: SCENE_NOW - age,
            reply: reply_with_body(body),
            truncated: false,
        };
        s.history.push(entry, 5);
    }
    s.outcome = Some(Outcome::Done(Box::new(sample_reply())));
}

pub fn sidebar(s: &mut State) {
    open_sample_request(s);
    sample_history(s);
    crate::sidebar::open_context_menu(
        s,
        "Scratch/users/list-users.toml",
        PointerPress { x: 150.0, y: 132.0 },
    );
}

pub fn sidebar_collapsed(s: &mut State) {
    open_sample_request(s);
    sample_history(s);
    s.sidebar.pane = PaneState::new(DEFAULT_SIDEBAR_WIDTH).collapsed();
}

pub fn sidebar_empty(s: &mut State) {
    s.sidebar.loaded = true;
    let mut tree = workspace::new_tree();
    tree.insert(
        None,
        "Scratch",
        sample_node("Scratch", "", "Scratch", NodeKind::Collection),
    );
    tree.set_expanded("Scratch", true);
    tree.select("Scratch");
    s.sidebar.tree = tree;
}

pub fn history_menu(s: &mut State) {
    sidebar(s);
    crate::sidebar::close_context_menu(s);
    s.history_menu = true;
}

pub fn request_tabs(s: &mut State) {
    success(s);
    s.url = TextEdit::new("https://api.example.com/v1/users");
    crate::tabs::new_tab(s);
    s.method = Method::Post;
    s.url = TextEdit::new("https://api.example.com/v1/orders");
    crate::tabs::new_tab(s);
    s.method = Method::Post;
    s.url = TextEdit::new("https://api.example.com/graphql");
    crate::tabs::select(s, 1);
}

pub fn request_tabs_light(s: &mut State) {
    request_tabs(s);
    use_light(s);
}

pub fn ai_panel(s: &mut State) {
    open_sample_request(s);
    s.ai.open = true;
    s.ai.input = TextEdit::new("Add ?limit=5");
    s.ai.push_user("search and find all 25-40 product ids and give the names");
    s.ai.apply_event(apix_ai::Event::AssistantText {
        text: "Searching your workspace…".into(),
    });
    s.ai.apply_event(apix_ai::Event::ToolUse {
        id: "t1".into(),
        name: "search_requests".into(),
        input: serde_json::json!({ "query": "users" }),
    });
    s.ai.apply_event(apix_ai::Event::ToolResult {
        tool_use_id: "t1".into(),
        is_error: false,
        text: "1. [GET] List users  https://api.example.com/v1/users?limit=2&expand=organizations,members,permissions,audit_log&include_deleted=true&page_cursor=dXNlcjoxMDQzMDAwMDAwMDAwMDAwMDAwMA==\n   path: Scratch/users/list-users.toml\n   headers: authorization=Bearer eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0".into(),
    });
    s.ai.apply_event(apix_ai::Event::AssistantText {
        text: "Found it. Here is what I will send:\n\n```http\nGET https://api.example.com/v1/users?limit=2\n```\n\n| Field | Value |\n|---|---|\n| Limit | 2 |\n| Cursor | none |\n\nSending **now** with `limit=5`…".into(),
    });
    s.ai.apply_event(apix_ai::Event::ToolUse {
        id: "t2".into(),
        name: "send_request".into(),
        input: serde_json::json!({
            "request": { "method": "GET", "url": "https://dummyjson.com/products?limit=100&skip=0" }
        }),
    });
    s.ai.model = Some("claude-sonnet-4-5".into());
    s.ai.status = Some(crate::ai::AiStatus::Thinking);
    s.ai.last_turn = Some(crate::ai::AiTurn {
        duration_ms: 1200,
        cost_usd: 0.004,
        is_error: false,
    });
}

pub fn ai_model_menu(s: &mut State) {
    ai_panel(s);
    s.ai.model_menu = true;
}

/// The picker's rows without touching disk: the two defaults and one custom theme.
fn sample_themes() -> Vec<crate::theme_config::ThemeEntry> {
    use crate::theme_config::ThemeEntry;
    let dark = crate::theme::Theme::dark();
    let light = crate::theme::Theme::light();
    vec![
        ThemeEntry {
            name: "Default dark".into(),
            id: "dark".into(),
            path: None,
            swatch: [dark.bg, dark.surface_raised, dark.accent],
        },
        ThemeEntry {
            name: "Default light".into(),
            id: "light".into(),
            path: None,
            swatch: [light.bg, light.surface_raised, light.accent],
        },
        ThemeEntry {
            name: "Sunset".into(),
            id: "sunset.toml".into(),
            path: Some("/themes/sunset.toml".into()),
            swatch: [light.surface_raised, dark.surface_raised, dark.warn],
        },
    ]
}

/// Swaps in the built-in light theme, for checking contrast.
fn use_light(s: &mut State) {
    s.theme = crate::theme::Theme::light();
    s.kit = s.theme.to_kit();
}

pub fn ai_panel_light(s: &mut State) {
    ai_panel(s);
    use_light(s);
}

pub fn preferences_light(s: &mut State) {
    preferences(s);
    use_light(s);
}

pub fn preferences(s: &mut State) {
    sidebar(s);
    crate::sidebar::close_context_menu(s);
    s.kept_edit = TextEdit::new(s.prefs.responses_kept.to_string());
    s.themes = sample_themes();
    s.themes_loaded = true;
    s.preferences = true;
}

pub fn confirm_delete(s: &mut State) {
    sidebar(s);
    crate::sidebar::close_context_menu(s);
    s.sidebar.tree.select("Scratch/users/delete-user.toml");
    s.sidebar.confirm_delete = vec!["Scratch/users/delete-user.toml".into()];
}

pub fn request_history(s: &mut State) {
    sidebar(s);
    crate::sidebar::close_context_menu(s);
    let mut history = crate::request_history::RequestHistory::default();
    for (age, status, body) in [
        (30, 200, SAMPLE_BODY),
        (300, 404, "{\"error\": \"no such user\"}"),
    ] {
        history.push(
            crate::request_history::Entry::new(
                SCENE_NOW - age,
                Request {
                    name: "List users".into(),
                    method: Method::Get,
                    url: SAMPLE_URL.into(),
                    ..Request::default()
                },
                status,
                vec![("content-type".into(), "application/json".into())],
                body.to_string(),
                120,
            ),
            25,
        );
    }
    s.request_history = history;
    s.request_history_loaded = true;
    s.request_history_open = true;
}

pub fn trash(s: &mut State) {
    sidebar(s);
    crate::sidebar::close_context_menu(s);
    s.trash_entries = vec![
        TrashEntry {
            id: "1800000000-0".into(),
            collection: "Scratch".into(),
            rel: "users/delete-user.toml".into(),
            name: "Delete user".into(),
            is_request: true,
            deleted_at: SCENE_NOW - 3_600,
        },
        TrashEntry {
            id: "1799900000-0".into(),
            collection: "Scratch".into(),
            rel: "old-folder".into(),
            name: "Old folder".into(),
            is_request: false,
            deleted_at: SCENE_NOW - 3 * 86_400,
        },
    ];
    s.trash_open = true;
}

pub fn palette(s: &mut State) {
    success(s);
    s.palette = Some(crate::state::Palette { selected: 0 });
    s.palette_query = TextEdit::new("send");
}

pub fn cheat_sheet(s: &mut State) {
    success(s);
    s.cheat_sheet = true;
}

pub fn environments(s: &mut State) {
    sidebar(s);
    crate::sidebar::close_context_menu(s);
    s.environments = EnvironmentSet {
        active: Some("Local".into()),
        environments: vec![Environment {
            name: "Local".into(),
            variables: vec![
                Variable {
                    name: "baseUrl".into(),
                    value: "https://api.example.test".into(),
                },
                Variable {
                    name: "token".into(),
                    value: "secret".into(),
                },
            ],
        }],
    };
    s.environment_rows = s.environments.environments[0]
        .variables
        .iter()
        .map(VariableEdit::from_variable)
        .collect();
    s.environment_editor = true;
}
