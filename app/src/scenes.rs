//! Fixed states for `--scene` rendering and snapshot tests.

use std::sync::Arc;
use std::time::Duration;

use apix_core::{Method, Request, Response, Size, Timing};
use apix_format::{Document, Kind};
use apix_http::SendError;
use rune::TextEdit;
use rune_kit::PaneState;

use crate::history::Entry;
use crate::prefs::DEFAULT_SIDEBAR_WIDTH;
use crate::sidebar::OpenRequest;
use crate::state::{Outcome, State};
use crate::transport::Reply;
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

pub fn error(s: &mut State) {
    s.sidebar.pane = PaneState::new(DEFAULT_SIDEBAR_WIDTH).collapsed();
    s.url = TextEdit::new("https://api.exmple.com/v1/users");
    s.next_request_id = 1;
    s.outcome = Some(Outcome::Failed(SendError::Dns("api.exmple.com".into())));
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
    s.history_menu = true;
}

pub fn preferences(s: &mut State) {
    sidebar(s);
    s.kept_edit = TextEdit::new(s.prefs.responses_kept.to_string());
    s.preferences = true;
}

pub fn confirm_delete(s: &mut State) {
    sidebar(s);
    s.sidebar.tree.select("Scratch/users/delete-user.toml");
    s.sidebar.confirm_delete = Some("Scratch/users/delete-user.toml".into());
}
