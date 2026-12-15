//! Headless end-to-end tests: real keystrokes and clicks against the real view, with a fake transport.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use apix_ai::Event;

use apix_core::{Method, Request};
use apix_format::{Document, Kind};
use apix_http::SendError;
use rune::{ChromeInsets, ElementInfo, Env, Key, KeyEvent, Mods, Runtime, TextEdit};

use crate::ai::{AiLauncher, ChatSession};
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
    insets.height = theme::layout::TITLEBAR;
    insets
}

struct Harness {
    rt: Runtime<State>,
    fake: FakeTransport,
    ai: FakeAi,
    mailbox: Arc<Mutex<Vec<Job>>>,
    clipboard: rune::clipboard::MemoryClipboard,
}

/// A fake `claude`: the test pushes events and inspects what the panel sent.
#[derive(Clone, Default)]
struct FakeAi {
    shared: Arc<FakeAiShared>,
}

#[derive(Default)]
struct FakeAiShared {
    events: Mutex<Option<mpsc::Sender<Event>>>,
    sent: Mutex<Vec<String>>,
    cancelled: AtomicBool,
}

impl AiLauncher for FakeAi {
    fn start(
        &self,
        _command: &apix_ai::SessionCommand,
    ) -> Result<(Box<dyn ChatSession>, mpsc::Receiver<Event>), String> {
        let (sender, receiver) = mpsc::channel();
        *self.shared.events.lock().unwrap() = Some(sender);
        self.shared.cancelled.store(false, Ordering::SeqCst);
        Ok((
            Box::new(FakeAiSession {
                shared: self.shared.clone(),
            }),
            receiver,
        ))
    }
}

struct FakeAiSession {
    shared: Arc<FakeAiShared>,
}

impl ChatSession for FakeAiSession {
    fn send(&mut self, text: &str) -> Result<(), String> {
        self.shared.sent.lock().unwrap().push(text.to_string());
        Ok(())
    }

    fn cancel(&mut self) {
        self.shared.cancelled.store(true, Ordering::SeqCst);
    }
}

impl FakeAi {
    /// Pushes one event through the panel's pump thread.
    fn emit(&self, event: Event) {
        if let Some(sender) = self.shared.events.lock().unwrap().as_ref() {
            sender.send(event).unwrap();
        }
    }

    fn sent(&self) -> Vec<String> {
        self.shared.sent.lock().unwrap().clone()
    }

