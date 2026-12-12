//! Headless end-to-end tests: real keystrokes and clicks against the real view, with a fake transport.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use apix_core::{Method, Request};
use apix_format::{Document, Kind};
use apix_http::SendError;
use rune::{ChromeInsets, ElementInfo, Env, Key, KeyEvent, Mods, Runtime};

use crate::commands::{self, REGISTRY};
use crate::effects::{self, Deliver, Job, Runner};
use crate::fake_transport::FakeTransport;
use crate::paths::Paths;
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
        Self::with_state(State::default(), transport, fake)
    }

    fn with_state(state: State, transport: Arc<dyn Transport>, fake: FakeTransport) -> Self {
        let mailbox: Arc<Mutex<Vec<Job>>> = Arc::default();
        let sink = mailbox.clone();
        let deliver: Deliver = Arc::new(move |job| sink.lock().unwrap().push(job));
        let state = State {
            runner: Some(Runner { transport, deliver }),
            ..state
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

    /// A real workspace on disk: Scratch/ping.toml (POST), Scratch/users/list.toml (GET).
    fn in_workspace(dir: &std::path::Path) -> Self {
        let paths = Paths::under(dir);
        let scratch = paths.collection_dir("Scratch");
        fs::create_dir_all(&scratch).unwrap();
        let request = |name: &str, method: Method, url: &str| Request {
            name: name.into(),
            method,
            url: url.into(),
            ..Request::default()
        };
        apix_store::create_request(
            &scratch,
            std::path::Path::new(""),
            &request("ping", Method::Post, "https://a.test/ping"),
        )
        .unwrap();
        apix_store::create_folder(&scratch, std::path::Path::new(""), "users").unwrap();
        apix_store::create_request(
            &scratch,
            std::path::Path::new("users"),
            &request("list", Method::Get, "https://a.test/users"),
        )
        .unwrap();
        let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
        let mut h = Self::with_state(State::with_paths(paths), Arc::new(fake.clone()), fake);
        h.run_frames(3);
        h.settle();
        h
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

    fn run_frames(&mut self, count: usize) {
        for _ in 0..count {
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
    h.run_frames(90);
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
    h.chord('b');
    h.run_frames(60);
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
    h.run_frames(60);
    let toggle_x = h
        .elements()
        .iter()
        .find(|e| e.key.as_deref() == Some("sidebar-toggle"))
        .unwrap()
        .rect[0];
    assert_eq!(toggle_x, theme::space::LG, "no inset in full screen");
}

fn plain(key: Key) -> (Key, Mods) {
    (key, Mods::default())
}

fn cmd() -> Mods {
    Mods {
        cmd: true,
        logo: true,
        ..Mods::default()
    }
}

fn cmd_shift() -> Mods {
    Mods {
        shift: true,
        ..cmd()
    }
}

fn press_all(h: &mut Harness, keys: &[(Key, Mods)]) {
    for (key, mods) in keys {
        h.press(key.clone(), *mods);
    }
}

fn open_ping_by_keyboard(h: &mut Harness) {
    h.chord('1');
    press_all(h, &[plain(Key::Down), plain(Key::Enter)]);
}

#[test]
fn cmd_b_collapses_and_restores_the_sidebar_and_the_top_bar_inset_follows() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    assert!(h.has("sidebar-tree"));
    let open_x = h.rt.find("method").unwrap().0;
    h.chord('b');
    h.run_frames(90);
    assert_eq!(h.rt.state.sidebar.pane.shown_width(), 0.0);
    let collapsed_x = h.rt.find("method").unwrap().0;
    assert!(
        collapsed_x < open_x,
        "the editor reclaims the sidebar width"
    );
    h.chord('b');
    h.run_frames(90);
    assert!(h.rt.state.sidebar.pane.shown_width() > 0.0);
    assert_eq!(h.rt.find("method").unwrap().0, open_x);
}

#[test]
fn the_top_bar_toggle_button_collapses_the_sidebar() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.click("sidebar-toggle");
    assert_eq!(h.rt.state.sidebar.pane.shown_width(), 0.0);
}

#[test]
fn the_workspace_loads_after_the_first_frame_not_at_startup() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());
    let state = State::with_paths(paths);
    assert!(!state.sidebar.loaded, "construction never touches the tree");
    let mut h = Harness::with_state(
        state,
        Arc::new(FakeTransport::default()),
        FakeTransport::default(),
    );
    h.run_frames(3);
    assert!(h.rt.state.sidebar.loaded);
    assert!(h.has("Scratch"));
}

#[test]
fn an_empty_workspace_shows_the_hint_with_its_chords() {
    let dir = tempfile::tempdir().unwrap();
    let state = State::with_paths(Paths::under(dir.path()));
    let mut h = Harness::with_state(
        state,
        Arc::new(FakeTransport::default()),
        FakeTransport::default(),
    );
    h.run_frames(3);
    assert!(h.has("sidebar-empty"));
}

