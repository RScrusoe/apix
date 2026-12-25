//! Headless end-to-end tests: real keystrokes and clicks against the real view, with a fake transport.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
use crate::state::{FindSource, Outcome, State};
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
        wait_for(&mut h, |h| h.rt.state.sidebar.loaded);
        h.settle();
        h
    }

    /// Re-reads the workspace through the worker and waits until it lands.
    fn reload_workspace(&mut self) {
        self.rt
            .update(|s, tx| effects::dispatch(s, crate::state::Action::LoadWorkspace, tx));
        wait_for(self, |h| !h.rt.state.sidebar.loading);
        self.settle();
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            let jobs: Vec<Job> = std::mem::take(&mut *self.mailbox.lock().unwrap());
            for job in jobs {
                self.rt.update(|s, tx| job(s, tx));
            }
            self.rt.frame(1.0 / 60.0);
        }
        // A structural edit re-reads the workspace on a worker; its result must land before
        // the test looks at the tree again.
        let started = Instant::now();
        while self.rt.state.sidebar.loading {
            let jobs: Vec<Job> = std::mem::take(&mut *self.mailbox.lock().unwrap());
            for job in jobs {
                self.rt.update(|s, tx| job(s, tx));
            }
            self.rt.frame(1.0 / 60.0);
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "timed out waiting for the workspace read"
            );
            std::thread::sleep(Duration::from_millis(1));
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

    /// The accessible label of the element keyed `key`.
    fn label_of(&mut self, key: &str) -> String {
        self.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no element keyed {key}"))
            .label
            .unwrap_or_default()
    }

    fn any_text_contains(&mut self, needle: &str) -> bool {
        self.elements()
            .iter()
            .any(|e| e.text.as_deref().is_some_and(|t| t.contains(needle)))
    }

    /// The effective opacity of the element keyed `key`, ancestors included.
    fn opacity_of(&mut self, key: &str) -> Option<f32> {
        self.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .map(|e| e.opacity)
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
    assert!(h.has("empty-action-paste-curl"));
    assert!(h.has("empty-action-new-request"));
    assert!(h.has("empty-action-import"));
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
    assert!(h.has("timing-bar") && h.has("timing-ttfb"));
    assert!(
        h.any_text_contains("Ada Lovelace"),
        "body lines are rendered"
    );
}

#[test]
fn a_long_header_value_stays_inside_the_window() {
    let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
    let mut h = Harness::with_size(
        State::default(),
        Arc::new(fake.clone()),
        fake,
        (900.0, 560.0),
    );
    h.rt.state.draft.headers = vec![crate::request_editor::Field::new(
        "user-agent",
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36",
    )];
    h.rt.invalidate();
    h.settle();
    let remove = h
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("remove-header-0"))
        .expect("remove button");
    let [x, _, w, _] = remove.rect;
    assert!(
        x + w <= 1280.0 + 0.5,
        "remove button ends at {} outside the 1280 px window",
        x + w
    );
}

#[test]
fn row_action_buttons_stay_visible_when_focused() {
    let mut h = Harness::with_ok_reply();
    h.rt.state
        .draft
        .headers
        .push(crate::request_editor::Field::new("X-Test", "1"));
    h.rt.invalidate();
    h.settle();
    h.chord('l');
    for _ in 0..60 {
        if h.focused_key().as_deref() == Some("remove-header-0") {
            break;
        }
        h.press(Key::Tab, Mods::default());
    }
    assert_eq!(h.focused_key().as_deref(), Some("remove-header-0"));
    assert!(
        h.opacity_of("remove-header-0").unwrap() > 0.0,
        "the focused row action is painted, not hidden"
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
fn the_method_pill_shows_full_method_names() {
    let mut h = Harness::with_ok_reply();
    for (method, label) in [(Method::Patch, "PATCH"), (Method::Options, "OPTIONS")] {
        h.rt.state.method = method;
        h.rt.invalidate();
        h.settle();
        assert_eq!(h.text_of("method"), label);
    }
}

#[test]
fn the_method_pill_keeps_its_slot_for_every_method() {
    let mut h = Harness::with_ok_reply();
    for method in Method::COMMON {
        h.rt.state.method = method.clone();
        h.rt.invalidate();
        h.settle();
        assert_eq!(
            rect_of(&mut h, "method")[2],
            theme::url_bar::METHOD_WIDTH,
            "the pill grows for {method:?}"
        );
    }
}

#[test]
fn the_cancel_button_shows_its_keycaps_while_sending() {
    let mut h = Harness::new(FakeTransport::deferred());
    send_sample(&mut h);
    assert!(h.rt.state.is_sending());
    let send = h
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("send"))
        .expect("send button");
    let prefix = format!("{}/", send.path);
    let texts: Vec<String> = h
        .elements()
        .into_iter()
        .filter(|e| e.path.starts_with(&prefix))
        .filter_map(|e| e.text)
        .collect();
    for label in commands::chord_labels(commands::CommandId::Cancel) {
        assert!(
            texts.contains(&label),
            "the Cancel keycap {label:?} is missing from {texts:?}"
        );
    }
}

#[test]
fn a_disabled_send_keeps_its_accent_dimmed() {
    let mut h = Harness::new(FakeTransport::deferred());
    let send_fill = |h: &mut Harness| {
        h.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("send"))
            .expect("send button")
            .fill
    };
    let accent = h.rt.state.theme.accent;
    assert_eq!(send_fill(&mut h), accent.alpha(theme::alpha::DISABLED));

    h.rt.state.url = rune::TextEdit::new("https://api.test/users");
    h.rt.invalidate();
    for _ in 0..60 {
        h.rt.frame(1.0 / 60.0);
    }
    assert_eq!(send_fill(&mut h), accent);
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
    h.run_frames(90);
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
    assert_eq!(h.text_of("error-class"), "DNS error");
    assert_eq!(h.text_of("error-title"), "Could not find that host");
}

#[test]
fn retry_from_error_resends() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let counter = attempts.clone();
    let mut h = Harness::new(FakeTransport::immediate(move || {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            Err(SendError::Dns("nope.test".into()))
        } else {
            Ok(scenes::sample_reply())
        }
    }));
    send_sample(&mut h);
    assert!(h.has("error-panel"));
    h.click("error-retry");
    h.run_frames(30);
    assert!(!h.has("error-panel"), "the retry's reply replaces the card");
    assert!(h.has("status-row"));
    assert_eq!(h.fake.sent().len(), 2);
}

#[test]
fn empty_state_new_request_action_opens_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.click("empty-action-new-request");
    h.run_frames(30);
    assert!(h.rt.state.open.is_some(), "the new request is opened");
}

#[test]
fn the_palette_opens_filters_and_runs_a_command_on_enter() {
    let mut h = Harness::with_ok_reply();
    h.chord('k');
    assert!(h.has("palette"));
    h.type_text("next");
    assert_eq!(h.label_of("palette-row-0"), "Next method");
    assert!(
        !h.any_text_contains("Cancel request"),
        "non-matching commands are filtered out"
    );

    h.press(Key::Enter, Mods::default());
    assert!(!h.has("palette"), "running a command closes the palette");
    assert_eq!(h.rt.state.method, Method::Post);
}

#[test]
fn cmd_p_jumps_to_request() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.press(Key::Command('p'), cmd());
    assert!(h.has("palette"), "⌘P opens the palette");
    assert!(
        !h.any_text_contains("Send request"),
        "the requests scope lists no commands"
    );

    h.type_text("list");
    h.press(Key::Enter, Mods::default());
    assert!(!h.has("palette"), "running a request closes the palette");
    assert!(
        h.rt.state
            .open
            .as_ref()
            .is_some_and(|open| open.rel.ends_with("list.toml")),
        "the chosen request is open"
    );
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
    assert_eq!(h.text_of("response-find-count"), "1/2");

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
    assert_eq!(h.text_of("response-find-count"), "2/2");
    h.press(Key::Escape, Mods::default());
    assert!(!h.has("response-find-input"));
}

#[test]
fn copy_request_as_curl_lives_in_the_request_tab_row_even_with_no_response() {
    let mut h = Harness::with_ok_reply();
    let curls: Vec<_> = h
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref() == Some("copy-curl"))
        .collect();
    assert_eq!(curls.len(), 1, "exactly one copy-curl control");
    let curl = &curls[0];
    assert!(
        curl.path.contains("/request-tabs"),
        "it sits in the request tab row: {}",
        curl.path
    );
    assert!(
        !curl.path.contains("/response"),
        "it left the response area: {}",
        curl.path
    );
    let row = rect_of(&mut h, "request-tabs");
    assert!(
        curl.rect[1] >= row[1] && curl.rect[1] + curl.rect[3] <= row[1] + row[3],
        "inside the tab row: {:?} vs {:?}",
        curl.rect,
        row
    );
    let environment = rect_of(&mut h, "environment-select-trigger");
    assert!(
        curl.rect[0] + curl.rect[2] <= environment[0] + 1.0,
        "immediately left of the environment select: {:?} vs {:?}",
        curl.rect,
        environment
    );

    send_sample(&mut h);
    let after: Vec<_> = h
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref() == Some("copy-curl"))
        .collect();
    assert_eq!(after.len(), 1);
    assert!(
        after[0].path.contains("/request-tabs"),
        "a response does not duplicate it: {}",
        after[0].path
    );
}

#[test]
fn copy_body_command_copies() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    let body =
        h.rt.state
            .reply()
            .expect("a reply")
            .lines
            .text()
            .to_string();
    h.click("copy-body");
    let copied = h.clipboard.text().map(|text| text.to_string());
    assert_eq!(
        copied.as_deref(),
        Some(body.as_str()),
        "the copy action puts the body on the clipboard"
    );
}

#[test]
fn find_bar_shows_match_count() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.outcome = Some(Outcome::Done(Box::new(scenes::sample_reply())));
    h.rt.invalidate();
    h.settle();
    let rect_of = |h: &mut Harness, key: &str| {
        h.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no element keyed {key}"))
            .rect
    };
    let body_before = rect_of(&mut h, "body");
    h.chord('f');
    h.type_text("Ada");
    h.press(Key::Enter, Mods::default());
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.rt.state.find.results_query.as_deref() != Some("Ada") {
        assert!(Instant::now() < deadline, "response search did not finish");
        std::thread::sleep(Duration::from_millis(10));
        h.settle();
    }
    assert_eq!(h.text_of("response-find-count"), "1/2");
    let count = h
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("response-find-count"))
        .expect("the count");
    assert_eq!(
        count.role, "status",
        "the match count is announced as a status"
    );
    let body_after = rect_of(&mut h, "body");
    assert_eq!(
        body_before, body_after,
        "the floating find bar does not shift the body"
    );
    let [x, y, w, height] = rect_of(&mut h, "response-find");
    assert!(
        y >= body_after[1] && y + height <= body_after[1] + body_after[3],
        "the find bar sits inside the body: {x} {y} {w} {height} vs {body_after:?}"
    );
    assert!(
        x + w <= body_after[0] + body_after[2],
        "the find bar ends inside the body's right edge"
    );
}

#[test]
fn cheat_sheet_search_filters_rows() {
    let mut h = Harness::with_ok_reply();
    h.press(Key::Command('/'), cmd());
    assert!(h.has("cheat-row-Send"));

    h.click("cheat-search");
    h.type_text("tab");
    assert!(h.has("cheat-row-NewTab"));
    assert!(h.has("cheat-group-Tabs"));
    assert!(!h.has("cheat-row-Send"));
    assert!(!h.has("cheat-group-Request"));

    h.press(Key::Escape, Mods::default());
    assert!(!h.has("cheat-sheet"));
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
    assert!(h.rt.state.wrap);
    h.press(
        Key::Command('z'),
        Mods {
            alt: true,
            cmd: true,
            logo: true,
            ..Mods::default()
        },
    );
    assert!(!h.rt.state.wrap, "⌥⌘Z turns wrapping off");
    h.click("wrap-toggle");
    assert!(h.rt.state.wrap, "clicking the toggle turns it on again");
}

#[test]
fn wrap_toggle_changes_wrap_state() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    assert!(h.rt.state.wrap);
    h.click("wrap-toggle");
    assert!(!h.rt.state.wrap, "the icon toggles wrapping off");
    h.click("wrap-toggle");
    assert!(h.rt.state.wrap, "and back on");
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
fn format_body_pretty_prints_json() {
    let mut h = Harness::with_ok_reply();
    h.click("req-tab-body");
    h.click("body-mode-select");
    h.click("body-mode-menu-option-raw");
    h.rt.state.draft.body.raw = TextEdit::new(r#"{"a":1}"#);
    h.rt.state.draft.body.content_type = TextEdit::new("application/json");
    h.rt.invalidate();
    h.settle();
    h.press(Key::Command('f'), cmd_shift());
    assert_eq!(h.rt.state.draft.body.raw.text, "{\n  \"a\": 1\n}");
}

#[test]
fn typing_in_the_body_editor_bumps_the_revision_autosave_keys_on() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.click("Scratch/ping.toml");
    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.state.draft.body.mode = crate::request_editor::BodyMode::Raw;
    h.rt.invalidate();
    h.settle();
    h.click("body-raw-field");
    let before = h.rt.state.revision;
    h.type_text("{\"a\": 1}");
    assert!(
        h.rt.state.revision > before,
        "each edit bumps the revision the caches key on"
    );
    assert!(h.rt.state.autosave.is_some(), "the edit arms an autosave");
}

#[test]
fn enter_inserts_a_newline_in_the_raw_body_editor_and_cmd_enter_still_sends() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.url = TextEdit::new("https://example.test/items");
    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.state.draft.body.mode = crate::request_editor::BodyMode::Raw;
    h.rt.invalidate();
    h.settle();
    h.click("body-raw-field");
    assert!(
        h.rt.state.draft.body.raw.focused,
        "clicking the body editor focuses it"
    );
    h.type_text("{");
    h.press(Key::Enter, Mods::default());
    h.type_text("\"a\": 1");
    h.press(Key::Enter, Mods::default());
    h.type_text("}");
    let text = h.rt.state.draft.body.raw.text.clone();
    assert!(
        text.starts_with("{\n  \"a\": 1\n"),
        "Return inserts indented newlines instead of submitting: {text:?}"
    );
    assert_eq!(
        h.fake.sent().len(),
        0,
        "plain Return never sends the request"
    );
    h.press(
        Key::Enter,
        Mods {
            cmd: true,
            logo: true,
            ..Mods::default()
        },
    );
    assert_eq!(h.fake.sent().len(), 1, "cmd+enter still sends the request");
}

/// Opens the body tab with the raw editor focused and empty.
fn empty_raw_body_editor() -> Harness {
    let mut h = Harness::with_ok_reply();
    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.state.draft.body.mode = crate::request_editor::BodyMode::Raw;
    h.rt.invalidate();
    h.settle();
    h.click("body-raw-field");
    assert!(h.rt.state.draft.body.raw.focused, "the editor is focused");
    h
}

#[test]
fn enter_between_braces_in_the_body_editor_opens_an_indented_block() {
    let mut h = empty_raw_body_editor();
    h.type_text("{");
    h.press(Key::Enter, Mods::default());
    assert_eq!(h.rt.state.draft.body.raw.text, "{\n  \n}");
    assert_eq!(h.rt.state.draft.body.raw.range(), (4, 4));
}