    fn cancelled(&self) -> bool {
        self.shared.cancelled.load(Ordering::SeqCst)
    }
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
        Self::with_size(state, transport, fake, (1280.0, 820.0))
    }

    fn with_size(
        state: State,
        transport: Arc<dyn Transport>,
        fake: FakeTransport,
        viewport: (f32, f32),
    ) -> Self {
        let mailbox: Arc<Mutex<Vec<Job>>> = Arc::default();
        let sink = mailbox.clone();
        let deliver: Deliver = Arc::new(move |job| sink.lock().unwrap().push(job));
        let ai = FakeAi::default();
        let state = State {
            runner: Some(Runner {
                transport,
                deliver,
                ai: Arc::new(ai.clone()),
            }),
            ..state
        };
        let clipboard = rune::clipboard::memory();
        let mut rt = Runtime::new(state, views::view, viewport, Env::new(true, 1.0));
        rt.use_clipboard(&clipboard);
        rt.set_chrome_insets(mac_window_controls());
        rt.poll = Some(effects::poll);
        rt.on_key = Some(commands::dispatch);
        let mut harness = Self {
            rt,
            fake,
            ai,
            mailbox,
            clipboard,
        };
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

    fn right_click(&mut self, key: &str) {
        let (x, y) = self
            .rt
            .find(key)
            .unwrap_or_else(|| panic!("no element keyed {key}"));
        self.rt.secondary_down(x, y);
        self.rt.secondary_up(x, y);
        self.settle();
    }

    fn paste(&mut self, text: &str) {
        self.clipboard
            .set_content(rune::ClipboardContent::new(text));
        self.rt.update(|_, tx| tx.request_paste());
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

    /// The key of the element that currently holds focus, if it has one.
    fn focused_key(&mut self) -> Option<String> {
        self.elements()
            .into_iter()
            .find(|e| e.focused)
            .and_then(|e| e.key)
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
fn a_long_url_keeps_the_url_field_inside_the_window() {
    let mut h = Harness::with_ok_reply();
    let long = format!(
        "https://docs.example.com/{}/edit?range=A1%3AZ9",
        "segment".repeat(90)
    );
    h.rt.state.url = TextEdit::new(&long);
    h.rt.invalidate();
    h.settle();
    let url = h
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("url-field"))
        .expect("url field");
    let [x, _, w, _] = url.rect;
    assert!(
        x + w <= 1280.0 + 0.5,
        "url field ends at {} outside the 1280 px window",
        x + w
    );
    assert!(
        h.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("send")),
        "send button must stay laid out"
    );
}

#[test]
fn parameter_editor_replaces_path_values_and_omits_disabled_query_rows() {
    let mut h = Harness::with_ok_reply();
    let url = "https://api.test/users/{user_id}?active=true&limit=20#top";
    h.rt.state.url = rune::TextEdit::new(url);
    h.click("req-tab-params");
    assert!(h.has("path-param-value-0"));
    assert!(h.has("param-name-0"));
    h.rt.state.draft.path_params[0].value.text = "user 7".into();
    h.click("param-enabled-1");
    h.click("send");
    let sent = h.fake.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].url,
        "https://api.test/users/user%207?active=true#top"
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
fn response_find_searches_highlights_and_navigates_matches() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.outcome = Some(Outcome::Done(Box::new(scenes::sample_reply())));
    h.rt.invalidate();
    h.settle();
    h.chord('f');
    assert!(h.rt.state.find.open, "⌘F should open response find");
    assert!(h.has("response-find-input"));
    h.type_text("Ada");
    h.press(Key::Enter, Mods::default());

    let deadline = Instant::now() + Duration::from_secs(5);
    while h.rt.state.find.results_query.as_deref() != Some("Ada") {
        assert!(Instant::now() < deadline, "response search did not finish");
        std::thread::sleep(Duration::from_millis(10));
        h.settle();
    }
    assert_eq!(h.rt.state.find.hits.len(), 2);
    assert_eq!(h.rt.state.find.selected, 0);
    assert!(h.has("response-find-count"));
    assert_eq!(h.text_of("response-find-count"), "1 of 2");

    h.press(
        Key::Enter,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(
        h.rt.state.find.selected, 1,
        "previous wraps from first to last"
    );
    assert_eq!(h.text_of("response-find-count"), "2 of 2");
    h.press(Key::Escape, Mods::default());
    assert!(!h.has("response-find-input"));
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
    assert_eq!(h.text_of("wrap-toggle"), "Wrap: on");
    h.press(
        Key::Command('z'),
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    assert!(!h.rt.state.wrap, "alt+Z turns wrapping off");
    h.click("wrap-toggle");
    assert!(h.rt.state.wrap, "clicking the toggle turns it on again");
}

#[test]
fn body_mode_and_content_type_are_selected_from_dropdowns() {
    let mut h = Harness::with_ok_reply();
    h.click("req-tab-body");
    h.click("body-mode-select");
    assert!(h.has("body-mode-menu-content"));
    h.click("body-mode-menu-option-raw");
    assert_eq!(
        h.rt.state.draft.body.mode,
        crate::request_editor::BodyMode::Raw
    );
    h.click("body-content-type-select");
    h.click("content-type-menu-option-text/plain");
    assert_eq!(h.rt.state.draft.body.content_type.text, "text/plain");
}

#[test]
fn graphql_body_mode_edits_query_and_variables_and_sends_json() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.url = TextEdit::new("https://api.test/graphql");
    h.rt.invalidate();
    h.click("req-tab-body");
    h.click("body-mode-select");
    h.click("body-mode-menu-option-GraphQL");
    assert!(h.has("graphql-query-field"));
    assert!(h.has("graphql-variables-field"));
    h.rt.state.draft.body.graphql_query = TextEdit::new("query User { user { name } }");
    h.rt.state.draft.body.graphql_variables = TextEdit::new(r#"{"id":"42"}"#);
    h.rt.invalidate();
    h.press(Key::Enter, cmd());
    let sent = h.fake.sent();
    let apix_core::Body::Raw { text, content_type } = &sent[0].body else {
        panic!("GraphQL request should be JSON")
    };
    let payload: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(payload["query"], "query User { user { name } }");
    assert_eq!(payload["variables"]["id"], "42");
    assert_eq!(content_type, "application/json");
}

#[test]
fn content_type_header_suggestions_update_the_header_value() {
    let mut h = Harness::with_ok_reply();
    h.rt.state
        .draft
        .headers
        .push(crate::request_editor::Field::new(
            "Content-Type",
            "application/custom",
        ));
    h.rt.invalidate();
    h.run_frames(20);
    h.settle();
    assert_eq!(h.rt.state.draft.headers[0].name.text, "Content-Type");
    assert!(h.has("request-headers"));
    assert!(h.has("header-row-0"));
    h.click("header-content-type-suggest-0");
    h.click("content-type-header-menu-0-option-text/csv");
    assert_eq!(h.rt.state.draft.headers[0].value.text, "text/csv");
    assert_eq!(h.rt.state.content_type_header_menu, None);
}

#[test]
fn binary_body_uses_a_file_picker_control_instead_of_a_path_text_field() {
    let mut h = Harness::with_ok_reply();
    h.click("req-tab-body");
    h.click("body-mode-select");
    h.click("body-mode-menu-option-binary");
    assert!(h.has("binary-file-select"));
    assert!(!h.has("binary-path"));
    let effects = crate::state::apply(&mut h.rt.state, crate::state::Action::ChooseBinaryFile);
    assert!(matches!(
        effects.as_slice(),
        [crate::state::Effect::ChooseBinaryFile]
    ));
}

#[test]
fn the_response_wrap_toggle_is_available_while_showing_headers() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    h.click("tab-headers");
    assert_eq!(h.text_of("wrap-toggle"), "Wrap: on");
    h.click("wrap-toggle");
    assert!(!h.rt.state.wrap);
}

#[test]
fn response_cookies_tab_shows_parsed_fields_and_original_set_cookie_header() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    if let Some(Outcome::Done(reply)) = &mut h.rt.state.outcome {
        reply.response.headers.extend([
            (
                "Set-Cookie".into(),
                "session=abc123; Path=/; HttpOnly; SameSite=Lax".into(),
            ),
            ("set-cookie".into(), "theme=dark; Secure".into()),
        ]);
    }
    h.rt.invalidate();
    h.settle();
    h.click("tab-cookies");
    assert!(h.has("cookies"));
    assert_eq!(h.text_of("cookie-name-0"), "session");
    assert_eq!(h.text_of("cookie-value-0"), "abc123");
    assert!(h.text_of("cookie-attributes-0").contains("HttpOnly"));
    assert!(h.text_of("cookie-attributes-0").contains("SameSite=Lax"));
    assert!(
        h.text_of("cookie-raw-0")
            .contains("Set-Cookie: session=abc123")
    );
    assert_eq!(h.text_of("cookie-name-1"), "theme");
}

