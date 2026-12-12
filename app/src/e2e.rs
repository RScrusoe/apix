//! Headless end-to-end tests: real keystrokes and clicks against the real view, with a fake transport.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use apix_core::Method;
use apix_format::{Document, Kind};
use apix_http::SendError;
use rune::{ChromeInsets, ElementInfo, Env, Key, KeyEvent, Mods, Runtime};

use crate::commands::{self, REGISTRY};
use crate::effects::{self, Deliver, Job, Runner};
use crate::fake_transport::FakeTransport;
use crate::scenes;
use crate::state::{Outcome, State};
use crate::test_server::TestServer;
use crate::theme;
use crate::transport::{HttpTransport, Transport};
use crate::views;

/// macOS traffic lights at the default titlebar position: 16 + 2 * 23 pitch + 14 wide = 76.
fn mac_window_controls() -> ChromeInsets {
    let mut insets = ChromeInsets::default();
    insets.leading = 76.0;
    insets.height = theme::space::TITLEBAR;
    insets
}

struct Harness {
    rt: Runtime<State>,
    fake: FakeTransport,
    mailbox: Arc<Mutex<Vec<Job>>>,
}

impl Harness {
    fn new(fake: FakeTransport) -> Self {
        Self::over(Arc::new(fake.clone()), fake)
    }

    /// `fake` only backs the assertions of fake-based tests; real-transport tests pass a blank one.
    fn over(transport: Arc<dyn Transport>, fake: FakeTransport) -> Self {
        let mailbox: Arc<Mutex<Vec<Job>>> = Arc::default();
        let sink = mailbox.clone();
        let deliver: Deliver = Arc::new(move |job| sink.lock().unwrap().push(job));
        let state = State {
            runner: Some(Runner { transport, deliver }),
            ..State::default()
        };
        let mut rt = Runtime::new(state, views::view, (1280.0, 820.0), Env::new(true, 1.0));
        rt.use_clipboard(&rune::clipboard::memory());
        rt.set_chrome_insets(mac_window_controls());
        rt.poll = Some(effects::poll);
        rt.on_key = Some(commands::dispatch);
        let mut harness = Self { rt, fake, mailbox };
        harness.settle();
        harness
    }

    fn with_ok_reply() -> Self {
        Self::new(FakeTransport::immediate(|| Ok(scenes::sample_reply())))
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            let jobs: Vec<Job> = std::mem::take(&mut *self.mailbox.lock().unwrap());
            for job in jobs {
                self.rt.update(|s, tx| job(s, tx));
            }
            self.rt.frame(1.0 / 60.0);
        }
    }

    fn press(&mut self, key: Key, mods: Mods) {
        self.rt.key(KeyEvent { key, mods });
        self.settle();
    }

    fn chord(&mut self, letter: char) {
        self.press(
            Key::Command(letter),
            Mods {
                cmd: true,
                logo: true,
                ..Mods::default()
            },
        );
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.press(Key::Text(c.to_string()), Mods::default());
        }
    }

    fn click(&mut self, key: &str) {
        let (x, y) = self
            .rt
            .find(key)
            .unwrap_or_else(|| panic!("no element keyed {key}"));
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.settle();
    }

    fn elements(&mut self) -> Vec<ElementInfo> {
        self.rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .collect()
    }

    fn has(&mut self, key: &str) -> bool {
        self.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some(key))
    }

    /// Text of the element keyed `key`, or of its first text descendant.
    fn text_of(&mut self, key: &str) -> String {
        let all = self.elements();
        let owner = all
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no element keyed {key}"));
        if let Some(text) = &owner.text {
            return text.clone();
        }
        let prefix = format!("{}/", owner.path);
        all.iter()
            .filter(|e| e.path.starts_with(&prefix))
            .find_map(|e| e.text.clone())
            .unwrap_or_else(|| panic!("no text under {key}"))
    }

    fn any_text_contains(&mut self, needle: &str) -> bool {
        self.elements()
            .iter()
            .any(|e| e.text.as_deref().is_some_and(|t| t.contains(needle)))
    }
}

fn send_sample(h: &mut Harness) {
    h.chord('l');
    h.type_text("example.com/a");
    h.press(
        Key::Enter,
        Mods {
            cmd: true,
            logo: true,
            ..Mods::default()
        },
    );
}