#[test]
fn tab_indents_and_shift_tab_outdents_in_the_body_editor() {
    let mut h = empty_raw_body_editor();
    h.type_text("a");
    h.press(Key::Tab, Mods::default());
    assert_eq!(h.rt.state.draft.body.raw.text, "a  ");
    h.press(
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(h.rt.state.draft.body.raw.text, "a");
}

#[test]
fn escape_then_tab_leaves_the_body_editor() {
    let mut h = empty_raw_body_editor();
    h.press(Key::Escape, Mods::default());
    assert!(
        !h.rt.state.draft.body.raw.focused,
        "Escape releases the editor"
    );
    h.press(Key::Tab, Mods::default());
    assert!(
        !h.rt.state.draft.body.raw.focused,
        "Tab then moves focus instead of indenting"
    );
}

#[test]
fn brackets_and_quotes_auto_close_in_the_body_editor() {
    let mut h = empty_raw_body_editor();
    h.type_text("{");
    assert_eq!(h.rt.state.draft.body.raw.text, "{}");
    h.type_text("}");
    assert_eq!(
        h.rt.state.draft.body.raw.text, "{}",
        "typing the closer steps over the inserted one"
    );
    h.type_text("[\"");
    assert_eq!(h.rt.state.draft.body.raw.text, "{}[\"\"]");
}

#[test]
fn backspace_between_a_pair_deletes_both_in_the_body_editor() {
    let mut h = empty_raw_body_editor();
    h.type_text("(");
    h.press(Key::Backspace, Mods::default());
    assert_eq!(h.rt.state.draft.body.raw.text, "");
}

#[test]
fn multipart_file_row_shows_file_picker() {
    let mut h = Harness::with_ok_reply();
    h.click("req-tab-body");
    h.click("body-mode-select");
    h.click("body-mode-menu-option-multipart");
    h.click("add-part");
    assert!(h.has("part-value-0"));
    // The editor pane springs to its new height; click only once it has settled.
    h.run_frames(30);
    h.settle();
    h.click("part-kind-file-0");
    assert!(h.rt.state.draft.body.parts[0].file, "the click chose File");
    assert!(h.has("part-file-0"), "a file part shows the picker button");
    assert!(!h.has("part-value-0"), "and not the free-text field");
    let effects = crate::state::apply(&mut h.rt.state, crate::state::Action::ChoosePartFile(0));
    assert!(matches!(
        effects.as_slice(),
        [crate::state::Effect::ChoosePartFile(0)]
    ));
}

#[test]
fn graphql_editors_sit_side_by_side_when_the_pane_is_wide() {
    let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
    let mut h = Harness::with_size(
        State::default(),
        Arc::new(fake.clone()),
        fake,
        (1280.0, 820.0),
    );
    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.state.draft.body.mode = crate::request_editor::BodyMode::Graphql;
    h.rt.invalidate();
    h.settle();
    let query = rect_of(&mut h, "graphql-query-field");
    let variables = rect_of(&mut h, "graphql-variables-field");
    assert_eq!(query[1], variables[1], "the two editors share a row");
    assert!(
        variables[0] >= query[0] + query[2],
        "variables sit to the right of the query"
    );
}

#[test]
fn graphql_editors_stack_when_the_pane_is_narrow() {
    let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
    let mut h = Harness::with_size(
        State::default(),
        Arc::new(fake.clone()),
        fake,
        (700.0, 820.0),
    );
    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.state.draft.body.mode = crate::request_editor::BodyMode::Graphql;
    h.rt.invalidate();
    h.settle();
    let query = rect_of(&mut h, "graphql-query-field");
    let variables = rect_of(&mut h, "graphql-variables-field");
    assert_eq!(query[0], variables[0], "stacked editors share a column");
    assert!(
        variables[1] >= query[1] + query[3],
        "variables sit under the query"
    );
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
    assert!(h.has("wrap-toggle"));
    h.click("wrap-toggle");
    assert!(!h.rt.state.wrap);
}

#[test]
fn response_cookies_tab_shows_the_parsed_columns() {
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
    assert_eq!(h.text_of("cookie-path-0"), "/");
    // No Domain attribute: the cell says so instead of leaving a blank column.
    assert_eq!(h.text_of("cookie-domain-0"), "—");
    assert_eq!(h.text_of("cookie-name-1"), "theme");
}

#[test]
fn cookie_table_lists_domain_and_path() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    if let Some(Outcome::Done(reply)) = &mut h.rt.state.outcome {
        reply.response.headers.push((
            "Set-Cookie".into(),
            "session=abc123; Domain=example.com; Path=/api; Expires=Wed, 21 Oct 2026 07:28:00 GMT"
                .into(),
        ));
    }
    h.rt.invalidate();
    h.settle();
    h.click("tab-cookies");
    assert_eq!(h.text_of("cookie-domain-0"), "example.com");
    assert_eq!(h.text_of("cookie-path-0"), "/api");
    assert_eq!(
        h.text_of("cookie-expires-0"),
        "Wed, 21 Oct 2026 07:28:00 GMT"
    );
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
    h.rt.state.request_editor_height = Some(260.0);
    h.rt.invalidate();
    h.run_frames(90);
    let pane_before = rect_of(&mut h, "request-editor")[3];
    let (x, y) = h.rt.find("request-response-resize-grip").unwrap();
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x, y + 60.0);
    h.rt.pointer_up(x, y + 60.0);
    h.settle();
    h.run_frames(90);
    let pane_after = rect_of(&mut h, "request-editor")[3];
    assert!(
        (pane_after - pane_before - 60.0).abs() <= 4.0,
        "the pane follows the drag: {pane_before} -> {pane_after}"
    );
    let saved = crate::prefs::Preferences::load(&Paths::under(dir.path()).preferences_file());
    assert_eq!(
        saved.request_editor_height,
        h.rt.state.request_editor_height
    );
}

#[test]
fn dragging_the_request_response_divider_works_with_the_body_editor_focused() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.state.draft.body.mode = crate::request_editor::BodyMode::Raw;
    h.rt.state.draft.body.raw = TextEdit::new("{\n  \"a\": 1\n}");
    h.rt.invalidate();
    h.settle();
    h.click("body-raw-field");
    assert!(
        h.rt.state.draft.body.raw.focused,
        "clicking the body editor focuses it"
    );
    h.run_frames(90);
    let pane_before = rect_of(&mut h, "request-editor");
    let field_before = rect_of(&mut h, "body-raw-field");
    let (x, y) = h.rt.find("request-response-resize-grip").unwrap();
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x, y + 120.0);
    h.rt.pointer_up(x, y + 120.0);
    h.settle();
    h.run_frames(90);
    let pane_after = rect_of(&mut h, "request-editor");
    assert!(
        (pane_after[3] - pane_before[3] - 120.0).abs() <= 4.0,
        "the divider drag grows the request pane by ~120: {} -> {}",
        pane_before[3],
        pane_after[3]
    );
    let field = rect_of(&mut h, "body-raw-field");
    assert!(
        field[3] >= field_before[3] + 100.0,
        "the editor grows with the dragged pane: {} -> {}",
        field_before[3],
        field[3]
    );
    assert!(
        field[1] + field[3] <= pane_after[1] + pane_after[3] + 0.5,
        "the body editor is not clipped by its pane: field {:?} vs pane {:?}",
        field,
        pane_after
    );
}

#[test]
fn the_divider_drags_in_every_request_tab() {
    for tab in [
        crate::request_editor::Tab::Params,
        crate::request_editor::Tab::Headers,
        crate::request_editor::Tab::Auth,
        crate::request_editor::Tab::Body,
    ] {
        let mut h = Harness::with_ok_reply();
        h.rt.state.request_tab = tab;
        h.rt.state.request_editor_height = Some(260.0);
        h.rt.invalidate();
        h.run_frames(90);
        let before = rect_of(&mut h, "request-editor")[3];
        let (x, y) = h.rt.find("request-response-resize-grip").unwrap();
        h.rt.pointer_move(x, y);
        h.rt.pointer_down(x, y);
        h.rt.pointer_move(x, y + 60.0);
        h.rt.pointer_up(x, y + 60.0);
        h.settle();
        h.run_frames(90);
        let after = rect_of(&mut h, "request-editor")[3];
        assert!(
            (after - before - 60.0).abs() <= 4.0,
            "{tab:?}: the pane follows the drag: {before} -> {after}"
        );
    }
}

#[test]
fn a_long_body_scrolls_inside_the_editor_instead_of_overflowing_the_pane() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.state.draft.body.mode = crate::request_editor::BodyMode::Raw;
    h.rt.state.draft.body.raw =
        TextEdit::new((0..200).map(|i| format!("line {i}\n")).collect::<String>());
    h.rt.invalidate();
    h.run_frames(90);
    let pane = rect_of(&mut h, "request-editor");
    let field = rect_of(&mut h, "body-raw-field");
    assert!(
        field[1] + field[3] <= pane[1] + pane[3] + 0.5,
        "the editor fits its pane: field {field:?} vs pane {pane:?}"
    );
    assert!(
        field[3] < 200.0 * 17.5,
        "the field scrolls instead of growing to all 200 lines: {}",
        field[3]
    );
    let input = h
        .elements()
        .into_iter()
        .find(|e| e.path.contains("body-raw-field") && e.role == "textbox")
        .expect("the body text input");
    assert!(
        input.rect[3] > field[3],
        "the text is taller than the visible area so it scrolls: input {} vs field {}",
        input.rect[3],
        field[3]
    );
}

#[test]
fn folding_the_request_body_hides_lines_and_editing_opens_it_again() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.state.draft.body.mode = crate::request_editor::BodyMode::Raw;
    h.rt.state.draft.body.content_type = TextEdit::new("application/json");
    let body = "{\n  \"name\": \"Ada\",\n  \"tags\": [\n    \"math\",\n    \"code\"\n  ]\n}";
    h.rt.state.draft.body.raw = TextEdit::new(body);
    h.rt.invalidate();
    h.settle();

    h.click("body-fold-toggle");
    assert!(h.rt.state.draft.body.fold.open);
    assert!(
        h.has("body-fold-hint"),
        "the folded view says it is read-only"
    );
    assert!(!h.has("body-raw-field"), "the editable field gives way");

    h.click("request-fold-2");
    assert!(
        !h.any_text_contains("\"math\""),
        "the array's lines are hidden"
    );
    h.click("body-unfold-all");
    assert!(h.any_text_contains("\"math\""), "unfold all reopens them");
    h.click("body-fold-all");
    assert!(
        !h.any_text_contains("\"math\""),
        "fold all closes the outermost block"
    );

    h.chord('f');
    assert_eq!(
        h.rt.state.find.source,
        FindSource::Request,
        "⌘F in the folded view searches the request body"
    );
    h.press(Key::Escape, Mods::default());

    h.click("body-fold-toggle");
    assert!(!h.rt.state.draft.body.fold.open);
    assert!(h.has("body-raw-field"));
    assert_eq!(h.rt.state.draft.body.raw.text, body, "the text survived");

    h.click("body-raw-field");
    h.type_text(" ");
    h.click("body-fold-toggle");
    assert!(
        h.any_text_contains("\"math\""),
        "an edit reopens every block"
    );
}

#[test]
fn a_request_find_hit_inside_a_closed_block_unfolds_and_shows() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.state.draft.body.mode = crate::request_editor::BodyMode::Raw;
    h.rt.state.draft.body.content_type = TextEdit::new("application/json");
    h.rt.state.draft.body.raw = TextEdit::new(
        "{\n  \"name\": \"Ada\",\n  \"tags\": [\n    \"math\",\n    \"code\"\n  ]\n}",
    );
    h.rt.invalidate();
    h.settle();

    h.click("body-fold-toggle");
    h.click("request-fold-2");
    assert!(
        !h.any_text_contains("\"math\""),
        "the array's lines are hidden"
    );

    h.chord('f');
    h.type_text("math");
    h.press(Key::Enter, Mods::default());
    wait_for(&mut h, |h| {
        h.rt.state.find.results_query.as_deref() == Some("math")
            && h.rt.state.find.request_hits.len() == 1
    });
    assert!(
        h.any_text_contains("\"math\""),
        "the match's block reopens so the hit is visible"
    );
}

#[test]
fn cmd_f_searches_the_focused_body_and_switches_back_to_the_response() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.state.draft.body.mode = crate::request_editor::BodyMode::Raw;
    h.rt.state.draft.body.raw = TextEdit::new("{\n  \"first\": \"Ada\",\n  \"second\": \"Ada\"\n}");
    h.rt.state.outcome = Some(Outcome::Done(Box::new(scenes::sample_reply())));
    h.rt.invalidate();
    h.settle();

    h.click("body-raw-field");
    assert!(h.rt.state.draft.body.raw.focused);
    h.chord('f');
    assert_eq!(
        h.rt.state.find.source,
        FindSource::Request,
        "⌘F follows the body editor"
    );
    h.type_text("Ada");
    h.press(Key::Enter, Mods::default());
    wait_for(&mut h, |h| {
        h.rt.state.find.results_query.as_deref() == Some("Ada")
    });
    assert_eq!(h.rt.state.find.hits.len(), 2);
    assert_eq!(h.text_of("response-find-count"), "1/2");

    h.press(Key::Enter, Mods::default());
    let selected = h.rt.state.find.selected;
    let range = h.rt.state.find.request_hits[selected].clone();
    assert_eq!(
        (
            h.rt.state.draft.body.raw.anchor,
            h.rt.state.draft.body.raw.focus
        ),
        (range.start, range.end),
        "Enter selects the match in the body"
    );

    h.press(
        Key::Enter,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    let back = h.rt.state.find.selected;
    let range = h.rt.state.find.request_hits[back].clone();
    assert_eq!(
        (
            h.rt.state.draft.body.raw.anchor,
            h.rt.state.draft.body.raw.focus
        ),
        (range.start, range.end),
        "Shift-Enter steps back and selects that match"
    );
    assert_ne!(back, selected, "it moved");

    h.press(Key::Escape, Mods::default());
    h.click("body");
    h.chord('f');
    assert_eq!(
        h.rt.state.find.source,
        FindSource::Response,
        "with the response focused, ⌘F is the response's"
    );
    h.press(Key::Enter, Mods::default());
    wait_for(&mut h, |h| {
        h.rt.state.find.results_query.as_deref() == Some("Ada")
            && h.rt.state.find.source == FindSource::Response
    });
    assert_eq!(h.rt.state.find.hits.len(), 2);
}

#[test]
fn cmd_f_after_folding_the_request_and_clicking_the_response_searches_the_response() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.state.draft.body.mode = crate::request_editor::BodyMode::Raw;
    h.rt.state.draft.body.content_type = TextEdit::new("application/json");
    h.rt.state.draft.body.raw = TextEdit::new("{\n  \"name\": \"Ada\"\n}");
    h.rt.state.outcome = Some(Outcome::Done(Box::new(scenes::sample_reply())));
    h.rt.invalidate();
    h.settle();

    h.click("body-fold-toggle");
    h.click("body");
    h.chord('f');
    assert_eq!(
        h.rt.state.find.source,
        FindSource::Response,
        "⌘F follows the response, not the stale folded-request flag"
    );
}

#[test]
fn cmd_f_with_a_body_and_no_response_searches_the_request() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.state.draft.body.mode = crate::request_editor::BodyMode::Raw;
    h.rt.state.draft.body.content_type = TextEdit::new("application/json");
    h.rt.state.draft.body.raw = TextEdit::new("{\n  \"name\": \"Ada\"\n}");
    h.rt.invalidate();
    h.settle();

    h.chord('l');
    h.chord('f');
    assert_eq!(
        h.rt.state.find.source,
        FindSource::Request,
        "with no response, the body is the only thing to search"
    );
    h.type_text("Ada");
    h.press(Key::Enter, Mods::default());
    wait_for(&mut h, |h| h.rt.state.find.request_hits.len() == 1);
}

#[test]
fn request_editor_auto_height_hugs_content() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.draft.headers.clear();
    h.rt.invalidate();
    h.settle();
    let height = h
        .elements()
        .iter()
        .find(|e| e.key.as_deref() == Some("request-editor"))
        .expect("request editor")
        .rect[3];
    assert!(height <= 160.0, "request editor is {height} tall");
}

#[test]
fn response_keeps_min_height_in_short_windows() {
    let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
    let mut h = Harness::with_size(
        State::default(),
        Arc::new(fake.clone()),
        fake,
        (900.0, 620.0),
    );
    h.rt.state.request_editor_height = Some(theme::request_editor::MAX_HEIGHT);
    h.rt.invalidate();
    h.settle();
    let height = h
        .elements()
        .iter()
        .find(|e| e.key.as_deref() == Some("response"))
        .expect("response")
        .rect[3];
    assert!(
        height >= theme::response::MIN_HEIGHT,
        "response is {height} tall"
    );
}

#[test]
fn the_divider_drags_the_request_pane_past_the_old_fixed_cap() {
    let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
    let mut h = Harness::with_size(
        State::default(),
        Arc::new(fake.clone()),
        fake,
        (1280.0, 1200.0),
    );
    h.run_frames(90);
    let (x, y) = h.rt.find("request-response-resize-grip").unwrap();
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x, y + 2000.0);
    h.rt.pointer_up(x, y + 2000.0);
    h.settle();
    h.run_frames(90);
    let pane = rect_of(&mut h, "request-editor")[3];
    let response = rect_of(&mut h, "response")[3];
    assert!(
        pane > 520.0,
        "the pane no longer stops at the fixed cap: {pane}"
    );
    assert!(
        response >= theme::response::MIN_HEIGHT - 0.5,
        "the response keeps its minimum: {response}"
    );
}

#[test]
fn the_request_pane_stays_in_bounds_at_the_minimum_window() {
    let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
    let mut h = Harness::with_size(
        State::default(),
        Arc::new(fake.clone()),
        fake,
        (900.0, 560.0),
    );
    h.rt.state.request_editor_height = Some(theme::request_editor::MAX_HEIGHT);
    h.rt.invalidate();
    h.settle();
    let pane = rect_of(&mut h, "request-editor")[3];
    let response = rect_of(&mut h, "response")[3];
    let available = 560.0
        - theme::request_editor::TAB_STRIP_HEIGHT
        - theme::layout::TITLEBAR
        - theme::request_editor::HAIRLINE_HEIGHT
        - theme::request_editor::RESIZE_GRIP_HEIGHT
        - theme::response::MIN_HEIGHT;
    assert!(
        pane > 0.0 && pane <= available + 0.5,
        "the pane stays inside its window: {pane} <= {available}"
    );
    assert!(
        response >= theme::response::MIN_HEIGHT - 0.5,
        "the response keeps its minimum: {response}"
    );
}

#[test]
fn double_clicking_the_grip_restores_auto_height() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.request_editor_height = Some(320.0);
    h.rt.invalidate();
    h.run_frames(90);
    let (x, y) = h.rt.find("request-response-resize-grip").unwrap();
    for _ in 0..2 {
        h.rt.pointer_move(x, y);
        h.rt.pointer_down(x, y);
        h.rt.frame(1.0 / 120.0);
        h.rt.pointer_up(x, y);
    }
    h.settle();
    assert_eq!(h.rt.state.request_editor_height, None);
}

#[test]
fn tab_to_the_request_grip_and_arrows_resize_then_enter_resets() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.request_editor_height = Some(260.0);
    h.rt.invalidate();
    h.settle();
    let step = h.rt.state.theme.metrics.resize_step;
    tab_to(&mut h, "request-response-resize-grip");
    h.press(Key::Down, Mods::default());
    assert_eq!(h.rt.state.request_editor_height, Some(260.0 + step));
    h.press(Key::Up, Mods::default());
    assert_eq!(h.rt.state.request_editor_height, Some(260.0));
    h.press(Key::Enter, Mods::default());
    assert_eq!(h.rt.state.request_editor_height, None);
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
fn closing_a_dirty_unsaved_tab_asks_or_keeps_it() {
    let mut h = Harness::with_ok_reply();
    h.chord('t');
    h.type_text("https://two.test");
    assert_eq!(h.rt.state.tabs.len(), 2);
    h.chord('w');
    assert_eq!(h.rt.state.tabs.len(), 1, "the tab closes");
    assert_eq!(
        h.rt.state.closed_tabs.len(),
        1,
        "but its unsaved edits are kept"
    );
    assert!(h.has("notice-action"), "and the toast offers Undo");
    h.press(Key::Command('t'), cmd_shift());
    assert_eq!(h.rt.state.tabs.len(), 2);
    assert_eq!(h.rt.state.url.text, "https://two.test");
}

#[test]
fn closing_a_clean_tab_does_not_ask() {
    let mut h = Harness::with_ok_reply();
    h.chord('t');
    h.chord('w');
    assert_eq!(h.rt.state.tabs.len(), 1);
    assert!(
        h.rt.state.notice.is_none(),
        "nothing unsaved, nothing to ask"
    );
}