#[test]
fn response_cookies_tab_shows_empty_state_when_no_set_cookie_headers_exist() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    h.click("tab-cookies");
    assert!(h.has("cookies-empty"));
    assert_eq!(h.text_of("cookies-empty"), "No response cookies");
}

#[test]
fn dragging_the_request_response_divider_resizes_and_persists() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let before = h.rt.state.request_editor_height;
    let (x, y) = h.rt.find("request-response-resize-grip").unwrap();
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x, y + 60.0);
    h.rt.pointer_up(x, y + 60.0);
    h.settle();
    assert!(h.rt.state.request_editor_height > before);
    let saved = crate::prefs::Preferences::load(&Paths::under(dir.path()).preferences_file());
    assert_eq!(
        saved.request_editor_height,
        h.rt.state.request_editor_height
    );
}

#[test]
fn request_tabs_are_created_switched_and_closed_by_keyboard() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.url = TextEdit::new("https://one.test");
    h.rt.invalidate();
    h.settle();
    h.chord('t');
    assert_eq!(h.rt.state.tabs.len(), 2);
    assert_eq!(h.rt.state.active_tab, 1);
    h.rt.state.url = TextEdit::new("https://two.test");
    h.rt.invalidate();
    h.settle();
    h.press(
        Key::Tab,
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    assert_eq!(h.rt.state.active_tab, 0);
    assert_eq!(h.rt.state.url.text, "https://one.test");
    h.press(
        Key::Tab,
        Mods {
            ctrl: true,
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(h.rt.state.active_tab, 1);
    assert_eq!(h.rt.state.url.text, "https://two.test");
    h.click("open-tab-close-1");
    assert_eq!(h.rt.state.tabs.len(), 1);
    assert_eq!(h.rt.state.url.text, "https://one.test");
}

#[test]
fn many_tabs_stay_inside_the_window() {
    let mut h = Harness::with_ok_reply();
    for index in 0..8 {
        h.rt.state.url = TextEdit::new(format!("https://example.com/request/{index}"));
        h.rt.invalidate();
        h.chord('t');
    }
    assert_eq!(h.rt.state.tabs.len(), 9);
    let add = h
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("open-tab-add"))
        .expect("new-tab button");
    let [x, _, w, _] = add.rect;
    assert!(
        x + w <= 1280.0 + 0.5,
        "new-tab button ends at {} outside the 1280 px window",
        x + w
    );
}

#[test]
fn saving_an_unsaved_tab_creates_a_request_and_binds_the_tab() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.chord('t');
    h.chord('l');
    h.type_text("https://api.test/orders");
    h.chord('s');
    let (collection, rel) = {
        let open = h.rt.state.open.as_ref().expect("tab bound to a request");
        (open.collection.clone(), open.rel.clone())
    };
    let path = Paths::under(dir.path())
        .collection_dir(&collection)
        .join(rel);
    assert!(path.exists(), "request file was not written: {path:?}");
    assert_eq!(h.rt.state.tabs.len(), 2, "saving must not add or drop tabs");
    assert_eq!(h.text_of("notice"), "Saved as a new request");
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
    assert!(h.any_text_contains("access-control-allow-credentials-and-cross-origin-policy"));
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
fn request_tabs_scene_snapshot() {
    assert_snapshot("request-tabs", scenes::request_tabs);
}

#[test]
fn ai_panel_scene_snapshot() {
    assert_snapshot("ai-panel", scenes::ai_panel);
}

#[test]
fn ai_model_menu_scene_snapshot() {
    assert_snapshot("ai-model-menu", scenes::ai_model_menu);
}

#[test]
fn the_model_chip_opens_the_picker_and_a_choice_applies() {
    let mut h = Harness::with_ok_reply();
    h.chord('j');
    h.click("ai-model-chip");
    assert!(h.has("ai-model-menu-content"));

    h.click("ai-model-menu-option-sonnet");
    assert!(!h.has("ai-model-menu-content"));
    assert_eq!(h.rt.state.ai.model_choice.as_deref(), Some("sonnet"));
    assert!(h.any_text_contains("sonnet"));
}

#[test]
fn disabling_ai_hides_the_button_the_panel_and_the_shortcut() {
    let mut h = Harness::with_ok_reply();
    h.chord('j');
    assert!(h.has("ai-panel"));

    h.rt.state.prefs.ai_disabled = true;
    h.rt.invalidate();
    h.settle();
    assert!(!h.has("ai-panel"));
    assert!(!h.has("ai-toggle"));
    h.chord('j');
    assert!(!h.has("ai-panel"));

    h.rt.state.prefs.ai_disabled = false;
    h.rt.invalidate();
    h.settle();
    assert!(h.has("ai-toggle"));
}

#[test]
fn the_preferences_toggle_disables_ai() {
    let mut h = Harness::with_ok_reply();
    h.chord(',');
    assert!(h.has("ai-enabled-toggle"));
    h.click("ai-enabled-toggle");
    assert!(h.rt.state.prefs.ai_disabled);
    h.press(Key::Escape, Mods::default());
    assert!(!h.has("ai-toggle"));

    h.rt.state.preferences = true;
    h.rt.invalidate();
    h.settle();
    h.click("ai-enabled-toggle");
    assert!(!h.rt.state.prefs.ai_disabled);
}

#[test]
fn the_theme_picker_switches_the_active_theme() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
    // Tall enough that the theme list is not below the preferences fold.
    let mut h = Harness::with_size(
        State::with_paths(Paths::under(dir.path())),
        Arc::new(fake.clone()),
        fake,
        (1280.0, 1400.0),
    );
    h.chord(',');
    wait_for(&mut h, |h| h.has("theme-light"));

    h.click("theme-light");
    assert_eq!(h.rt.state.prefs.theme.as_deref(), Some("light"));
    assert_eq!(
        h.rt.state.theme.bg.hex(),
        crate::theme::Theme::light().bg.hex()
    );

    h.click("theme-dark");
    assert_eq!(h.rt.state.prefs.theme, None);
    assert_eq!(
        h.rt.state.theme.bg.hex(),
        crate::theme::Theme::dark().bg.hex()
    );
}

