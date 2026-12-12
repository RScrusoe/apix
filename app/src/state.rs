//! All UI state and the pure transition `apply`. Side effects are returned as `Effect`s and run
//! by `effects.rs`, so every behavior here is testable without a window.

use std::time::Duration;

use apix_core::{Method, Request};
use apix_http::SendError;
use rune::TextEdit;
use rune_kit::Kit;

use crate::commands::{self, CommandId};
use crate::effects::Runner;
use crate::theme::Theme;
use crate::transport::{Cancel, Reply};

pub const TICK: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Body,
    Headers,
}

pub enum Flight {
    Idle,
    Sending {
        id: u64,
        clock_start: Option<f64>,
        elapsed: f64,
    },
}

pub enum Outcome {
    Done(Box<Reply>),
    Failed(SendError),
}

pub struct Palette {
    pub selected: usize,
}

pub struct State {
    pub theme: Theme,
    pub kit: Kit,
    pub method: Method,
    pub url: TextEdit,
    pub flight: Flight,
    pub next_request_id: u64,
    pub outcome: Option<Outcome>,
    pub tab: Tab,
    pub wrap: bool,
    pub palette: Option<Palette>,
    /// Lives outside `palette` so the input's edit accessor never has to unwrap.
    pub palette_query: TextEdit,
    pub cheat_sheet: bool,
    pub notice: Option<String>,
    pub runner: Option<Runner>,
    pub cancel: Option<Cancel>,
}

impl Default for State {
    fn default() -> Self {
        let theme = Theme::dark();
        Self {
            kit: theme.to_kit(),
            theme,
            method: Method::Get,
            url: TextEdit::new(""),
            flight: Flight::Idle,
            next_request_id: 0,
            outcome: None,
            tab: Tab::Body,
            wrap: false,
            palette: None,
            palette_query: TextEdit::new(""),
            cheat_sheet: false,
            notice: None,
            runner: None,
            cancel: None,
        }
    }
}

// Built once per user action and consumed immediately, so the size of the reply variant is harmless.
#[allow(clippy::large_enum_variant)]
pub enum Action {
    Run(CommandId),
    Completed {
        id: u64,
        result: Result<Reply, SendError>,
    },
    Tick(f64),
    SelectTab(Tab),
    PaletteMove(isize),
    PaletteReset,
    PaletteRunSelected,
    PaletteRun(CommandId),
    Dismiss,
}

pub enum Effect {
    Send { id: u64, request: Request },
    Cancel,
    Copy(String),
    WakeAfter(Duration),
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
        self.palette.is_some() || self.cheat_sheet
    }

    pub fn palette_matches(&self) -> Vec<&'static commands::Command> {
        commands::ranked(&self.palette_query.text)
    }

    fn request(&self) -> Request {
        Request {
            method: self.method.clone(),
            url: normalize_url(&self.url.text),
            ..Request::default()
        }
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

pub fn cycle_method(current: &Method, step: isize) -> Method {
    let common = &Method::COMMON;
    let count = common.len() as isize;
    let from = common
        .iter()
        .position(|method| method == current)
        .map_or(0, |at| at as isize);
    common[(from + step).rem_euclid(count) as usize].clone()
}

pub fn apply(s: &mut State, action: Action) -> Vec<Effect> {
    if !matches!(action, Action::Tick(_)) {
        s.notice = None;
    }
    match action {
        Action::Run(id) => run_command(s, id),
        Action::Completed { id, result } => complete(s, id, result),
        Action::Tick(now) => tick(s, now),
        Action::SelectTab(tab) => {
            s.tab = tab;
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
            Vec::new()
        }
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

fn run_command(s: &mut State, id: CommandId) -> Vec<Effect> {
    match id {
        CommandId::Send => send(s),
        CommandId::Cancel => cancel(s),
        CommandId::FocusUrl => {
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
        CommandId::ToggleWrap => {
            s.wrap = !s.wrap;
            Vec::new()
        }
        CommandId::Find => {
            s.notice = Some("Find in response is coming soon".into());
            Vec::new()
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
    s.next_request_id += 1;
    let id = s.next_request_id;
    s.outcome = None;
    s.flight = Flight::Sending {
        id,
        clock_start: None,
        elapsed: 0.0,
    };
    vec![
        Effect::Send {
            id,
            request: s.request(),
        },
        Effect::WakeAfter(Duration::ZERO),
    ]
}

fn cancel(s: &mut State) -> Vec<Effect> {
    if !s.is_sending() {
        return Vec::new();
    }
    s.flight = Flight::Idle;
    s.outcome = Some(Outcome::Failed(SendError::Cancelled));
    vec![Effect::Cancel]
}

fn complete(s: &mut State, id: u64, result: Result<Reply, SendError>) -> Vec<Effect> {
    let current = matches!(s.flight, Flight::Sending { id: sending, .. } if sending == id);
    if !current {
        return Vec::new();
    }
    s.flight = Flight::Idle;
    s.cancel = None;
    s.outcome = Some(match result {
        Ok(reply) => Outcome::Done(Box::new(reply)),
        Err(error) => Outcome::Failed(error),
    });
    Vec::new()
}

fn tick(s: &mut State, now: f64) -> Vec<Effect> {
    let Flight::Sending {
        clock_start,
        elapsed,
        ..
    } = &mut s.flight
    else {
        return Vec::new();
    };
    let start = *clock_start.get_or_insert(now);
    *elapsed = (now - start).max(0.0);
    vec![Effect::WakeAfter(TICK)]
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
        apply(&mut s, Action::Run(CommandId::ToggleWrap));
        assert!(s.wrap);
        apply(&mut s, Action::Run(CommandId::ToggleWrap));
        assert!(!s.wrap);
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
}