#[test]
fn the_active_open_request_tab_stands_out_from_the_inactive_ones() {
    let mut h = Harness::with_ok_reply();
    h.chord('t');
    h.run_frames(60);
    let elements = h.elements();
    let fill = |key: &str| {
        elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no element keyed {key}"))
            .fill
            .hex()
    };
    let inactive = fill("open-tab-0");
    let active = fill("open-tab-1");
    assert_ne!(active, inactive, "active and inactive tabs look different");
    assert!(
        inactive.ends_with("00"),
        "an inactive tab has no fill: {inactive}"
    );
    assert!(
        !active.ends_with("00"),
        "the active tab keeps a solid surface fill: {active}"
    );
}

#[test]
fn unnamed_tabs_are_titled_by_method_and_path() {
    let mut h = Harness::with_ok_reply();
    let requests = [
        (Method::Get, "https://api.test/v1/users"),
        (Method::Post, "https://api.test/v1/orders"),
        (Method::Delete, "https://api.test/graphql"),
    ];
    for (index, (method, url)) in requests.into_iter().enumerate() {
        if index > 0 {
            h.chord('t');
        }
        h.rt.state.method = method;
        h.rt.state.url = TextEdit::new(url);
        h.rt.invalidate();
        h.settle();
    }
    let mut labels = Vec::new();
    for index in 0..3 {
        let key = format!("open-tab-{index}");
        let label = h
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(&key))
            .and_then(|e| e.label)
            .unwrap_or_else(|| panic!("no label on {key}"));
        labels.push(label);
    }
    assert_eq!(labels, ["GET v1/users", "POST v1/orders", "DELETE graphql"]);
}

#[test]
fn tab_close_button_appears_on_hover() {
    let mut h = Harness::with_ok_reply();
    h.chord('t');
    h.run_frames(60);
    assert_eq!(
        h.opacity_of("open-tab-close-0"),
        Some(0.0),
        "an inactive tab hides its close button until hovered"
    );
    assert_eq!(
        h.opacity_of("open-tab-close-1"),
        Some(1.0),
        "the active tab"
    );
    let (x, y) = h.rt.find("open-tab-0").expect("first tab");
    h.rt.pointer_move(x + 4.0, y + 4.0);
    h.run_frames(60);
    assert_eq!(h.opacity_of("open-tab-close-0"), Some(1.0));
}

#[test]
fn the_unsaved_dot_never_moves_the_close_button_and_scratch_tabs_stay_clean() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    let warn = h.rt.state.theme.warn;
    let dot = |h: &mut Harness| {
        h.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("open-tab-dirty-0"))
            .map(|e| e.fill)
    };
    assert_ne!(dot(&mut h), Some(warn), "a clean tab's dot slot is empty");

    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.state.draft.body.mode = crate::request_editor::BodyMode::Raw;
    h.rt.invalidate();
    h.settle();
    h.click("body-raw-field");
    h.run_frames(10);
    let before = rect_of(&mut h, "open-tab-close-0");

    h.type_text("x");
    assert!(
        h.rt.state.draft.body.raw.text.contains('x'),
        "the edit landed in the body, url is {:?}",
        h.rt.state.url.text
    );
    assert_eq!(dot(&mut h), Some(warn), "a pending save shows the dot");
    let after = rect_of(&mut h, "open-tab-close-0");
    assert_eq!(
        (after[1], after[2], after[3]),
        (before[1], before[2], before[3]),
        "the close target keeps its size and line"
    );
    assert!(
        (after[0] - before[0]).abs() <= 0.5,
        "the reserved dot slot never moves the close button: {before:?} vs {after:?}"
    );

    h.rt.update(|s, _| crate::sidebar::flush_autosave(s));
    h.rt.invalidate();
    h.settle();
    assert_ne!(dot(&mut h), Some(warn), "saved, so the dot is empty");
    let saved = rect_of(&mut h, "open-tab-close-0");
    assert!(
        (saved[0] - before[0]).abs() <= 0.5 && saved[1..] == before[1..],
        "saving does not move the close button either: {before:?} vs {saved:?}"
    );

    h.chord('t');
    h.type_text("example.com");
    let scratch_dot = h
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("open-tab-dirty-1"))
        .map(|e| e.fill);
    assert_ne!(
        scratch_dot,
        Some(warn),
        "a scratch tab has content, not unsaved changes"
    );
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
fn duplicating_a_tab_copies_it_and_keeps_its_saved_state() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.chord('l');
    h.type_text("https://api.test/orders");
    h.chord('d');
    assert_eq!(h.rt.state.tabs.len(), 2);
    assert_eq!(h.rt.state.url.text, "https://api.test/orders");
    assert!(
        h.rt.state.open.is_none(),
        "an unsaved tab duplicates as unsaved"
    );
    h.chord('s');
    let first = {
        let open = h.rt.state.open.as_ref().expect("saved");
        (open.collection.clone(), open.rel.clone())
    };
    h.chord('d');
    assert_eq!(h.rt.state.tabs.len(), 3);
    let second = {
        let open = h.rt.state.open.as_ref().expect("saved copy");
        (open.collection.clone(), open.rel.clone())
    };
    assert_eq!(first.0, second.0);
    assert_ne!(first.1, second.1, "the saved copy is its own request file");
}

#[test]
fn dragging_a_request_shows_the_insertion_line_and_reorders_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.rt.state.sidebar.tree.set_expanded("Scratch", true);
    h.rt.state.sidebar.tree.set_expanded("Scratch/users", true);
    h.rt.invalidate();
    h.settle();
    let source = "Scratch/users/list.toml";
    let target = "Scratch/ping.toml";
    let index_of = |h: &Harness, id: &str| {
        (0..h.rt.state.sidebar.tree.visible_len())
            .find(|index| h.rt.state.sidebar.tree.visible_id(*index) == Some(id))
            .unwrap_or_else(|| panic!("{id} is not visible"))
    };
    let (from, to) = (index_of(&h, source), index_of(&h, target));
    let row_height = h.rt.state.theme.metrics.sidebar_row_height;
    let (x, y) = h.rt.find(source).unwrap();
    let end_y = y + (to as f32 - from as f32 - 0.4) * row_height;
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x, end_y);
    h.settle();
    assert!(
        h.has("sidebar-drop-indicator"),
        "an insertion line shows where the request will land"
    );
    h.rt.pointer_up(x, end_y);
    h.settle();
    assert!(!h.has("sidebar-drop-indicator"), "the line clears on drop");
    let root = Paths::under(dir.path()).collection_dir("Scratch");
    let loaded = apix_store::load_collection(&root).unwrap();
    let ordered: Vec<_> = loaded
        .paths
        .iter()
        .map(|path| path.rel_path.to_string_lossy().into_owned())
        .collect();
    let ping = ordered.iter().position(|p| p == "ping.toml").unwrap();
    let list = ordered.iter().position(|p| p == "list.toml").unwrap();
    assert!(list < ping, "list moved above ping: {ordered:?}");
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

fn a11y_node<'a>(node: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    if node["key"] == key {
        return Some(node);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|child| a11y_node(child, key))
}

fn a11y_states(node: &serde_json::Value) -> Vec<&str> {
    node["states"]
        .as_array()
        .map(|states| states.iter().filter_map(|state| state.as_str()).collect())
        .unwrap_or_default()
}

/// Checks every tablist in the tree: each direct child must be a tab, never a toggle or an
/// action. Returns how many tablists it saw.
fn assert_tablist_children_are_tabs(node: &serde_json::Value) -> usize {
    let mut seen = 0;
    if node["role"] == "tab-list" {
        seen += 1;
        let children = node["children"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        for child in children {
            assert_eq!(
                child["role"], "tab",
                "a tablist holds only tabs, found {child}"
            );
        }
    }
    for child in node["children"].as_array().into_iter().flatten() {
        seen += assert_tablist_children_are_tabs(child);
    }
    seen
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
fn sidebar_drag_scene_snapshot() {
    assert_snapshot("sidebar-drag", scenes::sidebar_drag);
}

#[test]
fn body_folded_scene_snapshot() {
    assert_snapshot("body-folded", scenes::body_folded);
}

#[test]
fn request_body_folded_scene_snapshot() {
    assert_snapshot("request-body-folded", scenes::request_body_folded);
}

#[test]
fn body_long_scene_snapshot() {
    assert_snapshot("body-long", scenes::body_long);
}

#[test]
fn fold_arrows_share_one_x_in_a_long_document() {
    let mut h = Harness::with_ok_reply();
    scenes::body_long(&mut h.rt.state);
    h.rt.invalidate();
    h.settle();
    let xs: Vec<f32> = h
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("fold-")))
        .map(|e| e.rect[0])
        .collect();
    assert!(
        xs.len() > 5,
        "many fold arrows are mounted, got {}",
        xs.len()
    );
    let first = xs[0];
    assert!(
        xs.iter().all(|x| (*x - first).abs() < 0.5),
        "every fold arrow shares one x: {xs:?}"
    );
}

#[test]
fn fold_all_and_unfold_all_commands_collapse_the_body() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    assert!(h.has("l2"));
    h.press(
        Key::Command('z'),
        Mods {
            alt: true,
            shift: true,
            ..Mods::default()
        },
    );
    assert!(h.has("fold-0"), "the outermost block is closed");
    assert!(!h.has("l2"), "lines inside the closed block are hidden");
    h.press(
        Key::Command('u'),
        Mods {
            alt: true,
            shift: true,
            ..Mods::default()
        },
    );
    assert!(h.has("l2"), "unfold all brings every line back");
}

#[test]
fn the_body_text_is_selectable_and_copies() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    let (x, y) = h.rt.find("l1").expect("first body row");
    let (to_x, to_y) = h.rt.find("l3").expect("third body row");
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(to_x, to_y);
    h.rt.pointer_up(to_x, to_y);
    h.settle();
    h.press(
        Key::Command('c'),
        Mods {
            cmd: true,
            logo: true,
            ..Mods::default()
        },
    );
    let copied = h
        .clipboard
        .content()
        .map(|content| content.text().to_string());
    assert!(
        copied.is_some_and(|text| !text.trim().is_empty()),
        "dragging over the body selects it and Cmd+C copies it"
    );
}

#[test]
fn folding_a_block_hides_its_lines_and_clicking_the_chevron_restores_them() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    assert!(h.any_text_contains("\"id\": 1042"));
    h.click("fold-1");
    assert!(!h.any_text_contains("\"id\": 1042"), "the block is hidden");
    assert!(
        h.any_text_contains("… ],"),
        "the collapsed line shows its tail"
    );
    h.click("fold-1");
    assert!(h.any_text_contains("\"id\": 1042"), "the block is back");
}

#[test]
fn request_tabs_scene_snapshot() {
    assert_snapshot("request-tabs", scenes::request_tabs);
}

#[test]
fn tabs_many_scene_snapshot() {
    assert_snapshot("tabs-many", scenes::tabs_many);
}

#[test]
fn ai_panel_scene_snapshot() {
    assert_snapshot("ai-panel", scenes::ai_panel);
}

#[test]
fn ai_panel_with_toast_scene_snapshot() {
    assert_snapshot("ai-panel-with-toast", scenes::ai_panel_with_toast);
}

#[test]
fn ai_model_menu_scene_snapshot() {
    assert_snapshot("ai-model-menu", scenes::ai_model_menu);
}

#[test]
fn ai_tool_open_scene_snapshot() {
    assert_snapshot("ai-tool-open", scenes::ai_tool_open);
}

#[test]
fn tool_json_is_a_disclosure_and_masks_secrets() {
    let mut h = Harness::with_ok_reply();
    h.chord('j');
    h.rt.state.ai.apply_event(apix_ai::Event::ToolUse {
        id: "t1".into(),
        name: "get_request".into(),
        input: serde_json::json!({ "name": "List users" }),
    });
    h.rt.state.ai.apply_event(apix_ai::Event::ToolResult {
        tool_use_id: "t1".into(),
        is_error: false,
        text: "{\"headers\":[{\"name\":\"Authorization\",\"value\":\"Bearer secret-token-123\"}]}"
            .into(),
    });
    h.rt.invalidate();
    h.settle();

    assert!(h.any_text_contains("Tool: get_request"));
    assert!(!h.has("ai-tool-0-json"), "the raw JSON starts collapsed");
    assert!(!h.any_text_contains("secret-token-123"));

    h.click("ai-tool-0-title");
    assert!(h.has("ai-tool-0-json"), "pressing the title expands it");
    assert!(!h.any_text_contains("secret-token-123"));
    assert!(h.any_text_contains("••••"));

    h.click("ai-tool-0-title");
    assert!(!h.has("ai-tool-0-json"), "pressing again collapses it");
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
fn body_cap_input_shows_current_value() {
    let mut h = Harness::with_ok_reply();
    h.chord(',');
    assert_eq!(h.text_of("max-response-input"), "32");

    h.click("max-response-more");
    assert_eq!(h.rt.state.prefs.max_response_mb, 33);
    assert_eq!(
        h.text_of("max-response-input"),
        "33",
        "the stepper keeps the field in step"
    );
    h.click("max-response-less");
    assert_eq!(h.text_of("max-response-input"), "32");
}

#[test]
fn tls_verify_toggle_persists() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
    // Tall enough that the TLS switch is not below the preferences fold.
    let mut h = Harness::with_size(
        State::with_paths(Paths::under(dir.path())),
        Arc::new(fake.clone()),
        fake,
        (1280.0, 1400.0),
    );
    h.chord(',');
    assert!(h.rt.state.prefs.verify_tls);
    h.click("verify-tls-toggle");
    assert!(
        !h.rt.state.prefs.verify_tls,
        "the switch flips the preference"
    );

    let saved = crate::prefs::Preferences::load(&Paths::under(dir.path()).preferences_file());
    assert!(!saved.verify_tls, "and it is written to disk");
}

#[test]
fn the_preferences_toggle_disables_ai() {
    // Tall enough that the AI section is not below the preferences fold.
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
    let mut h = Harness::with_size(
        State::with_paths(Paths::under(dir.path())),
        Arc::new(fake.clone()),
        fake,
        (1280.0, 1400.0),
    );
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
fn new_chat_clears_the_transcript() {
    let mut h = Harness::with_ok_reply();
    h.chord('j');
    h.rt.state.ai.push_user("hello");
    h.rt.state.ai.session_id = Some("ses-1".into());
    h.rt.state.ai.tool_open = Some("t1".into());
    h.rt.state.ai.error = Some("boom".into());
    h.rt.state.ai.status = Some(crate::ai::AiStatus::Thinking);
    h.rt.invalidate();
    h.settle();
    assert!(!h.has("ai-empty"));

    h.click("ai-new-chat");
    assert!(h.rt.state.ai.messages.is_empty());
    assert!(h.rt.state.ai.session_id.is_none());
    assert!(h.rt.state.ai.tool_open.is_none());
    assert!(h.rt.state.ai.error.is_none());
    assert!(h.has("ai-empty"), "the empty state comes back");
}

#[test]
fn a_starter_chip_fills_the_composer() {
    let mut h = Harness::with_ok_reply();
    h.chord('j');
    h.click("ai-starter-0");
    assert_eq!(h.rt.state.ai.input.text, "Find a request");
    assert!(h.rt.state.ai.input.focused);
}

fn rect_of(h: &mut Harness, key: &str) -> [f32; 4] {
    h.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no element keyed {key}"))
        .rect
}

/// Renders the harness's last frame offscreen (scale 1) and returns sRGB RGBA pixels.
fn render_pixels(h: &mut Harness, width: u32, height: u32) -> Vec<u8> {
    use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
    h.run_frames(2);
    let gpu = Gpu::headless();
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let target = Offscreen::new(&gpu.device, width, height);
    renderer.prepare(
        &gpu.device,
        &gpu.queue,
        &mut h.rt.text.atlas,
        &h.rt.instances,
        (width, height),
    );
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    renderer.draw(&mut encoder, &target.view, [0.0; 4]);
    target.copy(&mut encoder);
    renderer.submit(&gpu.queue, encoder);
    target.read(&gpu.device)
}

/// Pixels in the band just outside `rect` that match `color`, i.e. a painted focus ring.
fn ring_pixels(
    pixels: &[u8],
    width: u32,
    height: u32,
    rect: [f32; 4],
    color: rune::Color,
) -> usize {
    let hex = color.hex();
    let channel = |i: usize| u8::from_str_radix(&hex[1 + i * 2..3 + i * 2], 16).unwrap();
    let want = [channel(0), channel(1), channel(2)];
    let x0 = (rect[0] - 3.0).max(0.0) as u32;
    let y0 = (rect[1] - 3.0).max(0.0) as u32;
    let x1 = ((rect[0] + rect[2] + 3.0).max(0.0) as u32).min(width);
    let y1 = ((rect[1] + rect[3] + 3.0).max(0.0) as u32).min(height);
    let mut count = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let at = ((y * width + x) * 4) as usize;
            if pixels[at..at + 3]
                .iter()
                .zip(want)
                .all(|(&a, b)| a.abs_diff(b) <= 8)
            {
                count += 1;
            }
        }
    }
    count
}

fn focus_by_tab(h: &mut Harness, key: &str) {
    h.chord('l');
    tab_to(h, key);
}

/// Tabs from wherever focus is until `key` holds it, wrapping around the window's order.
fn tab_to(h: &mut Harness, key: &str) {
    for _ in 0..600 {
        if h.focused_key().as_deref() == Some(key) {
            return;
        }
        h.press(Key::Tab, Mods::default());
    }
    panic!("Tab never reached {key}");
}