#[test]
fn a_custom_theme_can_be_deleted_from_the_picker() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());
    std::fs::create_dir_all(paths.themes_dir()).unwrap();
    let file = paths.themes_dir().join("sunset.toml");
    std::fs::write(&file, "name = \"Sunset\"\n").unwrap();
    let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
    let mut h = Harness::with_size(
        State::with_paths(Paths::under(dir.path())),
        Arc::new(fake.clone()),
        fake,
        (1280.0, 1400.0),
    );
    h.chord(',');
    wait_for(&mut h, |h| h.has("theme-sunset.toml"));

    h.click("theme-delete-sunset.toml");
    assert!(!file.exists());
}

#[test]
fn the_ai_toggle_button_opens_and_closes_the_panel() {
    let mut h = Harness::with_ok_reply();
    h.click("ai-toggle");
    assert!(h.has("ai-panel"));
    h.click("ai-toggle");
    assert!(!h.has("ai-panel"));
}

#[test]
fn mod_j_toggles_the_ai_panel_and_focuses_the_composer() {
    let mut h = Harness::with_ok_reply();
    h.chord('j');
    assert!(h.has("ai-panel"));
    assert!(h.rt.state.ai.input.focused);

    h.chord('j');
    assert!(!h.has("ai-panel"));
}

#[test]
fn typing_then_enter_sends_the_message_and_clears_the_composer() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.chord('j');
    h.type_text("find users");
    h.press(Key::Enter, Mods::default());

    assert_eq!(h.ai.sent(), ["find users"]);
    assert!(h.any_text_contains("find users"));
    assert!(h.rt.state.ai.is_thinking());
    assert_eq!(h.rt.state.ai.input.text, "");
}

#[test]
fn the_send_button_sends_and_then_stops() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.chord('j');
    h.type_text("hi");
    h.click("ai-send");
    assert_eq!(h.ai.sent(), ["hi"]);
    assert!(h.rt.state.ai.is_thinking());

    h.click("ai-send");
    assert!(h.ai.cancelled());
    assert!(!h.rt.state.ai.is_thinking());
}

#[test]
fn escape_stops_a_running_turn() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.chord('j');
    h.type_text("hi");
    h.press(Key::Enter, Mods::default());
    h.press(Key::Escape, Mods::default());

    assert!(h.ai.cancelled());
    assert!(!h.rt.state.ai.is_thinking());
    assert!(h.any_text_contains("Stopped."));
}

#[test]
fn assistant_events_land_in_the_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.chord('j');
    h.type_text("hi");
    h.press(Key::Enter, Mods::default());
    h.ai.emit(Event::AssistantText {
        text: "Here you go".into(),
    });

    wait_for(&mut h, |h| h.any_text_contains("Here you go"));
}

