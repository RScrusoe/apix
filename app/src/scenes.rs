//! Fixed states for `--scene` rendering and snapshot tests.

use std::sync::Arc;
use std::time::Duration;

use apix_core::{Method, Response, Size, Timing};
use apix_format::{Document, Kind};
use apix_http::SendError;
use rune::TextEdit;

use crate::state::{Outcome, State};
use crate::transport::Reply;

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

pub fn empty(_: &mut State) {}

pub fn success(s: &mut State) {
    s.url = TextEdit::new(SAMPLE_URL);
    s.method = Method::Get;
    s.next_request_id = 1;
    s.outcome = Some(Outcome::Done(Box::new(sample_reply())));
}

pub fn error(s: &mut State) {
    s.url = TextEdit::new("https://api.exmple.com/v1/users");
    s.next_request_id = 1;
    s.outcome = Some(Outcome::Failed(SendError::Dns("api.exmple.com".into())));
}