#[test]
fn focus_rings_are_painted_on_add_row_and_api_key_location() {
    let mut h = Harness::with_ok_reply();
    focus_by_tab(&mut h, "add-header");
    let ring = h.rt.state.theme.focus_ring;
    let rect = rect_of(&mut h, "add-header");
    let pixels = render_pixels(&mut h, 1280, 820);
    assert!(
        ring_pixels(&pixels, 1280, 820, rect, ring) > 0,
        "the add-header row draws a focus ring"
    );

    h.rt.state.request_tab = crate::request_editor::Tab::Auth;
    h.rt.state.draft.auth.kind = crate::request_editor::AuthKind::ApiKey;
    h.rt.invalidate();
    h.settle();
    focus_by_tab(&mut h, "auth-location");
    let rect = rect_of(&mut h, "auth-location");
    let pixels = render_pixels(&mut h, 1280, 820);
    assert!(
        ring_pixels(&pixels, 1280, 820, rect, ring) > 0,
        "the API key location toggle draws a focus ring"
    );
}

#[test]
fn ai_panel_never_crushes_the_url_field() {
    for (viewport, min_url) in [((1280.0, 820.0), 300.0), ((900.0, 620.0), 250.0)] {
        let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
        let mut h = Harness::with_size(State::default(), Arc::new(fake.clone()), fake, viewport);
        h.rt.state.ai.open = true;
        h.rt.invalidate();
        h.settle();

        let [_, _, panel_width, _] = rect_of(&mut h, "ai-panel");
        assert!(
            panel_width <= theme::ai::PANEL_MAX_WIDTH,
            "the AI panel is {panel_width} wide at {viewport:?}"
        );
        let [_, _, url_width, _] = rect_of(&mut h, "url-field");
        assert!(
            url_width >= min_url,
            "the URL field is {url_width} wide at {viewport:?}"
        );
        let [_, _, main_width, _] = rect_of(&mut h, "main");
        assert!(
            main_width >= theme::layout::MAIN_MIN_WIDTH - 0.5,
            "the main column is {main_width} wide at {viewport:?}"
        );
        if viewport.0 <= 900.0 {
            assert!(
                !h.has("sidebar"),
                "a narrow window drops the sidebar for the AI panel"
            );
        } else {
            assert!(h.has("sidebar"), "a wide window keeps the sidebar");
        }
    }
}

#[test]
fn ai_panel_width_clamps_on_window_resize() {
    let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
    let mut h = Harness::with_size(
        State::default(),
        Arc::new(fake.clone()),
        fake,
        (1280.0, 820.0),
    );
    h.rt.state.ai.open = true;
    h.rt.state.ai.width = theme::ai::PANEL_MAX_WIDTH;
    h.rt.invalidate();
    h.settle();
    let wide = rect_of(&mut h, "ai-panel")[2];
    let wide_expected = 1280.0 - h.rt.state.sidebar.pane.width() - theme::layout::MAIN_MIN_WIDTH;
    assert!(
        (wide - wide_expected).abs() < 0.5,
        "the panel is {wide} at 1280, expected {wide_expected}"
    );

    h.rt.viewport = (900.0, 620.0);
    h.rt.invalidate();
    h.run_frames(60);
    h.settle();
    let narrow = rect_of(&mut h, "ai-panel")[2];
    assert!((narrow - 340.0).abs() < 0.5, "the panel is {narrow} at 900");
    assert!(
        !h.has("sidebar"),
        "the sidebar gives way at 900 without changing its preference"
    );
    assert!(h.rt.state.sidebar.pane.is_open(), "the preference is kept");
    assert_eq!(h.rt.state.ai.width, theme::ai::PANEL_MAX_WIDTH);

    h.rt.viewport = (1280.0, 820.0);
    h.rt.invalidate();
    h.run_frames(60);
    h.settle();
    assert_eq!(
        rect_of(&mut h, "ai-panel")[2],
        wide,
        "resizing back restores"
    );
    assert!(h.has("sidebar"), "the sidebar comes back by itself");
}

#[test]
fn tab_to_the_ai_grip_and_arrows_resize_then_enter_resets() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.ai.open = true;
    h.rt.invalidate();
    h.settle();
    let before = h.rt.state.ai.width;
    let step = h.rt.state.theme.metrics.resize_step;
    tab_to(&mut h, "ai-grip");
    h.press(Key::Left, Mods::default());
    assert_eq!(h.rt.state.ai.width, before + step, "Left widens the panel");
    h.press(Key::Right, Mods::default());
    assert_eq!(h.rt.state.ai.width, before);
    h.press(Key::Enter, Mods::default());
    assert_eq!(h.rt.state.ai.width, theme::ai::PANEL_WIDTH);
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
fn sending_with_previous_scene_snapshot() {
    assert_snapshot("sending-with-previous", scenes::sending_with_previous);
}

#[test]
fn response_cookies_scene_snapshot() {
    assert_snapshot("response-cookies", scenes::response_cookies);
}

#[test]
fn response_headers_scene_snapshot() {
    assert_snapshot("response-headers", scenes::response_headers);
}

#[test]
fn response_cookies_menu_scene_snapshot() {
    assert_snapshot("response-cookies-menu", scenes::response_cookies_menu);
}

#[test]
fn response_find_scene_snapshot() {
    assert_snapshot("response-find", scenes::response_find);
}

#[test]
fn truncated_response_scene_snapshot() {
    assert_snapshot("truncated-response", scenes::truncated_response);
}

#[test]
fn hovering_the_truncated_badge_explains_the_cap() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    if let Some(Outcome::Done(reply)) = &mut h.rt.state.outcome {
        reply.response.body_truncated = true;
    }
    h.rt.invalidate();
    h.settle();
    assert!(!h.has("truncated-card"));
    let (x, y) = h.rt.find("truncated-badge").expect("the warning badge");
    h.rt.pointer_move(x + 4.0, y + 2.0);
    h.run_frames(30);
    assert!(h.has("truncated-card"), "hovering the badge opens the card");
    assert!(h.any_text_contains("Raise the cap (⌘,)"));
    h.rt.pointer_move(0.0, 0.0);
    h.run_frames(30);
    assert!(!h.has("truncated-card"), "leaving the badge closes it");
}

#[test]
fn timing_hover_scene_snapshot() {
    assert_snapshot("timing-hover", scenes::timing_hover);
}

#[test]
fn timing_breakdown_shows_on_hover() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    assert!(!h.has("timing-breakdown"));
    let (x, y) = h.rt.find("timing-bar").expect("the inline timing bar");
    h.rt.pointer_move(x + 4.0, y + 2.0);
    h.run_frames(30);
    assert!(
        h.has("timing-breakdown"),
        "hovering the bar opens the breakdown"
    );
    for phase in ["dns", "connect", "tls", "ttfb", "download"] {
        assert!(h.has(&format!("timing-phase-{phase}")), "missing {phase}");
    }
    h.rt.pointer_move(0.0, 0.0);
    h.run_frames(30);
    assert!(!h.has("timing-breakdown"), "leaving the bar closes it");
}

#[test]
fn tab_to_the_timing_bar_and_space_toggles_the_breakdown() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    assert!(!h.has("timing-breakdown"));
    tab_to(&mut h, "timing-bar");
    h.press(Key::Text(" ".into()), Mods::default());
    assert!(
        h.has("timing-breakdown"),
        "Space on the focused bar opens the breakdown without a pointer"
    );
    h.press(Key::Text(" ".into()), Mods::default());
    assert!(!h.has("timing-breakdown"), "Space again closes it");
}

#[test]
fn tab_to_the_truncated_badge_and_space_or_enter_toggles_the_card() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    if let Some(Outcome::Done(reply)) = &mut h.rt.state.outcome {
        reply.response.body_truncated = true;
    }
    h.rt.invalidate();
    h.settle();
    assert!(!h.has("truncated-card"));
    tab_to(&mut h, "truncated-badge");
    h.press(Key::Text(" ".into()), Mods::default());
    assert!(h.has("truncated-card"), "Space opens the explanation");
    h.press(Key::Enter, Mods::default());
    assert!(!h.has("truncated-card"), "Enter closes it again");
    h.press(Key::Enter, Mods::default());
    assert!(h.has("truncated-card"), "Enter reopens it");
}

#[test]
fn pinned_disclosures_close_on_escape_and_reset_when_the_reply_changes() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    if let Some(Outcome::Done(reply)) = &mut h.rt.state.outcome {
        reply.response.body_truncated = true;
    }
    h.rt.invalidate();
    h.settle();

    tab_to(&mut h, "truncated-badge");
    h.press(Key::Text(" ".into()), Mods::default());
    assert!(h.has("truncated-card"));
    h.press(Key::Escape, Mods::default());
    assert!(!h.has("truncated-card"), "Escape closes a pinned card");

    h.press(Key::Enter, Mods::default());
    assert!(h.has("truncated-card"), "Enter pins it again");
    h.rt.update(|s, tx| {
        s.history.push(
            crate::history::Entry::new(99, scenes::sample_reply(), false),
            5,
        );
        effects::dispatch(s, crate::state::Action::HistorySelect(0), tx);
    });
    h.settle();
    assert!(
        !h.has("truncated-card"),
        "a non-truncated reply drops the stale card"
    );

    tab_to(&mut h, "timing-bar");
    h.press(Key::Text(" ".into()), Mods::default());
    assert!(h.has("timing-breakdown"));
    h.press(Key::Escape, Mods::default());
    assert!(
        !h.has("timing-breakdown"),
        "Escape closes the pinned timing card"
    );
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

fn press_send(h: &mut Harness) {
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
fn resend_keeps_previous_response_visible_until_reply() {
    let mut h = Harness::new(FakeTransport::deferred());
    send_sample(&mut h);
    assert!(h.has("sending"), "a first send keeps the waiting state");
    assert!(!h.has("stale-response"));
    h.fake.complete(Ok(scenes::sample_reply()));
    h.settle();
    assert!(h.any_text_contains("\"id\": 1042"));

    press_send(&mut h);
    assert!(h.rt.state.is_sending());
    assert!(h.has("sending-status"));
    assert!(h.has("stale-response"));
    assert!(
        h.any_text_contains("\"id\": 1042"),
        "the previous body stays in the tree while sending"
    );
    let stale = h.opacity_of("body").expect("a body is shown");
    assert!(stale < 1.0, "the previous body is dimmed, got {stale}");

    h.fake
        .complete(Ok(scenes::reply_with_body("{\"second\": true}")));
    h.settle();
    h.run_frames(90);
    assert!(!h.has("sending-status"));
    assert!(!h.has("stale-response"));
    assert!(
        h.any_text_contains("\"second\": true"),
        "the new reply is shown"
    );
    assert!(
        !h.any_text_contains("\"id\": 1042"),
        "the old reply is replaced"
    );
    assert_eq!(h.opacity_of("body"), Some(1.0));
}

#[test]
fn cancelling_a_resend_restores_the_previous_response() {
    let mut h = Harness::new(FakeTransport::deferred());
    send_sample(&mut h);
    h.fake.complete(Ok(scenes::sample_reply()));
    h.settle();

    press_send(&mut h);
    assert!(h.opacity_of("body").is_some_and(|o| o < 1.0));
    h.press(Key::Escape, Mods::default());
    h.run_frames(90);
    assert!(!h.rt.state.is_sending());
    assert_eq!(h.fake.cancel_count(), 1);
    assert!(
        !h.has("error-panel"),
        "the restored reply replaces the cancelled card"
    );
    assert!(h.any_text_contains("\"id\": 1042"));
    assert_eq!(h.opacity_of("body"), Some(1.0));
}

#[test]
fn a_failed_resend_keeps_the_previous_response_collapsed() {
    let mut h = Harness::new(FakeTransport::deferred());
    send_sample(&mut h);
    h.fake.complete(Ok(scenes::sample_reply()));
    h.settle();

    press_send(&mut h);
    h.fake.complete(Err(SendError::Dns("nope.test".into())));
    h.settle();
    assert!(h.has("error-panel"));
    assert!(h.has("previous-response-toggle"));
    assert!(!h.has("previous-response"), "collapsed at first");
    assert!(!h.any_text_contains("\"id\": 1042"));

    h.click("previous-response-toggle");
    assert!(h.has("previous-response"));
    assert!(h.any_text_contains("\"id\": 1042"));
    h.run_frames(90);

    h.click("previous-response-toggle");
    assert!(!h.rt.state.previous_open);
    assert!(!h.has("previous-response"));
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
    assert!(h.has("timing-bar"));
    assert!(h.has("timing-ttfb") && h.has("timing-download"));
    assert!(!h.has("timing-tls"), "plain http has no tls phase");
    let (x, y) = h.rt.find("timing-bar").expect("the inline timing bar");
    h.rt.pointer_move(x + 4.0, y + 2.0);
    h.run_frames(30);
    assert!(
        h.has("timing-phase-connect"),
        "a fresh connection is timed, not marked reused"
    );
    assert!(!h.has("timing-phase-tls"), "plain http has no tls phase");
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
    let [toggle_x, toggle_y, toggle_w, toggle_h] = rect_of("sidebar-toggle");
    assert!(
        toggle_x >= 76.0,
        "the sidebar toggle starts at {toggle_x}, inside the traffic lights"
    );
    let [tab_x, ..] = rect_of("open-tab-0");
    assert!(
        tab_x >= toggle_x + toggle_w,
        "the first tab starts after the toggle: {tab_x} vs {}",
        toggle_x + toggle_w
    );
    let [strip_x, strip_y, strip_w, strip_h] = rect_of("open-tabs");
    for (key, rect) in [
        ("sidebar-toggle", [toggle_x, toggle_y, toggle_w, toggle_h]),
        ("ai-toggle", rect_of("ai-toggle")),
    ] {
        let [x, y, w, h] = rect;
        assert!(
            x >= strip_x
                && x + w <= strip_x + strip_w
                && y >= strip_y
                && y + h <= strip_y + strip_h,
            "{key} {rect:?} sits in the tab strip {strip:?}",
            strip = [strip_x, strip_y, strip_w, strip_h]
        );
    }
    let ai = rect_of("ai-toggle");
    assert!(
        ai[0] + ai[2] <= 1280.0 - theme::Theme::dark().spacing.large + 0.5,
        "the AI toggle ends the strip: {:?}",
        ai
    );
    for key in ["sidebar-toggle", "ai-toggle"] {
        assert!(
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .is_some_and(|e| e.path.contains("/open-tabs")),
            "{key} lives in the tab strip, not the URL row"
        );
    }
    // The lights (about 14 pt tall) are centred in the titlebar band; the URL bar sits below
    // the tab strip, so its controls only need to clear them vertically.
    let lights_bottom = theme::layout::TITLEBAR / 2.0 + 7.0;
    let [_, method_y, ..] = rect_of("method");
    assert!(
        method_y >= lights_bottom,
        "method pill top {method_y} overlaps the traffic lights (bottom {lights_bottom})"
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

/// Asserts every `key` sits on the titlebar centre line, and that a request tab's inner
/// content (method, title, close) is centred inside its chip.
fn assert_on_the_titlebar_line(h: &mut Harness, keys: &[&str]) {
    let centre = theme::layout::TITLEBAR_CENTER_Y;
    let elements = h.elements();
    let rect_of = |key: &str| {
        elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no element keyed {key}"))
            .rect
    };
    for key in keys {
        let [_, y, _, height] = rect_of(key);
        let line = y + height / 2.0;
        assert!(
            (line - centre).abs() <= 0.5,
            "{key} is centred at {line}, off the titlebar line {centre}"
        );
    }
    for key in keys.iter().filter(|key| key.starts_with("open-tab-")) {
        let [_, chip_y, _, chip_height] = rect_of(key);
        assert!(
            chip_y >= 4.0,
            "{key} starts at {chip_y}, touching the window top"
        );
        let chip_line = chip_y + chip_height / 2.0;
        let prefix = format!("{key}/");
        for inner in elements
            .iter()
            .filter(|e| e.path.starts_with(&prefix) && e.opacity > 0.0 && e.rect[3] > 0.0)
        {
            let line = inner.rect[1] + inner.rect[3] / 2.0;
            assert!(
                (line - chip_line).abs() <= 0.5,
                "{} inside {key} is centred at {line}, off the chip's {chip_line}",
                inner.key.clone().unwrap_or_else(|| inner.path.clone())
            );
        }
    }
}

#[test]
fn title_bar_controls_share_one_centre_line_with_the_traffic_lights() {
    let mut h = Harness::with_ok_reply();
    h.run_frames(60);
    assert_on_the_titlebar_line(
        &mut h,
        &[
            "sidebar-toggle",
            "open-tab-0",
            "open-tab-close-0",
            "open-tab-add",
            "ai-toggle",
            "sidebar-import",
            "sidebar-new-folder",
            "sidebar-new-request",
        ],
    );
}

#[test]
fn title_bar_controls_stay_centred_when_the_sidebar_is_collapsed() {
    let mut h = Harness::with_ok_reply();
    h.chord('b');
    h.run_frames(90);
    assert_eq!(h.rt.state.sidebar.pane.shown_width(), 0.0);
    assert_on_the_titlebar_line(
        &mut h,
        &[
            "sidebar-toggle",
            "open-tab-0",
            "open-tab-close-0",
            "open-tab-add",
            "ai-toggle",
        ],
    );
}

#[test]
fn title_bar_controls_share_one_centre_line_with_many_tabs() {
    let mut h = Harness::with_ok_reply();
    for _ in 0..4 {
        h.chord('t');
    }
    h.run_frames(60);
    let mut keys = vec![
        "sidebar-toggle".to_string(),
        "open-tab-add".to_string(),
        "ai-toggle".to_string(),
    ];
    for index in 0..h.rt.state.tabs.len() {
        keys.push(format!("open-tab-{index}"));
        keys.push(format!("open-tab-close-{index}"));
    }
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    assert_on_the_titlebar_line(&mut h, &keys);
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
    h.press(Key::Command('1'), cmd_shift());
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
fn the_sidebar_search_field_has_the_standard_height_icon_and_padding() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.run_frames(90);
    let box_rect = rect_of(&mut h, "sidebar-search");
    assert_eq!(
        box_rect[3],
        theme::sidebar::SEARCH_HEIGHT,
        "the search field is as tall as the app's other inputs"
    );
    let input = rect_of(&mut h, "sidebar-filter");
    assert!(
        input[0] >= box_rect[0] + 8.0 + theme::sidebar::SEARCH_ICON,
        "the text starts after the box's padding and the magnifier: {:?} in {:?}",
        input,
        box_rect
    );
    assert!(
        input[0] + input[2] <= box_rect[0] + box_rect[2] - 8.0 + 0.5,
        "the text keeps a right padding: {:?} in {:?}",
        input,
        box_rect
    );
    assert_eq!(h.label_of("sidebar-filter"), "Search requests");
    let search_path = h
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("sidebar-search"))
        .expect("the search box")
        .path;
    assert!(
        h.elements()
            .iter()
            .any(|e| e.path.starts_with(&format!("{search_path}/")) && e.role == "icon"),
        "the magnifier leads the field"
    );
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
    wait_for(&mut h, |h| h.rt.state.sidebar.loaded);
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
    wait_for(&mut h, |h| h.rt.state.sidebar.loaded);
    assert!(h.has("sidebar-empty"));
}

#[test]
fn sidebar_keys_navigate_expand_and_enter_opens_a_request_into_the_editor() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.press(Key::Command('1'), cmd_shift());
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
fn cmd_l_returns_focus_to_the_url_bar_and_typing_edits_the_url() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    h.chord('l');
    assert!(!h.rt.state.sidebar.keys);
    h.type_text("x");
    assert!(h.rt.state.url.text.contains('x'));
}

#[test]
fn cmd_shift_1_focuses_the_sidebar() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.press(Key::Command('1'), cmd_shift());
    assert!(h.rt.state.sidebar.keys);
}