/// Drains delivered jobs until the condition holds; the AI pump runs on its own thread.
fn wait_for(h: &mut Harness, mut done: impl FnMut(&mut Harness) -> bool) {
    let started = Instant::now();
    loop {
        h.settle();
        if done(h) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timed out waiting for the UI"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn success_scene_snapshot() {
    assert_snapshot("success", scenes::success);
}

#[test]
fn response_cookies_scene_snapshot() {
    assert_snapshot("response-cookies", scenes::response_cookies);
}

#[test]
fn response_find_scene_snapshot() {
    assert_snapshot("response-find", scenes::response_find);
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
    let [_, strip_y, _, strip_height] = rect_of("open-tabs");
    assert_eq!(
        (strip_y, strip_height),
        (0.0, theme::request_editor::TAB_STRIP_HEIGHT)
    );
    let [_, bar_y, _, bar_height] = rect_of("url-bar");
    assert_eq!(
        (bar_y, bar_height),
        (
            theme::request_editor::TAB_STRIP_HEIGHT,
            theme::layout::TITLEBAR
        )
    );

    h.rt.set_chrome_insets(ChromeInsets::default());
    h.settle();
    h.run_frames(60);
    let toggle_x = h
        .elements()
        .iter()
        .find(|e| e.key.as_deref() == Some("sidebar-toggle"))
        .unwrap()
        .rect[0];
    assert_eq!(
        toggle_x,
        crate::theme::Theme::dark().spacing.large,
        "no inset in full screen"
    );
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
fn request_context_menu_duplicates_renames_and_confirms_delete() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let source = "Scratch/ping.toml";

    h.right_click(source);
    assert!(h.has("sidebar-request-context-menu"));
    h.click("url-field");
    assert!(!h.has("sidebar-request-context-menu"));

    h.right_click(source);
    h.click("sidebar-request-context-item0");
    let duplicate = dir.path().join("collections/Scratch/ping-copy.toml");
    assert!(duplicate.exists());
    assert!(h.rt.state.sidebar.tree.contains("Scratch/ping-copy.toml"));

    h.right_click("Scratch/ping-copy.toml");
    h.click("sidebar-request-context-item6");
    h.press(Key::Command('a'), cmd());
    h.type_text("renamed copy");
    h.press(Key::Enter, Mods::default());
    assert!(
        dir.path()
            .join("collections/Scratch/renamed-copy.toml")
            .exists()
    );

    h.right_click("Scratch/renamed-copy.toml");
    h.click("sidebar-request-context-item7");
    assert!(h.has("confirm-delete"));
    h.click("confirm-delete-yes");
    assert!(
        !dir.path()
            .join("collections/Scratch/renamed-copy.toml")
            .exists()
    );
}

#[test]
fn the_context_menu_lists_each_rows_shortcut() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.right_click("Scratch/ping.toml");
    for chord in ["⌘D", "⌘X", "⌘C", "⌘V", "F2", "⌘⌫"] {
        assert!(
            h.any_text_contains(chord),
            "{chord} should be listed in the context menu"
        );
    }
}

#[test]
fn cmd_d_duplicates_the_selected_item() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.chord('1');
    h.rt.state.sidebar.tree.select("Scratch/ping.toml");
    h.chord('d');
    assert!(
        dir.path()
            .join("collections/Scratch/ping-copy.toml")
            .exists(),
        "⌘D duplicates the request without opening the context menu"
    );
}

#[test]
fn the_sidebar_header_creates_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.click("sidebar-new-folder");
    assert!(h.has("rename-input"), "the new folder opens in rename");
    assert_eq!(h.rt.state.sidebar.rename_edit.text, "New folder");
    h.press(Key::Escape, Mods::default());
    assert!(
        fs::read_dir(dir.path().join("collections/Scratch"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_dir())
            .count()
            >= 2
    );
}

#[test]
fn dragging_a_request_shows_a_ghost_following_the_pointer() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let (x, y) = h.rt.find("Scratch/ping.toml").unwrap();
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x, y + 20.0);
    h.settle();
    assert!(
        h.has("sidebar-drag-ghost"),
        "the dragged row follows the pointer"
    );
    h.rt.pointer_up(x, y + 20.0);
    h.settle();
    assert!(!h.has("sidebar-drag-ghost"));
}

#[test]
fn dragging_a_request_onto_a_folder_moves_it_and_nested_folders_can_be_created() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let (x, y) = h.rt.find("Scratch/ping.toml").unwrap();
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x, y + crate::theme::Metrics::default().sidebar_row_height);
    h.rt.pointer_up(x, y + crate::theme::Metrics::default().sidebar_row_height);
    h.settle();
    assert!(
        dir.path()
            .join("collections/Scratch/users/ping.toml")
            .exists()
    );

    h.click("Scratch/users");
    h.press(
        Key::Command('n'),
        Mods {
            cmd: true,
            shift: true,
            logo: true,
            ..Mods::default()
        },
    );
    h.type_text("nested");
    h.press(Key::Enter, Mods::default());
    assert!(dir.path().join("collections/Scratch/users/nested").is_dir());
}