#[test]
fn sidebar_keys_navigate_expand_and_enter_opens_a_request_into_the_editor() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.chord('1');
    assert!(h.rt.state.sidebar.keys);
    assert_eq!(h.rt.state.sidebar.tree.cursor(), Some("Scratch"));

    h.press(Key::Down, Mods::default());
    let first_child = h.rt.state.sidebar.tree.cursor().unwrap().to_string();
    assert!(
        first_child.starts_with("Scratch/"),
        "moved into {first_child}"
    );

    press_all(&mut h, &[plain(Key::Up), plain(Key::Left)]);
    assert!(!h.rt.state.sidebar.tree.is_expanded("Scratch"));
    h.press(Key::Right, Mods::default());
    assert!(h.rt.state.sidebar.tree.is_expanded("Scratch"));

    open_ping_by_keyboard(&mut h);
    let open = h.rt.state.open.as_ref().expect("a request is open");
    assert!(open.rel.ends_with(".toml"));
    assert!(h.rt.state.url.text.starts_with("https://a.test/"));
    assert_eq!(h.rt.state.sidebar.tree.cursor(), Some(open.id().as_str()));
}

#[test]
fn clicking_a_request_opens_it_and_highlights_the_active_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    assert!(h.has("Scratch/ping.toml"));
    h.click("Scratch/ping.toml");
    assert_eq!(h.rt.state.method, Method::Post);
    assert_eq!(h.rt.state.url.text, "https://a.test/ping");
    assert_eq!(h.text_of("method"), "POST");
}

#[test]
fn cmd_2_returns_focus_to_the_url_bar_and_typing_edits_the_url() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    h.chord('2');
    assert!(!h.rt.state.sidebar.keys);
    h.type_text("x");
    assert!(h.rt.state.url.text.contains('x'));
}

#[test]
fn cmd_n_creates_a_request_in_rename_and_enter_commits_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.chord('1');
    h.chord('n');
    assert!(h.rt.state.sidebar.rename.is_some());
    assert!(h.has("rename-input"));
    h.press(Key::Command('a'), cmd());
    h.type_text("health");
    h.press(Key::Enter, Mods::default());
    assert!(h.rt.state.sidebar.rename.is_none());
    assert!(dir.path().join("collections/Scratch/health.toml").exists());
    assert!(h.has("Scratch/health.toml"));
}

#[test]
fn cmd_shift_n_creates_a_folder_and_escape_keeps_its_default_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.chord('1');
    h.press(Key::Command('n'), cmd_shift());
    assert!(h.rt.state.sidebar.rename.is_some());
    h.press(Key::Escape, Mods::default());
    assert!(h.rt.state.sidebar.rename.is_none());
    let created = fs::read_dir(dir.path().join("collections/Scratch"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .count();
    assert_eq!(created, 2, "users plus the new folder");
    let cursor = h.rt.state.sidebar.cursor().unwrap();
    assert_eq!(cursor.name, "New folder");
}

#[test]
fn f2_renames_the_selected_request_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    h.chord('1');
    h.press(Key::Function(2), Mods::default());
    assert!(h.rt.state.sidebar.rename.is_some());
    h.press(Key::Command('a'), cmd());
    h.type_text("pong");
    h.press(Key::Enter, Mods::default());
    assert!(dir.path().join("collections/Scratch/pong.toml").exists());
    assert!(!dir.path().join("collections/Scratch/ping.toml").exists());
}

#[test]
fn cmd_backspace_confirms_before_deleting_and_enter_confirms() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    let file = dir.path().join("collections/Scratch/ping.toml");

    h.chord('1');
    h.press(Key::Backspace, cmd());
    assert!(h.has("confirm-delete"));
    h.press(Key::Escape, Mods::default());
    assert!(!h.has("confirm-delete"));
    assert!(file.exists(), "cancelling keeps the file");

    h.press(Key::Backspace, cmd());
    h.press(Key::Enter, Mods::default());
    assert!(!file.exists());
    assert!(!h.has("confirm-delete"));
}

#[test]
fn sidebar_chords_do_not_fire_while_typing_in_the_url_bar() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    h.chord('2');
    let before = h.rt.state.sidebar.tree.visible_len();
    h.press(Key::Backspace, cmd());
    assert!(
        !h.has("confirm-delete"),
        "cmd+backspace is the editor's here"
    );
    assert_eq!(h.rt.state.sidebar.tree.visible_len(), before);
}