#[test]
fn cmd_number_switches_tabs() {
    let mut h = Harness::with_ok_reply();
    h.chord('t');
    h.type_text("https://two.test");
    h.chord('1');
    assert_eq!(h.rt.state.active_tab, 0);
    h.chord('2');
    assert_eq!(h.rt.state.active_tab, 1);
    assert_eq!(h.rt.state.url.text, "https://two.test");
}

#[test]
fn cmd_shift_t_reopens_a_closed_tab() {
    let mut h = Harness::with_ok_reply();
    h.chord('t');
    h.type_text("https://two.test");
    h.chord('w');
    assert_eq!(h.rt.state.tabs.len(), 1);
    h.press(Key::Command('t'), cmd_shift());
    assert_eq!(h.rt.state.tabs.len(), 2);
    assert_eq!(h.rt.state.url.text, "https://two.test");
}

#[test]
fn new_tab_focuses_the_url_bar() {
    let mut h = Harness::with_ok_reply();
    h.chord('t');
    assert!(h.rt.state.url.focused);
    h.type_text("https://typed.test");
    assert_eq!(h.rt.state.url.text, "https://typed.test");
    h.click("open-tab-add");
    assert!(h.rt.state.url.focused, "the + button focuses it too");
}

#[test]
fn switching_tabs_during_a_send_says_why() {
    let mut h = Harness::new(FakeTransport::deferred());
    h.chord('t');
    h.type_text("https://two.test");
    h.chord('1');
    h.chord('l');
    h.type_text("https://one.test");
    h.press(Key::Enter, cmd());
    assert!(h.rt.state.is_sending());
    h.chord('2');
    assert_eq!(h.rt.state.active_tab, 0, "the sending tab stays active");
    assert_eq!(
        h.text_of("notice"),
        "Cancel the running request before switching tabs"
    );
}

#[test]
fn cmd_n_creates_a_request_in_rename_and_enter_commits_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.press(Key::Command('1'), cmd_shift());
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
    h.press(Key::Command('1'), cmd_shift());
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
    h.press(Key::Command('1'), cmd_shift());
    h.press(Key::Function(2), Mods::default());
    assert!(h.rt.state.sidebar.rename.is_some());
    h.press(Key::Command('a'), cmd());
    h.type_text("pong");
    h.press(Key::Enter, Mods::default());
    assert!(dir.path().join("collections/Scratch/pong.toml").exists());
    assert!(!dir.path().join("collections/Scratch/ping.toml").exists());
}

#[test]
fn a_worker_rename_lands_on_disk_and_in_the_tree() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    h.press(Key::Command('1'), cmd_shift());
    h.press(Key::Function(2), Mods::default());
    h.press(Key::Command('a'), cmd());
    h.type_text("pong");
    h.press(Key::Enter, Mods::default());
    assert!(dir.path().join("collections/Scratch/pong.toml").exists());
    assert!(h.rt.state.sidebar.tree.contains("Scratch/pong.toml"));
    assert!(!h.rt.state.sidebar.tree.contains("Scratch/ping.toml"));
    assert_eq!(
        h.rt.state.sidebar.cursor().unwrap().id(),
        "Scratch/pong.toml",
        "the renamed row stays selected once the worker read lands"
    );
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
    assert!(
        !dir.path()
            .join("collections/Scratch/renamed-copy.toml")
            .exists(),
        "the context menu's Delete trashes at once"
    );
    assert!(h.has("notice-action"), "and the toast offers Undo");
}

#[test]
fn collection_context_menu_duplicates_renames_and_deletes_with_undo() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());

    h.right_click("Scratch");
    assert!(h.has("sidebar-request-context-menu"));
    h.click("sidebar-request-context-item0");
    let copy = dir.path().join("collections/scratch-copy");
    assert!(copy.join("ping.toml").exists(), "the contents are copied");
    assert!(copy.join("users/list.toml").exists());
    assert_eq!(h.rt.state.sidebar.tree.cursor(), Some("scratch-copy"));

    h.right_click("scratch-copy");
    h.click("sidebar-request-context-item6");
    h.press(Key::Command('a'), cmd());
    h.type_text("Playground");
    h.press(Key::Enter, Mods::default());
    let renamed = dir.path().join("collections/playground");
    assert!(renamed.join("ping.toml").exists());
    assert!(!copy.exists());

    h.right_click("playground");
    h.click("sidebar-request-context-item7");
    assert!(!renamed.exists());
    assert!(h.has("notice-action"), "the toast offers Undo");
    h.click("notice-action");
    assert!(renamed.join("ping.toml").exists(), "Undo restores it");
}

#[test]
fn subfolder_context_menu_duplicates_renames_and_deletes_with_undo() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());

    h.right_click("Scratch/users");
    h.click("sidebar-request-context-item0");
    let copy = dir.path().join("collections/Scratch/users-copy");
    assert!(copy.join("list.toml").exists());

    h.right_click("Scratch/users-copy");
    h.click("sidebar-request-context-item6");
    h.press(Key::Command('a'), cmd());
    h.type_text("people");
    h.press(Key::Enter, Mods::default());
    let renamed = dir.path().join("collections/Scratch/people");
    assert!(renamed.join("list.toml").exists());

    h.right_click("Scratch/people");
    h.click("sidebar-request-context-item7");
    assert!(!renamed.exists());
    h.click("notice-action");
    assert!(renamed.join("list.toml").exists());
}

#[test]
fn a_selected_collection_responds_to_the_rename_duplicate_and_delete_chords() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());

    h.press(Key::Command('1'), cmd_shift());
    h.rt.state.sidebar.tree.select("Scratch");
    h.press(Key::Function(2), Mods::default());
    assert!(h.has("rename-input"), "F2 renames a collection");
    h.press(Key::Escape, Mods::default());

    h.press(Key::Command('1'), cmd_shift());
    h.rt.state.sidebar.tree.select("Scratch");
    h.press(
        Key::Command('d'),
        Mods {
            cmd: true,
            logo: true,
            shift: true,
            ..Mods::default()
        },
    );
    assert!(dir.path().join("collections/scratch-copy").exists());

    h.press(Key::Command('1'), cmd_shift());
    h.rt.state.sidebar.tree.select("Scratch");
    h.press(Key::Backspace, cmd());
    assert!(!dir.path().join("collections/Scratch/ping.toml").exists());
    assert!(h.has("notice-action"));
}

#[test]
fn the_context_menu_lists_each_rows_shortcut() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.right_click("Scratch/ping.toml");
    for chord in ["⇧⌘D", "⌘X", "⌘C", "⌘V", "F2", "⌘⌫"] {
        assert!(
            h.any_text_contains(chord),
            "{chord} should be listed in the context menu"
        );
    }
}

#[test]
fn cmd_shift_d_duplicates_the_selected_item() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.press(Key::Command('1'), cmd_shift());
    h.rt.state.sidebar.tree.select("Scratch/ping.toml");
    h.press(
        Key::Command('d'),
        Mods {
            cmd: true,
            logo: true,
            shift: true,
            ..Mods::default()
        },
    );
    assert!(
        dir.path()
            .join("collections/Scratch/ping-copy.toml")
            .exists(),
        "⌘D duplicates the request without opening the context menu"
    );
}

#[test]
fn new_request_works_with_sidebar_collapsed() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.press(Key::Command('b'), cmd());
    assert!(!h.rt.state.sidebar.pane.is_open());

    h.chord('n');
    assert!(
        h.rt.state.sidebar.pane.is_open(),
        "the command expands the sidebar"
    );
    assert!(h.rt.state.sidebar.rename.is_some());
    h.press(Key::Escape, Mods::default());
}

#[test]
fn sidebar_filter_narrows_tree() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    assert!(h.has("Scratch/ping.toml"));
    assert!(h.has("Scratch/users"));

    h.click("sidebar-filter");
    h.type_text("ping");
    assert!(h.has("Scratch/ping.toml"));
    assert!(!h.has("Scratch/users"));

    h.press(Key::Escape, Mods::default());
    assert_eq!(h.rt.state.sidebar.filter.text, "");
    assert!(!h.rt.state.sidebar.tree.is_filtering());
    assert!(h.has("Scratch/users"));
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
fn the_sidebar_header_import_opens_the_import_flow() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.click("sidebar-import");
    let (kind, options) = h.rt.file_dialog().expect("the import asks for a file");
    assert_eq!(kind, rune::FileDialogKind::Open);
    assert!(
        options.title.contains("Import"),
        "the dialog is the Postman import, not another picker: {}",
        options.title
    );
    h.rt.resolve_file_dialog(None).unwrap();
    h.settle();
}

#[test]
fn the_sidebar_header_creates_a_request() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.click("sidebar-new-request");
    assert!(h.has("rename-input"), "the new request opens in rename");
    assert_eq!(h.rt.state.sidebar.rename_edit.text, "New request");
    h.press(Key::Escape, Mods::default());
}

#[test]
fn sidebar_header_actions_share_one_size_gap_and_centre_line() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let keys = [
        "sidebar-import",
        "sidebar-new-folder",
        "sidebar-new-request",
    ];
    let rects: Vec<[f32; 4]> = keys.iter().map(|key| rect_of(&mut h, key)).collect();
    let [_, _, width, height] = rects[0];
    let centre = rects[0][1] + height / 2.0;
    for (key, [_, y, w, hh]) in keys.iter().zip(&rects) {
        assert_eq!((*w, *hh), (width, height), "{key} has a different size");
        assert!(
            (y + hh / 2.0 - centre).abs() <= 0.5,
            "{key} is off the shared centre line"
        );
    }
    let gaps: Vec<f32> = rects
        .windows(2)
        .map(|pair| pair[1][0] - (pair[0][0] + pair[0][2]))
        .collect();
    assert!(
        gaps.windows(2).all(|pair| (pair[0] - pair[1]).abs() <= 0.5),
        "the buttons are not evenly spaced: {gaps:?}"
    );
}

#[test]
fn the_active_request_tab_keeps_breathing_room_below_the_window_top() {
    let mut h = Harness::with_ok_reply();
    let [_, strip_y, _, _] = rect_of(&mut h, "open-tabs");
    let [_, tab_y, _, tab_h] = rect_of(&mut h, "open-tab-0");
    assert!(
        tab_y - strip_y >= 4.0,
        "the active tab starts at {tab_y}, flush with the strip top {strip_y}"
    );
    let tab_centre = tab_y + tab_h / 2.0;
    for key in ["sidebar-toggle", "ai-toggle"] {
        let [_, y, _, hh] = rect_of(&mut h, key);
        assert!(
            (y + hh / 2.0 - tab_centre).abs() <= 0.5,
            "{key} is off the tab strip's centre line"
        );
    }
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
    h.reload_workspace();

    let (x, y) = h.rt.find("Scratch/zulu.toml").unwrap();
    let target_y = h.rt.find("Scratch/ping.toml").unwrap().1;
    let row_height = h.rt.state.theme.metrics.sidebar_row_height;
    let end_y = target_y - 0.4 * row_height;
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x, end_y);
    h.rt.pointer_up(x, end_y);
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
fn dragging_a_folder_onto_another_folder_nests_it_and_moves_the_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    apix_store::create_folder(&collection, std::path::Path::new(""), "archive").unwrap();
    h.reload_workspace();
    drag_row(&mut h, "Scratch/users", "Scratch/archive");
    h.settle();

    assert!(!collection.join("users").exists());
    assert!(collection.join("archive/users/list.toml").exists());
}

#[test]
fn dragging_a_folder_into_another_collection_moves_it_across() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    std::fs::create_dir_all(dir.path().join("collections/Other")).unwrap();
    h.reload_workspace();
    drag_row(&mut h, "Scratch/users", "Other");
    h.settle();

    assert!(!dir.path().join("collections/Scratch/users").exists());
    assert!(
        dir.path()
            .join("collections/Other/users/list.toml")
            .exists()
    );
    assert!(h.rt.state.sidebar.tree.contains("Other/users/list.toml"));
}

#[test]
fn dragging_a_folder_between_siblings_reorders_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    apix_store::create_folder(&collection, std::path::Path::new(""), "zebra").unwrap();
    h.reload_workspace();
    drag_row_zone(&mut h, "Scratch/zebra", "Scratch/ping.toml", 0.1);
    h.settle();

    let loaded = apix_store::load_collection(&collection).unwrap();
    let ordered: Vec<_> = loaded
        .paths
        .iter()
        .map(|path| path.rel_path.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        ordered.first().map(String::as_str),
        Some("zebra"),
        "{ordered:?}"
    );
}

#[test]
fn dropping_a_folder_onto_its_own_descendant_is_ignored_and_shows_no_indicator() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.click("Scratch/users");
    assert!(h.rt.state.sidebar.tree.is_expanded("Scratch/users"));

    let row_height = h.rt.state.theme.metrics.sidebar_row_height;
    let (x, y) = h.rt.find("Scratch/users").unwrap();
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x, y + row_height);
    h.settle();
    assert!(
        !h.has("sidebar-drop-indicator"),
        "a folder may not be dropped inside itself"
    );
    h.rt.pointer_up(x, y + row_height);
    h.settle();

    let collection = dir.path().join("collections/Scratch");
    assert!(collection.join("users/list.toml").exists());
    assert!(!collection.join("users/users").exists());
}

#[test]
fn a_request_rows_top_zone_shows_a_line_above_it_and_inserts_before() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    add_request(&collection, "", "Zulu");
    reload_workspace(&mut h);

    let (x, end_y) = drag_hold(&mut h, "Scratch/zulu.toml", "Scratch/ping.toml", 0.1);
    assert_indicator_line(&mut h, "Scratch/ping.toml", false);
    h.rt.pointer_up(x, end_y);
    h.settle();
    assert_no_indicator(&mut h);

    let order = disk_paths(&collection);
    assert!(
        position(&order, "zulu.toml") < position(&order, "ping.toml"),
        "{order:?}"
    );
    reload_workspace(&mut h);
    assert_eq!(
        child_ids(&h, Some("Scratch"))[..2],
        ["Scratch/zulu.toml", "Scratch/ping.toml"]
    );
}

#[test]
fn a_request_rows_bottom_zone_shows_a_line_below_it_and_inserts_after() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    add_request(&collection, "", "Alpha");
    reload_workspace(&mut h);

    let (x, end_y) = drag_hold(&mut h, "Scratch/alpha.toml", "Scratch/ping.toml", 0.9);
    assert_indicator_line(&mut h, "Scratch/ping.toml", true);
    h.rt.pointer_up(x, end_y);
    h.settle();

    let order = disk_paths(&collection);
    assert!(
        position(&order, "alpha.toml") > position(&order, "ping.toml"),
        "{order:?}"
    );
    reload_workspace(&mut h);
    let children = child_ids(&h, Some("Scratch"));
    assert!(
        children
            .iter()
            .position(|id| id == "Scratch/ping.toml")
            .unwrap()
            < children
                .iter()
                .position(|id| id == "Scratch/alpha.toml")
                .unwrap()
    );
}

#[test]
fn a_request_rows_middle_zone_picks_the_nearer_half() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    add_request(&collection, "", "Alpha");
    reload_workspace(&mut h);

    let (x, end_y) = drag_hold(&mut h, "Scratch/alpha.toml", "Scratch/ping.toml", 0.3);
    assert_indicator_line(&mut h, "Scratch/ping.toml", false);
    h.rt.pointer_up(x, end_y);
    h.settle();
    let order = disk_paths(&collection);
    assert!(
        position(&order, "alpha.toml") < position(&order, "ping.toml"),
        "{order:?}"
    );

    let (x, end_y) = drag_hold(&mut h, "Scratch/alpha.toml", "Scratch/ping.toml", 0.7);
    assert_indicator_line(&mut h, "Scratch/ping.toml", true);
    h.rt.pointer_up(x, end_y);
    h.settle();
    let order = disk_paths(&collection);
    assert!(
        position(&order, "alpha.toml") > position(&order, "ping.toml"),
        "{order:?}"
    );
}

#[test]
fn a_folder_rows_top_zone_shows_a_line_above_it_and_inserts_before() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    apix_store::create_folder(&collection, std::path::Path::new(""), "archive").unwrap();
    reload_workspace(&mut h);

    let (x, end_y) = drag_hold(&mut h, "Scratch/ping.toml", "Scratch/archive", 0.1);
    assert_indicator_line(&mut h, "Scratch/archive", false);
    h.rt.pointer_up(x, end_y);
    h.rt.invalidate();
    h.settle();
    let order = disk_paths(&collection);
    assert!(
        position(&order, "ping.toml") < position(&order, "archive"),
        "{order:?}"
    );
}