#[test]
fn dragging_a_request_onto_a_sibling_reorders_the_sidebar_and_store() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    apix_store::create_request(
        &collection,
        std::path::Path::new(""),
        &Request {
            name: "Zulu".into(),
            url: "https://z.test".into(),
            ..Request::default()
        },
    )
    .unwrap();
    h.rt.update(|s, tx| effects::dispatch(s, crate::state::Action::LoadWorkspace, tx));
    h.settle();

    let (x, y) = h.rt.find("Scratch/zulu.toml").unwrap();
    let target_y = h.rt.find("Scratch/ping.toml").unwrap().1;
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x, target_y);
    h.rt.pointer_up(x, target_y);
    h.settle();

    let visible: Vec<_> = (0..h.rt.state.sidebar.tree.visible_len())
        .filter_map(|row| h.rt.state.sidebar.tree.visible_id(row))
        .collect();
    assert_eq!(
        visible,
        [
            "Scratch",
            "Scratch/zulu.toml",
            "Scratch/ping.toml",
            "Scratch/users"
        ]
    );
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
    assert_eq!(h.text_of("notice"), "Moved to Trash · kept 14 days");

    h.press(
        Key::Backspace,
        Mods {
            shift: true,
            ..cmd()
        },
    );
    assert!(h.has("trash"));
    assert!(h.has("trash-restore-0"));
    h.click("trash-restore-0");
    assert!(
        file.exists(),
        "restoring from Trash brings the request back"
    );
    h.click("trash-done");
    assert!(!h.has("trash"));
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
        h.has("theme-setting"),
        "the theme picker is part of the sheet"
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
    assert_snapshot("environments", scenes::environments);
    assert_snapshot("trash", scenes::trash);
    assert_snapshot("request-history", scenes::request_history);
    assert_snapshot("request-headers", scenes::request_headers);
    assert_snapshot("request-body", scenes::request_body);
    assert_snapshot("graphql-body", scenes::graphql_body);
    assert_snapshot("request-params", scenes::request_params);
    assert_snapshot("method-menu", scenes::method_menu);
    assert_snapshot("palette", scenes::palette);
    assert_snapshot("cheat-sheet", scenes::cheat_sheet);
}

#[test]
fn option_arrows_step_over_url_punctuation_instead_of_jumping_to_the_ends() {
    let mut h = Harness::with_ok_reply();
    h.chord('l');
    h.type_text("https://x.io/a");
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    h.press(Key::Left, alt);
    assert_eq!(h.rt.state.url.range(), (13, 13), "before /a");
    h.press(Key::Left, alt);
    assert_eq!(h.rt.state.url.range(), (12, 12), "before the slash");
    h.press(Key::Right, alt);
    assert_eq!(h.rt.state.url.range(), (13, 13), "after the slash");
}

#[test]
fn clicking_the_method_pill_opens_a_dropdown_and_selects_a_method() {
    let mut h = Harness::with_ok_reply();
    h.click("method");
    assert!(h.has("method-menu-content"));
    h.click("method-menu-option-POST");
    assert_eq!(h.rt.state.method, Method::Post);
    assert!(!h.has("method-menu-content"));
    assert_eq!(h.text_of("method"), "POST");
}

#[test]
fn request_header_rows_are_editable_and_travel_with_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    h.click("req-tab-headers");
    assert!(h.has("request-headers"));
    h.click("add-header");
    h.run_frames(20);
    h.settle();
    h.click("header-name-0");
    assert!(
        h.rt.state.draft.headers[0].name.focused,
        "clicking the header field focuses it"
    );
    h.type_text("X-Trace");
    assert_eq!(
        h.rt.state.draft.headers[0].name.text, "X-Trace",
        "clicking the field focuses it for typing"
    );
    h.click("header-value-0");
    h.type_text("abc");
    assert_eq!(h.rt.state.draft.headers[0].value.text, "abc");
    h.chord('2');
    h.press(Key::Enter, cmd());
    let sent = h.fake.sent();
    assert!(
        sent[0]
            .headers
            .iter()
            .any(|header| { header.name == "X-Trace" && header.value == "abc" })
    );
}

#[test]
fn sent_requests_land_in_history_and_reopen_as_a_draft_with_their_response() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    h.press(Key::Command('h'), cmd_shift());
    assert!(h.has("request-history"));
    assert_eq!(h.rt.state.request_history.len(), 1);
    assert_eq!(
        h.rt.state.request_history.entries()[0].request.url,
        "https://example.com/a"
    );

    h.click("request-history-reopen-0");
    assert!(!h.has("request-history"));
    assert_eq!(h.rt.state.url.text, "https://example.com/a");
    assert_eq!(h.text_of("status"), "200");

    h.press(Key::Command('h'), cmd_shift());
    h.click("request-history-clear");
    assert!(h.rt.state.request_history.is_empty());
    assert!(h.has("request-history-empty"));
}

