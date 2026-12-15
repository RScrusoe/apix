//! End-to-end checks against a fake `claude` script: no subscription, no network.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use apix_ai::{Event, Session, SessionCommand};
use serde_json::json;

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    let mut permissions = std::fs::metadata(&path).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions).unwrap();
    path
}

fn next_event(events: &Receiver<Event>) -> Event {
    events
        .recv_timeout(Duration::from_secs(5))
        .expect("an event from the fake CLI")
}

#[test]
fn session_streams_events_in_order_and_delivers_user_text() {
    let temp = tempfile::tempdir().unwrap();
    // Echoing the raw stdin line inside a JSON string would produce invalid JSON, so the
    // script extracts just the text value first.
    let claude = script(
        temp.path(),
        "claude",
        r#"#!/bin/sh
read -r line
text=$(printf '%s' "$line" | sed -n 's/.*"text":"\([^"]*\)".*/\1/p')
printf '%s\n' '{"type":"system","subtype":"init","session_id":"sess-1"}'
printf '{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"got %s"}]}}\n' "$text"
printf '%s\n' '{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"tu1","name":"search_requests","input":{"query":"x"}}]}}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"duration_ms":12,"total_cost_usd":0.01}'
"#,
    );
    let command = SessionCommand::new(claude, temp.path().join("apix"), temp.path().join("ws"));
    let (mut session, events) = Session::start(&command).unwrap();

    session.send("ping").unwrap();

    assert_eq!(
        next_event(&events),
        Event::SystemInit {
            session_id: "sess-1".into(),
            model: None,
        }
    );
    assert_eq!(
        next_event(&events),
        Event::AssistantText {
            text: "got ping".into()
        }
    );
    assert_eq!(
        next_event(&events),
        Event::ToolUse {
            id: "tu1".into(),
            name: "search_requests".into(),
            input: json!({ "query": "x" }),
        }
    );
    assert_eq!(
        next_event(&events),
        Event::Result {
            is_error: false,
            duration_ms: 12,
            cost_usd: 0.01,
            message: None,
        }
    );
    assert!(matches!(
        events.recv_timeout(Duration::from_millis(300)),
        Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected)
    ));
}

#[test]
fn dropping_the_session_kills_the_cli() {
    let temp = tempfile::tempdir().unwrap();
    let claude = script(temp.path(), "claude", "#!/bin/sh\nexec sleep 30\n");
    let command = SessionCommand::new(claude, temp.path().join("apix"), temp.path().join("ws"));
    let (session, _events) = Session::start(&command).unwrap();
    let started = Instant::now();

    drop(session);

    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn cancel_stops_a_sleeping_cli_promptly() {
    let temp = tempfile::tempdir().unwrap();
    let claude = script(temp.path(), "claude", "#!/bin/sh\nexec sleep 30\n");
    let command = SessionCommand::new(claude, temp.path().join("apix"), temp.path().join("ws"));
    let (mut session, events) = Session::start(&command).unwrap();
    let started = Instant::now();

    session.cancel().unwrap();

    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(2)),
        Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected)
    ));
}