#[test]
fn a_folder_rows_bottom_zone_shows_a_line_below_it_and_inserts_after() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    apix_store::create_folder(&collection, std::path::Path::new(""), "archive").unwrap();
    reload_workspace(&mut h);

    let (x, end_y) = drag_hold(&mut h, "Scratch/ping.toml", "Scratch/archive", 0.9);
    assert_indicator_line(&mut h, "Scratch/archive", true);
    h.rt.pointer_up(x, end_y);
    h.rt.invalidate();
    h.settle();
    let order = disk_paths(&collection);
    assert!(
        position(&order, "ping.toml") > position(&order, "archive"),
        "{order:?}"
    );
    reload_workspace(&mut h);
    assert!(h.rt.state.sidebar.tree.contains("Scratch/ping.toml"));
}

#[test]
fn a_request_dropped_middle_of_a_folder_row_nests_inside_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());

    let (x, end_y) = drag_hold(&mut h, "Scratch/ping.toml", "Scratch/users", 0.5);
    assert!(
        !h.has("sidebar-drop-indicator"),
        "an inside drop highlights the row instead of drawing a line"
    );
    assert_row_highlighted(&mut h, "Scratch/users");
    h.rt.pointer_up(x, end_y);
    h.settle();

    let collection = dir.path().join("collections/Scratch");
    assert!(collection.join("users/ping.toml").exists());
    assert!(!collection.join("ping.toml").exists());
    reload_workspace(&mut h);
    assert!(h.rt.state.sidebar.tree.contains("Scratch/users/ping.toml"));
}

#[test]
fn a_folder_dropped_middle_of_a_folder_row_nests_inside_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    apix_store::create_folder(&collection, std::path::Path::new(""), "archive").unwrap();
    reload_workspace(&mut h);

    let (x, end_y) = drag_hold(&mut h, "Scratch/archive", "Scratch/users", 0.5);
    assert_row_highlighted(&mut h, "Scratch/users");
    h.rt.pointer_up(x, end_y);
    h.settle();

    assert!(collection.join("users/archive").is_dir());
    assert!(!collection.join("archive").exists());
    reload_workspace(&mut h);
    assert!(h.rt.state.sidebar.tree.contains("Scratch/users/archive"));
}

#[test]
fn a_request_dropped_between_two_folders_lands_between_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    for folder in ["aaa", "mmm"] {
        apix_store::create_folder(&collection, std::path::Path::new(""), folder).unwrap();
    }
    reload_workspace(&mut h);

    let (x, end_y) = drag_hold(&mut h, "Scratch/ping.toml", "Scratch/mmm", 0.1);
    h.rt.pointer_up(x, end_y);
    h.rt.invalidate();
    h.settle();
    let order = disk_paths(&collection);
    let aaa = position(&order, "aaa");
    let ping = position(&order, "ping.toml");
    let mmm = position(&order, "mmm");
    assert!(aaa < ping && ping < mmm, "{order:?}");
}

#[test]
fn a_folder_dropped_between_two_requests_lands_between_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    add_request(&collection, "", "Aaa");
    reload_workspace(&mut h);

    let (x, end_y) = drag_hold(&mut h, "Scratch/users", "Scratch/ping.toml", 0.1);
    h.rt.pointer_up(x, end_y);
    h.rt.invalidate();
    h.settle();
    let order = disk_paths(&collection);
    let aaa = position(&order, "aaa.toml");
    let users = position(&order, "users");
    let ping = position(&order, "ping.toml");
    assert!(aaa < users && users < ping, "{order:?}");
    reload_workspace(&mut h);
    assert!(h.rt.state.sidebar.tree.contains("Scratch/users"));
}

#[test]
fn a_collection_reorders_by_drag_and_the_order_survives_reload() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    std::fs::create_dir_all(dir.path().join("collections/Other")).unwrap();
    reload_workspace(&mut h);
    assert_eq!(collection_ids(&h), ["Other", "Scratch"]);

    let (x, end_y) = drag_hold(&mut h, "Scratch", "Other", 0.1);
    assert_indicator_line(&mut h, "Other", false);
    h.rt.pointer_up(x, end_y);
    h.settle();
    assert_eq!(collection_ids(&h), ["Scratch", "Other"]);

    reload_workspace(&mut h);
    assert_eq!(
        collection_ids(&h),
        ["Scratch", "Other"],
        "the workspace order is persisted"
    );
}

#[test]
fn an_invalid_target_shows_no_indicator_and_drops_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());

    // A collection can only reorder among collections, never go inside one.
    let (x, end_y) = drag_hold(&mut h, "Scratch", "Scratch/users", 0.5);
    assert_no_indicator(&mut h);
    h.rt.pointer_up(x, end_y);
    h.settle();
    assert!(dir.path().join("collections/Scratch/users").is_dir());

    // Nor inside another collection.
    std::fs::create_dir_all(dir.path().join("collections/Other")).unwrap();
    reload_workspace(&mut h);
    let (x, end_y) = drag_hold(&mut h, "Scratch", "Other", 0.5);
    assert_no_indicator(&mut h);
    h.rt.pointer_up(x, end_y);
    h.settle();
    assert_eq!(collection_ids(&h), ["Other", "Scratch"]);
}

#[test]
fn leaving_the_sidebar_clears_the_drop_indicator() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let (x, y) = h.rt.find("Scratch/ping.toml").unwrap();
    let target_y = h.rt.find("Scratch/users").unwrap().1;
    let row_height = h.rt.state.theme.metrics.sidebar_row_height;
    let end_y = target_y - 0.4 * row_height;
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    h.rt.pointer_move(x, end_y);
    h.settle();
    assert!(h.has("sidebar-drop-indicator"));

    h.rt.pointer_move(-80.0, end_y);
    h.settle();
    assert_no_indicator(&mut h);
    h.rt.pointer_up(-80.0, end_y);
    h.settle();
}

#[test]
fn moving_a_folder_keeps_an_open_request_saving_to_the_new_path() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    apix_store::create_folder(&collection, std::path::Path::new(""), "archive").unwrap();
    h.reload_workspace();
    h.click("Scratch/users");
    h.click("Scratch/users/list.toml");
    assert_eq!(
        h.rt.state.open.as_ref().map(|open| open.rel.as_str()),
        Some("users/list.toml")
    );

    drag_row(&mut h, "Scratch/users", "Scratch/archive");
    h.settle();
    assert_eq!(
        h.rt.state.open.as_ref().map(|open| open.rel.as_str()),
        Some("archive/users/list.toml"),
        "the open tab follows the moved folder"
    );

    h.click("url-field");
    h.type_text("-edited");
    h.chord('s');
    let saved = std::fs::read_to_string(collection.join("archive/users/list.toml")).unwrap();
    assert!(saved.contains("-edited"), "{saved}");
    assert!(!collection.join("users").exists());
}

/// Drags a sidebar row onto another row, moving one row at a time like a person would.
fn drag_row(h: &mut Harness, source: &str, target: &str) {
    drag_row_zone(h, source, target, 0.5);
}

/// Drags a sidebar row onto `fraction` of the target row (0 = its top, 1 = its bottom),
/// stepping the pointer so the drag sees a real path, then releases it.
fn drag_row_zone(h: &mut Harness, source: &str, target: &str, fraction: f32) {
    let (x, end_y) = drag_hold(h, source, target, fraction);
    h.rt.pointer_up(x, end_y);
    h.rt.invalidate();
}

/// Presses `source` and drags the pointer to `fraction` of `target`, leaving the button
/// down. Returns the pointer's last position.
fn drag_hold(h: &mut Harness, source: &str, target: &str, fraction: f32) -> (f32, f32) {
    let (x, y) = h.rt.find(source).unwrap();
    let target_y = h.rt.find(target).unwrap().1;
    let row_height = h.rt.state.theme.metrics.sidebar_row_height;
    let end_y = target_y + (fraction - 0.5) * row_height;
    h.rt.pointer_move(x, y);
    h.rt.pointer_down(x, y);
    let steps = ((end_y - y).abs() / (row_height / 2.0)).ceil().max(1.0) as usize;
    for step in 1..=steps {
        let t = step as f32 / steps as f32;
        h.rt.pointer_move(x, y + (end_y - y) * t);
    }
    h.settle();
    (x, end_y)
}

/// Asserts the insertion line is drawn at `target`'s top (before) or bottom (after) edge,
/// indented to the target row's depth.
fn assert_indicator_line(h: &mut Harness, target: &str, after: bool) {
    let [row_x, row_y, _, row_h] = rect_of(h, target);
    let [line_x, line_y, line_w, line_h] = rect_of(h, "sidebar-drop-indicator");
    let expected_y = if after { row_y + row_h } else { row_y };
    assert!(
        (line_y + line_h / 2.0 - expected_y).abs() <= 1.5,
        "line at {line_y}, expected {expected_y} for {target} (after={after})"
    );
    let depth = h.rt.state.sidebar.tree.depth(target).unwrap();
    let t = &h.rt.state.theme;
    let expected_x = row_x + t.spacing.x_small + depth as f32 * t.metrics.sidebar_indent;
    assert!(
        (line_x - expected_x).abs() <= 1.0,
        "line at {line_x}, expected {expected_x} at depth {depth}"
    );
    assert!(line_w > 0.0 && line_h > 0.0, "the line is visible");
}

fn assert_no_indicator(h: &mut Harness) {
    assert!(
        !h.has("sidebar-drop-indicator"),
        "no insertion line expected"
    );
}

fn assert_row_highlighted(h: &mut Harness, id: &str) {
    let expected = h.rt.state.theme.accent.alpha(theme::alpha::DROP_TARGET);
    let element = h
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no element keyed {id}"));
    assert_eq!(element.fill, expected, "{id} is not highlighted");
}

fn reload_workspace(h: &mut Harness) {
    h.reload_workspace();
}

fn add_request(collection: &std::path::Path, parent: &str, name: &str) {
    apix_store::create_request(
        collection,
        std::path::Path::new(parent),
        &Request {
            name: name.into(),
            url: format!("https://x.test/{name}"),
            ..Request::default()
        },
    )
    .unwrap();
}

fn child_ids(h: &Harness, parent: Option<&str>) -> Vec<String> {
    h.rt.state
        .sidebar
        .tree
        .children(parent)
        .map(str::to_string)
        .collect()
}

fn collection_ids(h: &Harness) -> Vec<String> {
    child_ids(h, None)
}

/// Every path in the collection on disk, depth first, in stored order.
fn disk_paths(root: &std::path::Path) -> Vec<String> {
    fn walk(nodes: &[apix_store::PathNode], out: &mut Vec<String>) {
        for node in nodes {
            out.push(node.rel_path.to_string_lossy().into_owned());
            walk(&node.children, out);
        }
    }
    let loaded = apix_store::load_collection(root).unwrap();
    let mut out = Vec::new();
    walk(&loaded.paths, &mut out);
    out
}

fn position(order: &[String], needle: &str) -> usize {
    order
        .iter()
        .position(|path| path == needle)
        .unwrap_or_else(|| panic!("{needle} not in {order:?}"))
}

#[test]
fn undo_toast_restores_deleted_request() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    let file = dir.path().join("collections/Scratch/ping.toml");

    h.press(Key::Command('1'), cmd_shift());
    h.press(Key::Backspace, cmd());
    assert!(!file.exists(), "the request moves to Trash at once");
    assert_eq!(h.text_of("notice"), "Deleted “ping”");

    h.click("notice-action");
    assert!(file.exists(), "Undo puts it back");
    assert_eq!(h.text_of("notice"), "Restored the deleted item");
}

#[test]
fn the_toast_is_announced_and_its_undo_is_in_the_accessibility_tree() {
    let mut h = Harness::with_ok_reply();
    scenes::toast_undo(&mut h.rt.state);
    h.rt.invalidate();
    h.settle();

    let tree = h.rt.accessibility_json();
    let panel = a11y_node(&tree, "notice-panel").expect("the toast panel is exposed");
    assert_eq!(panel["role"], "status");
    let states: Vec<&str> = panel["states"]
        .as_array()
        .map(|states| states.iter().filter_map(|state| state.as_str()).collect())
        .unwrap_or_default();
    assert!(
        states.contains(&"live-polite"),
        "the toast is a polite live region: {states:?}"
    );
    let undo = a11y_node(&tree, "notice-action").expect("Undo stays reachable");
    assert_eq!(undo["role"], "button");
    assert_eq!(undo["name"], "Undo");
}

#[test]
fn an_action_toast_can_be_dismissed_without_running_its_action() {
    let mut h = Harness::with_ok_reply();
    scenes::toast_undo(&mut h.rt.state);
    h.rt.invalidate();
    h.settle();
    assert!(h.has("notice-action"));
    h.click("notice-close");
    assert!(!h.has("notice-panel"), "the close button removes the toast");
    assert!(h.rt.state.notice.is_none());
}

#[test]
fn every_tablist_child_is_a_tab() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    h.settle();
    let tree = h.rt.accessibility_json();
    assert!(
        assert_tablist_children_are_tabs(&tree) >= 3,
        "the open-request, request and response rows are tablists"
    );
}

#[test]
fn cmd_backspace_deletes_at_once_and_the_toast_undo_restores() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    let file = dir.path().join("collections/Scratch/ping.toml");

    h.press(Key::Command('1'), cmd_shift());
    h.press(Key::Backspace, cmd());
    assert!(!file.exists(), "delete is immediate");
    assert_eq!(h.text_of("notice"), "Deleted “ping”");
    assert!(h.has("notice-action"));
    h.click("notice-action");
    assert!(file.exists(), "the toast's Undo brings it back");

    h.press(Key::Backspace, cmd());
    assert!(!file.exists());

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
fn enter_on_empty_trash_confirm_cancels() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    h.press(Key::Command('1'), cmd_shift());
    h.press(Key::Backspace, cmd());
    h.press(Key::Backspace, cmd_shift());
    assert!(h.has("trash"));
    h.click("trash-empty-all");
    assert!(h.has("confirm-delete"));
    h.press(Key::Enter, Mods::default());
    assert!(!h.has("confirm-delete"), "Enter takes the safe choice");
    assert!(h.has("trash"), "cancelling leaves the Trash open");
    assert!(h.has("trash-restore-0"), "the trashed item survived");
}

#[test]
fn sidebar_chords_do_not_fire_while_typing_in_the_url_bar() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    h.chord('l');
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
        h.chord('l');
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
fn right_clicking_a_response_header_offers_copy_value_and_copy_row() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    h.click("tab-headers");
    h.right_click("header-name-0");
    assert!(h.has("response-table-context-menu"));
    h.click("response-table-context-item1");
    assert!(!h.has("response-table-context-menu"));
    let copied = h.clipboard.text().map(|text| text.to_string());
    assert_eq!(
        copied.as_deref(),
        Some("content-type\tapplication/json; charset=utf-8")
    );
}

#[test]
fn escape_closes_the_history_menu() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    h.chord('l');
    h.press(Key::Enter, cmd());
    h.click("history-chip");
    assert!(h.has("history-menu-content"));
    h.press(Key::Escape, Mods::default());
    assert!(!h.has("history-menu-content"), "Esc dismisses the menu");
}

#[test]
fn the_history_menu_opens_from_the_chip_and_selecting_an_entry_shows_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    for _ in 0..2 {
        h.chord('l');
        h.press(Key::Enter, cmd());
    }
    h.click("history-chip");
    assert!(h.has("history-menu-content"));
    h.click("history-menu-option-1");
    assert!(!h.has("history-menu-content"));
    assert_eq!(h.rt.state.history.viewing(), Some(1));
}

#[test]
fn history_survives_reopening_the_request_and_loads_only_then() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    h.chord('l');
    h.press(Key::Enter, cmd());
    let history_file = Paths::under(dir.path()).history_file("Scratch", "ping.toml");
    wait_for(&mut h, |_| history_file.exists());
    assert!(!dir.path().join("collections/Scratch/ping.json").exists());

    let mut again = Harness::with_state(
        State::with_paths(Paths::under(dir.path())),
        Arc::new(FakeTransport::default()),
        FakeTransport::default(),
    );
    again.run_frames(3);
    wait_for(&mut again, |h| h.rt.state.sidebar.loaded);
    assert!(
        again.rt.state.history.is_empty(),
        "nothing loads at startup"
    );
    open_ping_by_keyboard(&mut again);
    wait_for(&mut again, |h| h.rt.state.history.len() == 1);
    assert_eq!(again.text_of("status"), "200");
}

#[test]
fn opening_a_request_delivers_its_formatted_body_and_history() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    let request = Request {
        name: "ping".into(),
        method: Method::Post,
        url: "https://a.test/ping".into(),
        body: apix_core::Body::Raw {
            text: r#"{"a":1}"#.into(),
            content_type: "application/json".into(),
        },
        ..Request::default()
    };
    apix_store::save_request(&collection, std::path::Path::new("ping.toml"), &request).unwrap();
    let mut saved = crate::history::History::default();
    saved.push(
        crate::history::Entry::new(7, scenes::sample_reply(), false),
        5,
    );
    crate::history::save(
        &Paths::under(dir.path()).history_file("Scratch", "ping.toml"),
        &saved,
    )
    .unwrap();
    h.reload_workspace();

    open_ping_by_keyboard(&mut h);
    wait_for(&mut h, |h| {
        h.rt.state.history.len() == 1 && h.has("history-chip")
    });
    assert_eq!(h.rt.state.draft.body.raw.text, "{\n  \"a\": 1\n}");
    assert_eq!(h.text_of("status"), "200");
    assert_eq!(h.rt.state.history.entries()[0].at, 7);
}

#[test]
fn opening_an_unformatted_json_request_keeps_the_body_span_cache_current() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    let collection = dir.path().join("collections/Scratch");
    let request = Request {
        name: "ping".into(),
        method: Method::Post,
        url: "https://a.test/ping".into(),
        body: apix_core::Body::Raw {
            text: r#"{"a":1,"b":[2,3]}"#.into(),
            content_type: "application/json".into(),
        },
        ..Request::default()
    };
    apix_store::save_request(&collection, std::path::Path::new("ping.toml"), &request).unwrap();
    h.reload_workspace();
    h.rt.state.request_tab = crate::request_editor::Tab::Body;
    h.rt.invalidate();
    h.settle();

    open_ping_by_keyboard(&mut h);
    wait_for(&mut h, |h| h.has("body-raw-field"));
    assert!(h.rt.state.draft.body.raw.text.contains("{\n"));
    assert!(
        h.has("body-raw-input"),
        "the Body tab renders the delivered text"
    );
}