#[test]
fn pasting_curl_into_the_url_bar_parses_it_and_shows_a_toast() {
    let mut h = Harness::with_ok_reply();
    h.chord('l');
    h.paste("curl -X PUT 'https://api.test/items/2' -H 'X-Test: yes' -d '{\"a\":1}'");
    assert_eq!(h.rt.state.method, Method::Put);
    assert_eq!(h.rt.state.url.text, "https://api.test/items/2");
    assert_eq!(h.text_of("notice"), "Pasted curl request");
    assert_eq!(
        h.rt.state.request_tab,
        crate::request_editor::Tab::Body,
        "a non-GET command opens the body editor"
    );
    assert!(h.has("body-raw-field"));
    assert_eq!(h.rt.state.draft.headers[0].name.text, "X-Test");
}

#[test]
fn pasting_httpie_into_the_url_bar_parses_it_and_shows_a_toast() {
    let mut h = Harness::with_ok_reply();
    h.chord('l');
    h.paste("http POST https://api.test/items X-Test:yes name=Ada");
    assert_eq!(h.rt.state.method, Method::Post);
    assert_eq!(h.rt.state.url.text, "https://api.test/items");
    assert_eq!(h.text_of("notice"), "Pasted HTTPie request");
    assert_eq!(h.rt.state.draft.headers[0].name.text, "X-Test");
    assert_eq!(
        h.rt.state.draft.body.mode,
        crate::request_editor::BodyMode::Raw
    );
}

#[test]
fn copy_as_curl_command_copies_the_edited_request() {
    let mut h = Harness::with_ok_reply();
    h.chord('l');
    h.type_text("example.com/a");
    h.press(
        Key::Command('c'),
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    assert_eq!(h.text_of("notice"), "Copied request as curl");
    let clipboard = h.clipboard.text().expect("copied text");
    assert!(clipboard.contains("example.com/a"));
}

#[test]
fn environment_editor_creates_variables_and_expands_them_on_send() {
    let mut h = Harness::with_ok_reply();
    h.press(Key::Command('e'), cmd());
    assert!(h.has("environment-editor"));

    h.click("environment-name-input");
    h.type_text("Local");
    h.click("environment-add");
    assert!(h.has("environment-row-Local"));

    h.click("add-env-var");
    h.click("env-var-name-0");
    h.type_text("host");
    h.click("env-var-value-0");
    h.type_text("api.test");
    h.click("environment-done");
    assert!(!h.has("environment-editor"));

    h.chord('l');
    h.type_text("https://{{host}}/users");
    h.press(Key::Enter, cmd());
    assert_eq!(h.fake.sent()[0].url, "https://api.test/users");
}

#[test]
fn zoom_chords_step_up_down_and_reset_the_window_scale() {
    let mut h = Harness::with_ok_reply();
    assert_eq!(h.rt.state.zoom, crate::zoom::DEFAULT);
    h.press(Key::Command('='), cmd());
    assert!(
        (h.rt.state.zoom - (crate::zoom::DEFAULT + crate::zoom::STEP)).abs() < 1e-5,
        "{}",
        h.rt.state.zoom
    );
    h.press(Key::Command('-'), cmd());
    assert_eq!(h.rt.state.zoom, crate::zoom::DEFAULT);
    for _ in 0..30 {
        h.press(Key::Command('='), cmd());
    }
    assert_eq!(h.rt.state.zoom, crate::zoom::MAX);
    h.press(Key::Command('0'), cmd());
    assert_eq!(h.rt.state.zoom, crate::zoom::DEFAULT);
}

#[test]
fn escape_closes_every_overlay() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let overlays: [((Key, Mods), &str); 6] = [
        ((Key::Command('k'), cmd()), "palette"),
        ((Key::Command('/'), cmd()), "cheat-sheet"),
        ((Key::Command(','), cmd()), "preferences"),
        ((Key::Command('e'), cmd()), "environment-editor"),
        ((Key::Backspace, cmd_shift()), "trash"),
        ((Key::Command('h'), cmd_shift()), "request-history"),
    ];
    for ((key, mods), element) in overlays {
        h.press(key, mods);
        assert!(h.has(element), "{element} should open");
        h.press(Key::Escape, Mods::default());
        assert!(!h.has(element), "{element} should close on escape");
    }
}