#[test]
fn typing_a_url_then_cmd_enter_sends_through_the_fake_and_renders_the_response() {
    let mut h = Harness::with_ok_reply();
    assert_eq!(
        h.text_of("empty-hint"),
        "⌘L focus URL · ⌘↵ send · ⌘K commands"
    );
    h.chord('l');
    h.type_text("example.com/a");
    h.chord('m');
    assert_eq!(
        h.rt.state.method,
        Method::Post,
        "cmd+M cycles the method even while the URL is focused"
    );

    h.press(
        Key::Enter,
        Mods {
            cmd: true,
            logo: true,
            ..Mods::default()
        },
    );
    let sent = h.fake.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, Method::Post);
    assert_eq!(sent[0].url, "https://example.com/a");

    assert_eq!(h.text_of("status"), "200");
    assert_eq!(h.text_of("reason"), "OK");
    assert!(h.has("timing-bar") && h.has("timing-legend-ttfb"));
    assert!(
        h.any_text_contains("Ada Lovelace"),
        "body lines are rendered"
    );
}

#[test]
fn escape_cancels_a_request_in_flight() {
    let mut h = Harness::new(FakeTransport::deferred());
    send_sample(&mut h);
    assert!(h.rt.state.is_sending());
    h.rt.frame(0.25);
    h.rt.frame(0.25);
    assert!(
        h.has("elapsed"),
        "the send button shows live elapsed time in flight"
    );

    h.press(Key::Escape, Mods::default());
    assert!(!h.rt.state.is_sending());
    assert_eq!(h.fake.cancel_count(), 1);
    assert_eq!(h.text_of("error-title"), "Request cancelled");
}

#[test]
fn a_failed_send_shows_the_friendly_error_panel() {
    let mut h = Harness::new(FakeTransport::immediate(|| {
        Err(SendError::Dns("nope.test".into()))
    }));
    send_sample(&mut h);
    assert!(h.has("error-panel"));
    assert_eq!(h.text_of("error-title"), "Could not find that host");
}

#[test]
fn the_palette_opens_filters_and_runs_a_command_on_enter() {
    let mut h = Harness::with_ok_reply();
    h.chord('k');
    assert!(h.has("palette"));
    h.type_text("next");
    assert!(h.has("palette-row-NextMethod"));
    assert!(
        !h.has("palette-row-Cancel"),
        "non-matching commands are filtered out"
    );

    h.press(Key::Enter, Mods::default());
    assert!(!h.has("palette"), "running a command closes the palette");
    assert_eq!(h.rt.state.method, Method::Post);
}

#[test]
fn escape_closes_the_palette_without_running_anything() {
    let mut h = Harness::with_ok_reply();
    h.chord('k');
    h.press(Key::Escape, Mods::default());
    assert!(!h.has("palette"));
    assert_eq!(h.rt.state.method, Method::Get);
}

#[test]
fn the_cheat_sheet_lists_every_registry_command() {
    let mut h = Harness::with_ok_reply();
    h.press(
        Key::Command('/'),
        Mods {
            cmd: true,
            logo: true,
            ..Mods::default()
        },
    );
    assert!(h.has("cheat-sheet"));
    for command in REGISTRY {
        assert!(
            h.has(&format!("cheat-row-{:?}", command.id)),
            "missing {}",
            command.title
        );
    }
}

#[test]
fn only_visible_lines_mount_for_a_200k_line_document() {
    let mut h = Harness::with_ok_reply();
    let body = (0..200_000)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut reply = scenes::sample_reply();
    reply.lines = Arc::new(Document::from_text(Kind::Text, &body));
    h.rt.state.outcome = Some(Outcome::Done(Box::new(reply)));
    h.rt.state.next_request_id += 1;
    h.rt.invalidate();
    h.settle();

    let mounted = h
        .elements()
        .iter()
        .filter(|e| {
            e.key.as_deref().is_some_and(|k| {
                k.strip_prefix('l')
                    .is_some_and(|n| n.parse::<usize>().is_ok())
            })
        })
        .count();
    assert!(mounted > 10, "visible lines are mounted, got {mounted}");
    assert!(
        mounted < 120,
        "only visible lines are mounted, got {mounted}"
    );
}

#[test]
fn the_wrap_toggle_flips_by_chord_and_by_click() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    assert_eq!(h.text_of("wrap-toggle"), "Wrap: off");
    h.press(
        Key::Command('z'),
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    assert!(h.rt.state.wrap, "alt+Z turns wrapping on");
    h.click("wrap-toggle");
    assert!(!h.rt.state.wrap, "clicking the toggle turns it off again");
}