#[test]
fn a_burst_of_responses_keeps_the_newest_entries_and_persists_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    for _ in 0..7 {
        h.chord('l');
        h.press(Key::Enter, cmd());
    }
    let kept = h.rt.state.prefs.responses_kept as usize;
    assert_eq!(h.rt.state.history.len(), kept);
    assert_eq!(h.rt.state.history.viewing(), Some(0));
    let newest = h.rt.state.history.entries()[0].at;
    let file = Paths::under(dir.path()).history_file("Scratch", "ping.toml");
    wait_for(&mut h, |_| {
        crate::history::load(&file)
            .entries()
            .first()
            .is_some_and(|entry| entry.at == newest)
    });
    assert_eq!(crate::history::load(&file).len(), kept);
}

#[test]
fn a_worker_workspace_reload_keeps_expansion_and_selection() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.click("Scratch/users");
    h.rt.state.sidebar.tree.select("Scratch/ping.toml");
    assert!(h.rt.state.sidebar.tree.is_expanded("Scratch/users"));

    h.reload_workspace();
    assert!(h.rt.state.sidebar.tree.is_expanded("Scratch/users"));
    assert_eq!(h.rt.state.sidebar.tree.cursor(), Some("Scratch/ping.toml"));
}

#[test]
fn preferences_open_by_chord_and_changing_the_count_trims_histories() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    for _ in 0..4 {
        h.chord('l');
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
    wait_for(&mut h, |_| crate::history::load(&history_file).len() == 1);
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
    h.chord('l');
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
fn tab_to_the_sidebar_grip_and_arrows_resize_then_enter_resets() {
    let mut h = Harness::with_ok_reply();
    let before = h.rt.state.sidebar.pane.width();
    let step = h.rt.state.theme.metrics.resize_step;
    tab_to(&mut h, "sidebar-grip");
    let tree = h.rt.accessibility_json();
    let grip = a11y_node(&tree, "sidebar-grip").expect("the grip is exposed");
    assert_eq!(grip["role"], "splitter");
    assert_eq!(grip["value"], format!("{before:.0} px"));
    assert!(grip["range"].is_array(), "the grip reports a numeric value");
    h.press(Key::Left, Mods::default());
    assert_eq!(h.rt.state.sidebar.pane.width(), before - step);
    h.press(Key::Right, Mods::default());
    assert_eq!(h.rt.state.sidebar.pane.width(), before);
    h.press(Key::Home, Mods::default());
    assert_eq!(
        h.rt.state.sidebar.pane.width(),
        h.rt.state.sidebar.pane.default_width()
    );
}

#[test]
fn sidebar_open_collapsed_and_preferences_scenes_match_their_snapshots() {
    assert_snapshot("sidebar", scenes::sidebar);
    assert_snapshot("sidebar-collapsed", scenes::sidebar_collapsed);
    assert_snapshot("sidebar-empty", scenes::sidebar_empty);
    assert_snapshot("sidebar-filtered", scenes::sidebar_filtered);
    assert_snapshot("history-menu", scenes::history_menu);
    assert_snapshot("preferences", scenes::preferences);
    assert_snapshot("confirm-delete", scenes::confirm_delete);
    assert_snapshot("toast-undo", scenes::toast_undo);
    assert_snapshot("environments", scenes::environments);
    assert_snapshot("environment-menu", scenes::environment_menu);
    assert_snapshot("trash", scenes::trash);
    assert_snapshot("request-history", scenes::request_history);
    assert_snapshot("request-headers", scenes::request_headers);
    assert_snapshot("request-auth", scenes::request_auth);
    assert_snapshot("request-body", scenes::request_body);
    assert_snapshot("graphql-body", scenes::graphql_body);
    assert_snapshot("request-params", scenes::request_params);
    assert_snapshot("method-menu", scenes::method_menu);
    assert_snapshot("palette", scenes::palette);
    assert_snapshot("palette-recent", scenes::palette_recent);
    assert_snapshot("palette-requests", scenes::palette_requests);
    assert_snapshot("cheat-sheet", scenes::cheat_sheet);
    assert_snapshot("cheat-sheet-search", scenes::cheat_sheet_search);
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
    h.chord('l');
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
fn disabled_header_is_not_sent() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    h.click("req-tab-headers");
    h.click("add-header");
    h.run_frames(20);
    h.settle();
    h.click("header-name-0");
    h.type_text("X-Trace");
    h.click("header-value-0");
    h.type_text("abc");
    h.click("header-enabled-0");
    assert!(!h.rt.state.draft.headers[0].enabled);
    h.chord('l');
    h.press(Key::Enter, cmd());
    let sent = h.fake.sent();
    assert!(
        sent[0]
            .headers
            .iter()
            .all(|header| header.name != "X-Trace"),
        "an unchecked header row is left out of the request"
    );
}

#[test]
fn auth_token_is_masked_until_revealed() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.request_tab = crate::request_editor::Tab::Auth;
    h.rt.state.draft.auth.kind = crate::request_editor::AuthKind::Bearer;
    h.rt.state.draft.auth.token = TextEdit::new("fake-token");
    h.rt.invalidate();
    h.settle();

    assert!(h.has("auth-token"));
    assert_eq!(h.label_of("auth-token-reveal"), "Show token");
    assert!(
        !h.any_text_contains("fake-token"),
        "a masked secret never reaches the element tree"
    );

    h.click("auth-token-reveal");
    assert!(h.rt.state.draft.auth.revealed);
    assert_eq!(h.label_of("auth-token-reveal"), "Hide token");
    assert!(
        !h.any_text_contains("fake-token"),
        "even revealed, a secure field keeps its text out of accessibility"
    );

    h.click("auth-token-reveal");
    assert!(!h.rt.state.draft.auth.revealed);
    assert_eq!(h.label_of("auth-token-reveal"), "Show token");
}

#[test]
fn request_and_response_tabs_share_one_height() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);

    let tabs: Vec<(String, f32)> = h
        .elements()
        .into_iter()
        .filter_map(|element| {
            let key = element.key?;
            (key.starts_with("req-tab-") || key.starts_with("tab-")).then(|| (key, element.rect[3]))
        })
        .collect();
    for expected in [
        "req-tab-headers",
        "req-tab-params",
        "req-tab-auth",
        "req-tab-body",
        "tab-body",
        "tab-headers",
        "tab-cookies",
    ] {
        assert!(
            tabs.iter().any(|(key, _)| key == expected),
            "missing tab {expected}"
        );
    }
    for (key, height) in tabs {
        assert_eq!(height, theme::tabs::HEIGHT, "{key} is {height} tall");
    }
    assert!(!h.has("request-editor-label"), "the Request label is gone");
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

    h.press(Key::Enter, Mods::default());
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
            cmd: true,
            logo: true,
            ..Mods::default()
        },
    );
    assert_eq!(
        h.text_of("notice"),
        "Copied request as cURL (secrets redacted)"
    );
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

fn two_environments(h: &mut Harness) {
    h.rt.state.environments = crate::environment::EnvironmentSet {
        active: Some("Local".into()),
        environments: vec![
            crate::environment::Environment {
                name: "Local".into(),
                variables: Vec::new(),
            },
            crate::environment::Environment {
                name: "Staging".into(),
                variables: Vec::new(),
            },
        ],
    };
    h.rt.invalidate();
    h.settle();
}

#[test]
fn env_select_switches_environment() {
    let mut h = Harness::with_ok_reply();
    two_environments(&mut h);
    h.click("environment-select-trigger");
    assert!(h.has("environment-select-menu"), "the select opens a menu");
    // The menu starts with the "Environments" group label, then one row per environment.
    h.click("environment-select-item2");
    assert_eq!(h.rt.state.environments.active.as_deref(), Some("Staging"));
    assert!(!h.has("environment-select-menu"), "choosing closes it");
}

#[test]
fn secret_env_values_are_masked() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.environments = crate::environment::EnvironmentSet {
        active: Some("Local".into()),
        environments: vec![crate::environment::Environment {
            name: "Local".into(),
            variables: vec![
                crate::environment::Variable {
                    name: "host".into(),
                    value: "https://api.test".into(),
                    ..crate::environment::Variable::default()
                },
                crate::environment::Variable {
                    name: "token".into(),
                    value: "sk-test-SECRET".into(),
                    secret: true,
                    ..crate::environment::Variable::default()
                },
            ],
        }],
    };
    h.press(Key::Command('e'), cmd());
    assert!(h.has("environment-editor"));
    assert!(
        h.any_text_contains("https://api.test"),
        "an ordinary value shows"
    );
    assert!(
        !h.any_text_contains("sk-test-SECRET"),
        "a secret value never reaches the element tree"
    );
    assert_eq!(h.label_of("env-var-reveal-1"), "Show value");
    h.click("env-var-reveal-1");
    assert_eq!(h.label_of("env-var-reveal-1"), "Hide value");
    assert!(
        !h.any_text_contains("sk-test-SECRET"),
        "even revealed, a secure field keeps its text out of accessibility"
    );
}

#[test]
fn env_rename_inline() {
    let mut h = Harness::with_ok_reply();
    two_environments(&mut h);
    h.press(Key::Command('e'), cmd());
    let (x, y) =
        h.rt.find("environment-row-Local")
            .expect("the environment row");
    for _ in 0..2 {
        h.rt.pointer_move(x, y);
        h.rt.pointer_down(x, y);
        h.rt.pointer_up(x, y);
    }
    h.settle();
    assert!(h.has("environment-rename-input"), "a double press renames");
    h.press(Key::Command('a'), cmd());
    h.type_text("Production");
    h.press(Key::Enter, Mods::default());
    assert!(!h.has("environment-rename-input"));
    assert_eq!(h.rt.state.environments.environments[0].name, "Production");
    assert_eq!(
        h.rt.state.environments.active.as_deref(),
        Some("Production")
    );
}

#[test]
fn deleting_an_environment_offers_undo() {
    let mut h = Harness::with_ok_reply();
    two_environments(&mut h);
    h.press(Key::Command('e'), cmd());
    h.click("environment-remove");
    assert_eq!(h.rt.state.environments.active, None);
    assert!(
        !h.rt
            .state
            .environments
            .environments
            .iter()
            .any(|env| env.name == "Local")
    );
    assert!(h.has("notice-action"), "the toast offers Undo");
    h.click("notice-action");
    assert_eq!(h.rt.state.environments.active.as_deref(), Some("Local"));
    assert!(
        h.rt.state
            .environments
            .environments
            .iter()
            .any(|env| env.name == "Local")
    );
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
        s.palette = Some(crate::state::Palette::new(crate::state::PaletteScope::All))
    });
    check("cheat-sheet", |s| s.cheat_sheet = true);
    check("preferences", |s| s.preferences = true);
    check("environment-editor", |s| s.environment_editor = true);
    check("trash", |s| s.trash_open = true);
    check("request-history", |s| s.request_history_open = true);
}

/// The sheet's footer must stay inside the window: the scroll body shrinks, never the footer.
fn assert_overlay_footer_inside(viewport: (f32, f32), open: fn(&mut State), footer: &str) {
    let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
    let mut h = Harness::with_size(State::default(), Arc::new(fake.clone()), fake, viewport);
    h.rt.update(|s, _| open(s));
    h.settle();
    let root = rect_of(&mut h, "root");
    let done = rect_of(&mut h, footer);

    assert!(
        done[1] + done[3] <= root[1] + root[3] + 0.5,
        "{footer} at {viewport:?} runs past the window: bottom {} vs {}",
        done[1] + done[3],
        root[1] + root[3]
    );
}

#[test]
fn overlay_footers_stay_inside_the_window() {
    for viewport in [(1280.0, 820.0), (900.0, 620.0), (900.0, 560.0)] {
        assert_overlay_footer_inside(viewport, scenes::preferences, "preferences-done");
        assert_overlay_footer_inside(viewport, scenes::environments, "environment-done");
    }
}

#[test]
fn the_notice_never_covers_the_send_button() {
    for viewport in [(1280.0, 820.0), (900.0, 620.0)] {
        let fake = FakeTransport::immediate(|| Ok(scenes::sample_reply()));
        let mut h = Harness::with_size(State::default(), Arc::new(fake.clone()), fake, viewport);
        h.rt.update(|s, _| {
            s.notice = Some(crate::state::Toast::info("Pasted curl request"));
            s.ai.open = true;
            s.ai.width = crate::theme::ai::PANEL_WIDTH;
        });
        h.settle();
        for key in ["send", "ai-send"] {
            let button = rect_of(&mut h, key);
            let notice = rect_of(&mut h, "notice-panel");
            let apart = notice[1] + notice[3] <= button[1]
                || button[1] + button[3] <= notice[1]
                || notice[0] + notice[2] <= button[0]
                || button[0] + button[2] <= notice[0];
            assert!(
                apart,
                "the notice {notice:?} covers {key} {button:?} at {viewport:?}"
            );
        }
    }
}

#[test]
fn new_request_lands_inside_the_selected_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.press(Key::Command('1'), cmd_shift());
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
    h.press(Key::Command('1'), cmd_shift());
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
fn palette_arrows_scroll_the_selected_row_into_view() {
    let mut h = Harness::with_ok_reply();
    h.chord('k');
    for _ in 0..15 {
        h.press(Key::Down, Mods::default());
    }
    h.run_frames(90);
    let selected = h.rt.state.palette.as_ref().unwrap().selected;
    assert_eq!(selected, 15);
    let list = rect_of(&mut h, "palette-list");
    let row = rect_of(&mut h, &format!("palette-row-{selected}"));
    assert!(
        row[1] >= list[1] - 0.5 && row[1] + row[3] <= list[1] + list[3] + 0.5,
        "the selected row is inside the list viewport: row {row:?} vs list {list:?}"
    );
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
fn request_history_is_newest_first() {
    let mut h = Harness::with_ok_reply();
    for url in ["example.com/first", "example.com/second"] {
        h.chord('l');
        h.type_text(url);
        h.press(Key::Enter, cmd());
    }
    h.press(Key::Command('h'), cmd_shift());
    assert!(h.has("request-history"));
    assert_eq!(
        h.text_of("request-history-url-0"),
        "https://example.com/second"
    );
    assert_eq!(
        h.text_of("request-history-url-1"),
        "https://example.com/first"
    );
}

#[test]
fn request_history_marks_a_body_stored_truncated() {
    let mut h = Harness::with_ok_reply();
    let big = "x".repeat(crate::request_history::MAX_STORED_BODY + 1);
    h.rt.state.request_history.push(
        crate::request_history::Entry::new(
            1,
            Request {
                name: "big".into(),
                method: Method::Get,
                url: "https://a.test/big".into(),
                ..Request::default()
            },
            200,
            Vec::new(),
            big,
            5,
        ),
        10,
    );
    h.rt.state.request_history_open = true;
    h.rt.invalidate();
    h.settle();
    assert!(h.has("request-history-truncated-0"));
}

#[test]
fn clearing_history_offers_undo() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    for _ in 0..2 {
        h.chord('l');
        h.press(Key::Enter, cmd());
    }
    assert_eq!(h.rt.state.request_history.len(), 2);
    h.press(Key::Command('h'), cmd_shift());
    h.click("request-history-clear");
    assert_eq!(h.rt.state.request_history.len(), 0);
    assert!(h.has("notice-action"), "the toast offers Undo");
    h.click("notice-action");
    assert_eq!(h.rt.state.request_history.len(), 2);
}

#[test]
fn request_history_arrows_scroll_the_selected_row_into_view() {
    let mut h = Harness::with_ok_reply();
    for i in 0..15u64 {
        h.rt.state.request_history.push(
            crate::request_history::Entry::new(
                i,
                Request {
                    name: format!("request {i}"),
                    method: Method::Get,
                    url: format!("https://a.test/{i}"),
                    ..Request::default()
                },
                200,
                Vec::new(),
                String::new(),
                5,
            ),
            100,
        );
    }
    h.rt.state.request_history_open = true;
    h.rt.invalidate();
    h.settle();
    for _ in 0..15 {
        h.press(Key::Down, Mods::default());
    }
    h.run_frames(90);
    let selected = h.rt.state.request_history_selected.unwrap();
    assert_eq!(selected, 14);
    let list = rect_of(&mut h, "request-history-list");
    let row = rect_of(&mut h, &format!("request-history-row-{selected}"));
    assert!(
        row[1] >= list[1] - 0.5 && row[1] + row[3] <= list[1] + list[3] + 0.5,
        "the selected row is inside the list viewport: row {row:?} vs list {list:?}"
    );
}

#[test]
fn enter_reopens_selected_history_row() {
    let mut h = Harness::with_ok_reply();
    for url in ["example.com/first", "example.com/second"] {
        h.chord('l');
        h.type_text(url);
        h.press(Key::Enter, cmd());
    }
    h.press(Key::Command('h'), cmd_shift());
    h.press(Key::Down, Mods::default());
    h.press(Key::Enter, Mods::default());
    assert!(!h.has("request-history"));
    assert_eq!(h.rt.state.url.text, "https://example.com/first");
}

#[test]
fn reopening_from_the_global_request_history_restores_the_response() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    for _ in 0..2 {
        h.chord('l');
        h.press(Key::Enter, cmd());
    }
    h.press(Key::Command('h'), cmd_shift());
    assert!(h.has("request-history"));
    h.press(Key::Enter, Mods::default());
    assert!(!h.has("request-history"));
    assert_eq!(h.rt.state.url.text, "https://a.test/ping");
    assert!(
        h.rt.state.reply().is_some(),
        "the stored response comes back"
    );
}