#[test]
fn tab_moves_focus_forward_and_shift_tab_moves_it_back() {
    let mut h = Harness::with_ok_reply();
    h.chord('l');
    assert_eq!(h.focused_key().as_deref(), Some("url"));

    h.press(Key::Tab, Mods::default());
    let after_one = h.focused_key().expect("Tab lands on another element");
    assert_ne!(after_one, "url", "Tab moves focus off the URL");

    h.press(
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(
        h.focused_key().as_deref(),
        Some("url"),
        "Shift+Tab moves focus back"
    );

    let mut stops = vec!["url".to_string()];
    for _ in 0..40 {
        h.press(Key::Tab, Mods::default());
        let at = h.focused_key().expect("focus never drops while tabbing");
        let wrapped = at == "url";
        stops.push(at);
        if wrapped {
            break;
        }
    }
    assert_eq!(
        stops.last().map(String::as_str),
        Some("url"),
        "Tab wraps: {stops:?}"
    );
    assert!(stops.len() > 3, "several stops in the cycle: {stops:?}");
}

#[test]
fn overlays_fit_inside_the_minimum_window() {
    let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
    let mut h = Harness::with_size(
        State::default(),
        Arc::new(fake.clone()),
        fake,
        (900.0, 560.0),
    );
    let mut check = |key: &str, open: fn(&mut State)| {
        h.rt.update(|s, _| open(s));
        h.settle();
        let elements = h.elements();
        let rect = elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} should render"))
            .rect;
        let [_, top, _, height] = rect;
        assert!(
            top + height <= 560.0,
            "{key} runs past the minimum window: top {top} + height {height}"
        );
        h.rt.update(|s, _| {
            crate::state::apply(s, crate::state::Action::Dismiss);
        });
    };
    check("palette", |s| {
        s.palette = Some(crate::state::Palette { selected: 0 })
    });
    check("cheat-sheet", |s| s.cheat_sheet = true);
    check("preferences", |s| s.preferences = true);
    check("environment-editor", |s| s.environment_editor = true);
    check("trash", |s| s.trash_open = true);
    check("request-history", |s| s.request_history_open = true);
}

#[test]
fn new_request_lands_inside_the_selected_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.chord('1');
    press_all(&mut h, &[plain(Key::Down), plain(Key::Down)]);
    assert_eq!(h.rt.state.sidebar.tree.cursor(), Some("Scratch/users"));
    h.chord('n');
    h.type_text("inside");
    h.press(Key::Enter, Mods::default());
    assert!(
        dir.path()
            .join("collections/Scratch/users/inside.toml")
            .exists(),
        "the new request goes into the selected folder"
    );
    assert!(
        h.rt.state
            .sidebar
            .tree
            .get("Scratch/users/inside.toml")
            .is_some()
    );
}

#[test]
fn collapse_all_folds_every_open_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.chord('1');
    h.press(Key::Down, Mods::default());
    h.press(Key::Down, Mods::default());
    h.press(Key::Right, Mods::default());
    assert!(h.rt.state.sidebar.tree.is_expanded("Scratch/users"));
    h.press(
        Key::Left,
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    assert!(!h.rt.state.sidebar.tree.is_expanded("Scratch"));
    assert!(!h.rt.state.sidebar.tree.is_expanded("Scratch/users"));
}

#[test]
fn method_menu_moves_with_arrows_and_enter_chooses() {
    let mut h = Harness::with_ok_reply();
    h.click("method");
    h.press(Key::Down, Mods::default());
    h.press(Key::Enter, Mods::default());
    assert_eq!(h.rt.state.method, Method::Post);
    assert!(!h.has("method-menu-content"));

    h.click("method");
    h.press(Key::Down, Mods::default());
    h.press(Key::Escape, Mods::default());
    assert!(!h.has("method-menu-content"));
    assert_eq!(h.rt.state.method, Method::Post, "escape keeps the method");
}

#[test]
fn palette_arrows_move_the_selection_and_wrap() {
    let mut h = Harness::with_ok_reply();
    h.chord('k');
    h.type_text("request");
    let matches = h.rt.state.palette_matches().len();
    assert!(matches > 1);
    assert_eq!(h.rt.state.palette.as_ref().unwrap().selected, 0);
    h.press(Key::Down, Mods::default());
    assert_eq!(h.rt.state.palette.as_ref().unwrap().selected, 1);
    h.press(Key::Up, Mods::default());
    h.press(Key::Up, Mods::default());
    assert_eq!(
        h.rt.state.palette.as_ref().unwrap().selected,
        matches - 1,
        "up from the first wraps to the last"
    );
    h.press(Key::Down, Mods::default());
    assert_eq!(h.rt.state.palette.as_ref().unwrap().selected, 0);
}

#[test]
fn find_without_matches_says_so() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.outcome = Some(Outcome::Done(Box::new(scenes::sample_reply())));
    h.rt.invalidate();
    h.settle();
    h.chord('f');
    h.type_text("zzzz-not-there");
    h.press(Key::Enter, Mods::default());
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.rt.state.find.results_query.as_deref() != Some("zzzz-not-there") {
        assert!(Instant::now() < deadline, "response search did not finish");
        std::thread::sleep(Duration::from_millis(10));
        h.settle();
    }
    assert!(h.rt.state.find.hits.is_empty());
    assert_eq!(h.text_of("response-find-count"), "No matches");
}

#[test]
fn reopening_from_the_global_request_history_restores_the_response() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    for _ in 0..2 {
        h.chord('2');
        h.press(Key::Enter, cmd());
    }
    h.press(Key::Command('h'), cmd_shift());
    assert!(h.has("request-history"));
    assert!(h.has("request-history-reopen-0"));
    h.click("request-history-reopen-0");
    assert!(!h.has("request-history"));
    assert_eq!(h.rt.state.url.text, "https://a.test/ping");
    assert!(
        h.rt.state.reply().is_some(),
        "the stored response comes back"
    );
}