#[test]
fn copy_body_puts_the_body_on_the_clipboard_and_says_so() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    h.press(
        Key::Command('c'),
        Mods {
            cmd: true,
            logo: true,
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(h.text_of("notice"), "Copied response body");
}

#[test]
fn clicking_the_headers_tab_shows_the_header_table() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    h.click("tab-headers");
    assert!(h.has("headers"));
    assert!(h.any_text_contains("x-request-id"));
}

fn tree_snapshot(h: &mut Harness) -> String {
    let mut lines = vec![];
    for e in h.elements() {
        let named = e.key.is_some() || e.text.is_some();
        if !named {
            continue;
        }
        let [x, y, w, hgt] = e.rect;
        lines.push(format!(
            "{} {} [{:.0},{:.0} {:.0}x{:.0}] {:?}",
            e.key.as_deref().unwrap_or("-"),
            e.role,
            x,
            y,
            w,
            hgt,
            e.text.as_deref().unwrap_or("")
        ));
    }
    lines.join("\n") + "\n"
}

fn assert_snapshot(name: &str, scene: fn(&mut State)) {
    let mut h = Harness::with_ok_reply();
    scene(&mut h.rt.state);
    h.rt.invalidate();
    h.settle();
    let actual = tree_snapshot(&mut h);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("test-fixtures")
        .join(format!("{name}.txt"));
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        fs::write(&path, &actual).unwrap();
        return;
    }
    let expected = fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("missing {path:?}; run with UPDATE_SNAPSHOTS=1"));
    assert_eq!(
        actual, expected,
        "snapshot {name} changed; rerun with UPDATE_SNAPSHOTS=1 if intended"
    );
}

#[test]
fn empty_scene_snapshot() {
    assert_snapshot("empty", scenes::empty);
}

#[test]
fn success_scene_snapshot() {
    assert_snapshot("success", scenes::success);
}

#[test]
fn error_scene_snapshot() {
    assert_snapshot("error", scenes::error);
}

#[test]
fn a_deferred_reply_renders_when_it_arrives_and_the_clock_stops() {
    let mut h = Harness::new(FakeTransport::deferred());
    send_sample(&mut h);
    assert!(h.has("sending"));
    h.fake.complete(Ok(scenes::sample_reply()));
    h.settle();
    assert!(!h.rt.state.is_sending());
    assert_eq!(h.text_of("status"), "200");
    assert!(!h.has("elapsed"));
}

#[test]
fn sending_through_the_real_transport_shows_status_timing_size_and_a_formatted_body() {
    let server = TestServer::json(r#"{"user":{"id":7,"name":"Ada"},"tags":["a","b"]}"#);
    let mut h = Harness::over(Arc::new(HttpTransport::default()), FakeTransport::default());
    h.chord('l');
    h.type_text(&server.url());
    h.press(
        Key::Enter,
        Mods {
            cmd: true,
            logo: true,
            ..Mods::default()
        },
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    while !h.has("status") {
        assert!(Instant::now() < deadline, "no response within 10 s");
        std::thread::sleep(Duration::from_millis(10));
        h.settle();
    }

    assert_eq!(h.text_of("status"), "200");
    assert!(h.has("timing-legend-ttfb") && h.has("timing-legend-download"));
    assert!(!h.has("timing-legend-tls"), "plain http has no tls phase");
    assert_eq!(
        h.text_of("timing-legend-connect"),
        "connect",
        "a fresh connection is timed, not marked reused"
    );
    assert!(h.text_of("size").contains("body"), "size summary is shown");
    assert!(
        h.any_text_contains("\"name\": \"Ada\""),
        "the compact body is pretty-printed one member per line"
    );
}

#[test]
fn the_top_bar_clears_the_traffic_lights_and_is_a_titlebar_tall_drag_band() {
    let mut h = Harness::with_ok_reply();
    let elements = h.elements();
    let rect_of = |key: &str| {
        elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no element keyed {key}"))
            .rect
    };
    let [method_x, ..] = rect_of("method");
    assert!(
        method_x >= 76.0,
        "method pill starts at {method_x}, inside the traffic lights"
    );
    let [_, bar_y, _, bar_height] = rect_of("url-bar");
    assert_eq!((bar_y, bar_height), (0.0, theme::space::TITLEBAR));

    h.rt.set_chrome_insets(ChromeInsets::default());
    h.settle();
    for _ in 0..60 {
        h.rt.frame(1.0 / 60.0);
    }
    let method_x = h
        .elements()
        .iter()
        .find(|e| e.key.as_deref() == Some("method"))
        .unwrap()
        .rect[0];
    assert_eq!(method_x, theme::space::LG, "no inset in full screen");
}