#[test]
fn standard_editor_keys_work_in_the_body_editor() {
    let mut h = empty_raw_body_editor();
    h.rt.state.draft.body.raw.replace_text("one two\nthree");
    h.rt.invalidate();
    h.settle();
    let cmd = Mods {
        cmd: true,
        logo: true,
        ..Mods::default()
    };
    let cmd_shift = Mods { shift: true, ..cmd };
    let edit = |h: &mut Harness| h.rt.state.draft.body.raw.range();

    h.rt.state.draft.body.raw.set_caret(4);
    h.press(Key::Command('a'), cmd);
    assert_eq!(edit(&mut h), (0, 13), "cmd+A selects all");

    h.rt.state.draft.body.raw.set_caret(4);
    h.press(
        Key::Left,
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    assert_eq!(edit(&mut h), (0, 0), "option+left moves by a word");

    h.rt.state.draft.body.raw.set_caret(4);
    h.press(
        Key::Right,
        Mods {
            alt: true,
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(edit(&mut h), (4, 7), "option+shift+right extends by a word");

    h.rt.state.draft.body.raw.set_caret(1);
    h.press(Key::Right, cmd);
    assert_eq!(edit(&mut h), (7, 7), "cmd+right goes to the line end");

    h.rt.state.draft.body.raw.set_caret(5);
    h.press(Key::Left, cmd);
    assert_eq!(edit(&mut h), (0, 0), "cmd+left goes to the line start");

    h.rt.state.draft.body.raw.set_caret(5);
    h.press(Key::Left, cmd_shift);
    assert_eq!(
        edit(&mut h),
        (0, 5),
        "shift+cmd+left selects to the line start"
    );

    h.rt.state.draft.body.raw.replace_text("ab");
    h.rt.state.draft.body.raw.set_caret(2);
    h.rt.invalidate();
    h.settle();
    h.type_text("x");
    assert_eq!(h.rt.state.draft.body.raw.text, "abx");
    h.press(Key::Command('z'), cmd);
    assert_eq!(h.rt.state.draft.body.raw.text, "ab", "cmd+Z undoes");
    h.press(Key::Command('z'), cmd_shift);
    assert_eq!(h.rt.state.draft.body.raw.text, "abx", "shift+cmd+Z redoes");
}

#[test]
fn closing_find_returns_focus_to_the_element_it_opened_from() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.outcome = Some(Outcome::Done(Box::new(scenes::sample_reply())));
    h.rt.invalidate();
    h.settle();

    for _ in 0..60 {
        if h.focused_key().as_deref() == Some("body") {
            break;
        }
        h.press(Key::Tab, Mods::default());
    }
    assert_eq!(h.focused_key().as_deref(), Some("body"));
    h.chord('f');
    assert_eq!(h.focused_key().as_deref(), Some("response-find-input"));
    h.press(Key::Escape, Mods::default());
    assert_eq!(
        h.focused_key().as_deref(),
        Some("body"),
        "closing find hands focus back to the body it opened from"
    );

    h.chord('l');
    assert_eq!(h.focused_key().as_deref(), Some("url"));
    h.chord('f');
    h.press(Key::Escape, Mods::default());
    assert_eq!(
        h.focused_key().as_deref(),
        Some("url"),
        "a text field gets focus back too"
    );
}

#[test]
fn cmd_backspace_after_find_does_not_delete_the_sidebar_selection() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.rt.state.outcome = Some(Outcome::Done(Box::new(scenes::sample_reply())));
    h.click("Scratch/ping.toml");
    assert!(h.rt.state.sidebar.cursor().is_some());
    h.chord('l');
    h.chord('f');
    h.press(Key::Escape, Mods::default());
    h.press(Key::Backspace, cmd());
    assert!(
        dir.path().join("collections/Scratch/ping.toml").exists(),
        "the request under the sidebar cursor survives"
    );

    // Even with nothing focused, the sidebar must own the keys before Delete acts.
    h.rt.update(|_, tx| tx.blur());
    h.settle();
    h.press(Key::Backspace, cmd());
    assert!(
        dir.path().join("collections/Scratch/ping.toml").exists(),
        "an unfocused tree does not arm Delete"
    );
}

#[test]
fn tabbing_into_the_tree_then_arrowing_shows_the_cursor_and_enables_copy() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    h.rt.update(|s, _| s.sidebar.keys = false);
    h.rt.invalidate();
    h.settle();

    for _ in 0..40 {
        if h.focused_key().as_deref() == Some("sidebar-tree") {
            break;
        }
        h.press(Key::Tab, Mods::default());
    }
    assert_eq!(h.focused_key().as_deref(), Some("sidebar-tree"));

    h.press(Key::Down, Mods::default());
    assert!(h.rt.state.sidebar.keys, "a key in the tree arms its chords");
    h.run_frames(30);
    let cursor = h.rt.state.sidebar.tree.cursor().unwrap().to_string();
    let fill = h
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(cursor.as_str()))
        .expect("the cursor row")
        .fill;
    assert_eq!(
        fill, h.rt.state.theme.hover,
        "the cursor row is drawn once the tree has the keys"
    );
    h.chord('c');
    assert!(
        h.rt.state.sidebar.clipboard.is_some(),
        "⌘C copies the selected row"
    );

    h.press(Key::Function(2), Mods::default());
    assert!(h.rt.state.sidebar.rename.is_some());
    h.press(Key::Escape, Mods::default());
    assert!(h.rt.state.sidebar.rename.is_none());
    assert!(
        h.rt.state.sidebar.keys,
        "leaving rename gives the tree back its keys"
    );
    let before = h.rt.state.sidebar.tree.cursor().unwrap().to_string();
    h.press(Key::Up, Mods::default());
    assert_ne!(h.rt.state.sidebar.tree.cursor().unwrap(), before);
}

#[test]
fn cmd_k_over_the_preferences_sheet_leaves_one_overlay_and_one_escape_closes_it() {
    let mut h = Harness::with_ok_reply();
    h.press(Key::Command(','), cmd());
    assert!(h.has("preferences"));
    h.chord('k');
    assert!(h.has("palette"));
    assert!(
        !h.has("preferences"),
        "the palette closes the sheet instead of stacking on it"
    );
    h.press(Key::Escape, Mods::default());
    assert!(!h.has("palette"));
    assert!(!h.has("preferences"), "one Escape closed the one overlay");
}

#[test]
fn the_popup_stops_taking_enter_once_focus_moves_to_the_url() {
    let mut h = Harness::with_ok_reply();
    h.click("req-tab-body");
    h.click("body-mode-select");
    assert!(h.has("body-mode-menu-content"));
    let mode = h.rt.state.draft.body.mode;

    h.chord('l');
    h.type_text("example.com/popup");
    assert!(
        !h.has("body-mode-menu-content"),
        "Cmd-L closes the menu it left behind"
    );
    h.press(Key::Enter, Mods::default());

    assert_eq!(h.fake.sent().len(), 1, "Enter in the URL sends");
    assert_eq!(
        h.rt.state.draft.body.mode, mode,
        "the menu did not choose a row"
    );
}

#[test]
fn body_and_content_type_menus_take_arrows_enter_and_escape() {
    let mut h = Harness::with_ok_reply();
    h.click("req-tab-body");
    h.click("body-mode-select");
    assert!(h.has("body-mode-menu-content"));
    h.press(Key::Down, Mods::default());
    h.press(Key::Enter, Mods::default());
    assert_eq!(
        h.rt.state.draft.body.mode,
        crate::request_editor::BodyMode::Raw
    );
    assert!(!h.has("body-mode-menu-content"));

    let before = h.rt.state.draft.body.content_type.text.clone();
    h.click("body-content-type-select");
    h.press(Key::Down, Mods::default());
    h.press(Key::Enter, Mods::default());
    assert_ne!(h.rt.state.draft.body.content_type.text, before);
    assert!(!h.has("content-type-menu-content"));

    h.click("body-mode-select");
    h.press(Key::Escape, Mods::default());
    assert!(!h.has("body-mode-menu-content"), "Escape closes the menu");
    h.press(Key::Text(" ".into()), Mods::default());
    assert!(
        h.has("body-mode-menu-content"),
        "Space reopens the menu on the focused trigger"
    );
    h.press(Key::Escape, Mods::default());
}

#[test]
fn header_content_type_menu_takes_arrows_enter_and_escape() {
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
    h.click("header-content-type-suggest-0");
    h.press(Key::Down, Mods::default());
    h.press(Key::Enter, Mods::default());
    assert_eq!(h.rt.state.draft.headers[0].value.text, "application/xml");
    assert_eq!(h.rt.state.content_type_header_menu, None);

    h.click("header-content-type-suggest-0");
    h.press(Key::Escape, Mods::default());
    assert_eq!(h.rt.state.content_type_header_menu, None);
}

#[test]
fn ai_model_menu_takes_arrows_enter_and_escape() {
    let mut h = Harness::with_ok_reply();
    h.chord('j');
    h.click("ai-model-chip");
    h.press(Key::Down, Mods::default());
    h.press(Key::Enter, Mods::default());
    assert_eq!(h.rt.state.ai.model_choice.as_deref(), Some("sonnet"));

    h.click("ai-model-chip");
    h.press(Key::Escape, Mods::default());
    assert!(!h.has("ai-model-menu-content"));
}

#[test]
fn history_menu_takes_arrows_enter_and_escape() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::in_workspace(dir.path());
    open_ping_by_keyboard(&mut h);
    for _ in 0..2 {
        h.chord('l');
        h.press(Key::Enter, cmd());
    }
    h.click("history-chip");
    h.press(Key::Down, Mods::default());
    h.press(Key::Enter, Mods::default());
    assert_eq!(h.rt.state.history.viewing(), Some(1));

    h.click("history-chip");
    h.press(Key::Down, Mods::default());
    h.press(Key::Escape, Mods::default());
    assert!(!h.has("history-menu-content"));
}

#[test]
fn cmd_f_while_open_refocuses_the_query_and_selects_it() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.outcome = Some(Outcome::Done(Box::new(scenes::sample_reply())));
    h.rt.invalidate();
    h.settle();
    h.chord('f');
    h.type_text("Ada");
    h.click("tab-body");
    assert_ne!(h.focused_key().as_deref(), Some("response-find-input"));
    h.chord('f');
    assert_eq!(h.focused_key().as_deref(), Some("response-find-input"));
    assert_eq!(
        (h.rt.state.find.query.anchor, h.rt.state.find.query.focus),
        (0, 3),
        "the whole query is selected, ready to retype"
    );
}

#[test]
fn cmd_g_and_shift_cmd_g_step_matches_after_leaving_the_query() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.outcome = Some(Outcome::Done(Box::new(scenes::sample_reply())));
    h.rt.invalidate();
    h.settle();
    h.chord('f');
    h.type_text("Ada");
    h.press(Key::Enter, Mods::default());
    wait_for(&mut h, |h| {
        h.rt.state.find.results_query.as_deref() == Some("Ada")
    });
    assert_eq!(h.rt.state.find.selected, 0);
    h.click("tab-body");
    h.chord('g');
    assert_eq!(h.rt.state.find.selected, 1, "⌘G goes to the next match");
    h.press(Key::Command('g'), cmd_shift());
    assert_eq!(h.rt.state.find.selected, 0, "⇧⌘G goes back");
}

#[test]
fn sending_and_response_status_are_live_regions() {
    let mut h = Harness::new(FakeTransport::deferred());
    send_sample(&mut h);
    assert!(h.rt.state.is_sending());
    let tree = h.rt.accessibility_json();
    let sending = a11y_node(&tree, "sending-status").expect("the sending status is exposed");
    assert_eq!(sending["role"], "status");
    assert!(
        a11y_states(sending).contains(&"live-polite"),
        "the sending row is a polite live region: {sending}"
    );
    assert!(
        a11y_node(sending, "sending-elapsed").is_none(),
        "the ticking elapsed time stays out of the live region"
    );

    h.fake.complete(Ok(scenes::sample_reply()));
    h.settle();
    let tree = h.rt.accessibility_json();
    let status = a11y_node(&tree, "status-row").expect("the response status row is exposed");
    assert_eq!(status["role"], "status");
    assert_eq!(status["name"], "Response: 200 OK");
}

#[test]
fn the_ai_status_is_a_live_region() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.ai.open = true;
    h.rt.state.ai.status = Some(crate::ai::AiStatus::Thinking);
    h.rt.invalidate();
    h.settle();
    let tree = h.rt.accessibility_json();
    let status = a11y_node(&tree, "ai-status").expect("the AI status is exposed");
    assert_eq!(status["role"], "status");
    assert!(
        a11y_states(status).contains(&"live-polite"),
        "Thinking… is announced politely: {status}"
    );
}

#[test]
fn the_palette_input_points_at_the_selected_option() {
    let mut h = Harness::with_ok_reply();
    h.chord('k');
    h.type_text("tab");
    let tree = h.rt.accessibility_json();
    let input = a11y_node(&tree, "palette-input").expect("the palette input is exposed");
    assert_eq!(
        input["activeDescendant"], "palette-row-0",
        "the input names the highlighted option: {input}"
    );
    let option = a11y_node(&tree, "palette-row-0").expect("the selected option is exposed");
    assert_eq!(option["role"], "list-box-option");
    assert!(
        a11y_states(option).contains(&"selected"),
        "the highlighted option reports itself selected: {option}"
    );
}

#[test]
fn enter_on_a_focused_history_row_reopens_it() {
    let mut h = Harness::with_ok_reply();
    for url in ["example.com/first", "example.com/second"] {
        h.chord('l');
        h.type_text(url);
        h.press(Key::Enter, cmd());
    }
    h.press(Key::Command('h'), cmd_shift());
    assert!(h.has("request-history"));
    // The search field starts focused; Tab enters the highlighted row.
    h.press(Key::Tab, Mods::default());
    assert_eq!(h.focused_key().as_deref(), Some("request-history-row-0"));
    let tree = h.rt.accessibility_json();
    let row = a11y_node(&tree, "request-history-row-0").expect("the row is exposed");
    assert!(
        a11y_states(row).contains(&"selected"),
        "the highlighted row reports itself selected: {row}"
    );
    h.press(Key::Enter, Mods::default());
    assert!(!h.has("request-history"), "Enter on the row reopens it");
    assert_eq!(h.rt.state.url.text, "https://example.com/second");
}

#[test]
fn tab_rows_rove_with_arrows_and_tab_leaves_the_group() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    for _ in 0..80 {
        if h.focused_key().as_deref() == Some("tab-body") {
            break;
        }
        h.press(Key::Tab, Mods::default());
    }
    assert_eq!(h.focused_key().as_deref(), Some("tab-body"));
    h.press(Key::Right, Mods::default());
    assert_eq!(
        h.focused_key().as_deref(),
        Some("tab-headers"),
        "Right roves inside the tablist"
    );
    h.press(Key::Tab, Mods::default());
    let left = h.focused_key();
    assert!(
        !left.as_deref().is_some_and(|key| key.starts_with("tab-"))
            && left.as_deref() != Some("wrap-toggle"),
        "Tab leaves the group even past its trailing actions, got {left:?}"
    );
}

#[test]
fn environment_radios_rove_with_arrows() {
    let mut h = Harness::with_ok_reply();
    two_environments(&mut h);
    h.press(Key::Command('e'), cmd());
    for _ in 0..60 {
        if h.focused_key().as_deref() == Some("environment-row-Local") {
            break;
        }
        h.press(Key::Tab, Mods::default());
    }
    assert_eq!(h.focused_key().as_deref(), Some("environment-row-Local"));
    h.press(Key::Down, Mods::default());
    assert_eq!(h.focused_key().as_deref(), Some("environment-row-Staging"));
    assert_eq!(
        h.rt.state.environments.active.as_deref(),
        Some("Staging"),
        "a radio chooses itself when focused"
    );
}

#[test]
fn tab_reaches_a_fold_marker_and_space_toggles_it() {
    let mut h = Harness::with_ok_reply();
    send_sample(&mut h);
    for _ in 0..200 {
        if h.focused_key().as_deref() == Some("fold-0") {
            break;
        }
        h.press(Key::Tab, Mods::default());
    }
    assert_eq!(h.focused_key().as_deref(), Some("fold-0"));
    let lines = h.rt.state.reply().expect("a reply").lines.clone();
    assert_eq!(h.rt.state.folds.snapshot_for(&lines).len(), 0);
    h.press(Key::Text(" ".into()), Mods::default());
    assert_eq!(
        h.rt.state.folds.snapshot_for(&lines).len(),
        1,
        "Space folds the block under the focused marker"
    );
}

#[test]
fn the_palette_offers_showing_the_previous_response() {
    let mut h = Harness::with_ok_reply();
    h.rt.state.previous = Some(scenes::sample_reply());
    h.rt.invalidate();
    h.settle();
    h.chord('k');
    h.type_text("previous response");
    assert!(h.any_text_contains("Show previous response"));

    h.rt.state.previous = None;
    h.rt.update(|s, tx| {
        effects::dispatch(s, crate::state::Action::PaletteReset, tx);
    });
    h.settle();
    assert!(
        !h.any_text_contains("Show previous response"),
        "without a previous reply the command is not offered"
    );
}

#[test]
fn the_palette_offers_both_panel_width_resets() {
    let mut h = Harness::with_ok_reply();
    h.chord('k');
    h.type_text("reset");
    assert!(h.any_text_contains("Reset sidebar width"));
    assert!(h.any_text_contains("Reset AI panel width"));
}

#[test]
fn a_focused_toast_action_survives_the_timeout() {
    let mut h = Harness::with_ok_reply();
    scenes::toast_undo(&mut h.rt.state);
    h.rt.invalidate();
    h.settle();
    for _ in 0..100 {
        if h.focused_key().as_deref() == Some("notice-action") {
            break;
        }
        h.press(Key::Tab, Mods::default());
    }
    assert_eq!(h.focused_key().as_deref(), Some("notice-action"));
    h.rt.update(|s, tx| {
        effects::dispatch(s, crate::state::Action::Tick(9_999_999_999.0), tx);
    });
    h.settle();
    assert!(
        h.has("notice-action"),
        "the focused Undo is still mounted past the old deadline"
    );
}