#[test]
fn sending_records_history_and_cmd_brackets_step_through_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    for _ in 0..3 {
        h.chord('2');
        h.press(Key::Enter, cmd());
    }
    assert_eq!(h.rt.state.history.len(), 3);
    assert!(h.has("history-chip"));
    assert_eq!(h.rt.state.history.viewing(), Some(0));

    h.press(Key::Command('['), cmd());
    assert_eq!(h.rt.state.history.viewing(), Some(1));
    h.press(Key::Command('['), cmd());
    h.press(Key::Command('['), cmd());
    assert_eq!(h.rt.state.history.viewing(), Some(2), "stops at the oldest");
    h.press(Key::Command(']'), cmd());
    assert_eq!(h.rt.state.history.viewing(), Some(1));
    assert_eq!(h.text_of("status"), "200");
}

#[test]
fn the_history_menu_opens_from_the_chip_and_selecting_an_entry_shows_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    for _ in 0..2 {
        h.chord('2');
        h.press(Key::Enter, cmd());
    }
    h.click("history-chip");
    assert!(h.has("history-menu"));
    h.click("history-entry-1");
    assert!(!h.has("history-menu"));
    assert_eq!(h.rt.state.history.viewing(), Some(1));
}

#[test]
fn history_survives_reopening_the_request_and_loads_only_then() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    h.chord('2');
    h.press(Key::Enter, cmd());
    let history_file = Paths::under(dir.path()).history_file("Scratch", "ping.toml");
    assert!(history_file.exists());
    assert!(!dir.path().join("collections/Scratch/ping.json").exists());

    let mut again = Harness::with_state(
        State::with_paths(Paths::under(dir.path())),
        Arc::new(FakeTransport::default()),
        FakeTransport::default(),
    );
    again.run_frames(3);
    assert!(
        again.rt.state.history.is_empty(),
        "nothing loads at startup"
    );
    open_ping_by_keyboard(&mut again);
    assert_eq!(again.rt.state.history.len(), 1);
    assert_eq!(again.text_of("status"), "200");
}

#[test]
fn preferences_open_by_chord_and_changing_the_count_trims_histories() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    for _ in 0..4 {
        h.chord('2');
        h.press(Key::Enter, cmd());
    }
    assert_eq!(h.rt.state.history.len(), 4);

    h.press(Key::Command(','), cmd());
    assert!(h.has("preferences"));
    assert!(h.has("kept-input"));
    h.click("kept-less");
    h.click("kept-less");
    assert_eq!(h.rt.state.prefs.responses_kept, 3);
    h.click("kept-less");
    h.click("kept-less");
    assert_eq!(h.rt.state.prefs.responses_kept, 1);
    assert_eq!(h.rt.state.history.len(), 1);

    let history_file = Paths::under(dir.path()).history_file("Scratch", "ping.toml");
    assert_eq!(crate::history::load(&history_file).len(), 1);
    let saved = crate::prefs::Preferences::load(&Paths::under(dir.path()).preferences_file());
    assert_eq!(saved.responses_kept, 1);

    h.press(Key::Escape, Mods::default());
    assert!(!h.has("preferences"));
}

#[test]
fn preferences_are_reachable_from_the_palette() {
    let mut h = Harness::with_ok_reply();
    h.chord('k');
    h.type_text("prefer");
    h.press(Key::Enter, Mods::default());
    assert!(h.has("preferences"));
    assert!(
        h.has("theme-light"),
        "the light theme is listed as coming soon"
    );
}

#[test]
fn edits_to_an_open_request_autosave_after_a_pause() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    h.chord('2');
    h.type_text("/v2");
    let file = dir.path().join("collections/Scratch/ping.toml");
    assert!(!fs::read_to_string(&file).unwrap().contains("/v2"));
    for _ in 0..4 {
        h.rt.frame(0.4);
        h.settle();
    }
    assert!(fs::read_to_string(&file).unwrap().contains("/v2"));
}

#[test]
fn dragging_the_grip_resizes_the_sidebar_and_the_width_persists() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let before = h.rt.state.sidebar.pane.width();
    let (x, y) = h.rt.find("sidebar-grip").unwrap();
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x + 40.0, y);
    h.rt.pointer_up(x + 40.0, y);
    h.settle();
    assert!(h.rt.state.sidebar.pane.width() > before);
    let saved = crate::prefs::Preferences::load(&Paths::under(dir.path()).preferences_file());
    assert_eq!(saved.sidebar_width, h.rt.state.sidebar.pane.width());
}

#[test]
fn sidebar_open_collapsed_and_preferences_scenes_match_their_snapshots() {
    assert_snapshot("sidebar", scenes::sidebar);
    assert_snapshot("sidebar-collapsed", scenes::sidebar_collapsed);
    assert_snapshot("sidebar-empty", scenes::sidebar_empty);
    assert_snapshot("history-menu", scenes::history_menu);
    assert_snapshot("preferences", scenes::preferences);
    assert_snapshot("confirm-delete", scenes::confirm_delete);
}
