//! Open-request tabs. The active tab's session lives in `State`; the others are parked here.
//! Saving and loading a session is a move, never a copy, so no request body or response is
//! duplicated while tabs are switched.

use apix_core::Method;
use rune::TextEdit;

use crate::environment::EnvironmentSet;
use crate::history::History;
use crate::request_editor::{Draft, Tab as RequestTab};
use crate::sidebar::{self, OpenRequest};
use crate::state::{Outcome, ResponseFind, State, Tab};

/// Everything one tab owns that is not shared across the app.
pub struct OpenTab {
    method: Method,
    url: TextEdit,
    draft: Draft,
    request_tab: RequestTab,
    tab: Tab,
    outcome: Option<Outcome>,
    find: ResponseFind,
    open: Option<OpenRequest>,
    history: History,
    environments: EnvironmentSet,
    environment_path: Option<std::path::PathBuf>,
}

impl Default for OpenTab {
    fn default() -> Self {
        Self {
            method: Method::Get,
            url: TextEdit::new(""),
            draft: Draft::default(),
            request_tab: RequestTab::Headers,
            tab: Tab::Body,
            outcome: None,
            find: ResponseFind::default(),
            open: None,
            history: History::default(),
            environments: EnvironmentSet::default(),
            environment_path: None,
        }
    }
}

impl OpenTab {
    /// The chip label of a parked tab.
    pub fn title(&self) -> String {
        match &self.open {
            Some(open) => request_name(&open.rel),
            None => url_title(&self.url.text),
        }
    }

    pub fn method(&self) -> &Method {
        &self.method
    }
}

/// The chip label of the active tab, read from the live session.
pub fn active_title(s: &State) -> String {
    match &s.open {
        Some(open) => request_name(&open.rel),
        None => url_title(&s.url.text),
    }
}

fn request_name(rel: &str) -> String {
    let name = rel.trim_end_matches(".toml");
    let name = name.rsplit('/').next().unwrap_or(name);
    if name.is_empty() {
        "Untitled".to_string()
    } else {
        name.to_string()
    }
}

fn url_title(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return "New request".to_string();
    }
    const MAX: usize = 48;
    let mut short: String = trimmed.chars().take(MAX).collect();
    if trimmed.chars().count() > MAX {
        short.push('…');
    }
    short
}

/// A tab with nothing worth keeping can be reused when a request is opened over it.
fn is_pristine(s: &State) -> bool {
    s.open.is_none() && s.url.text.is_empty() && s.outcome.is_none() && !s.is_sending()
}

fn save_active(s: &mut State) {
    let tab = &mut s.tabs[s.active_tab];
    tab.method = s.method.clone();
    tab.url = s.url.clone();
    tab.draft = std::mem::take(&mut s.draft);
    tab.request_tab = s.request_tab;
    tab.tab = s.tab;
    tab.outcome = s.outcome.take();
    tab.find = std::mem::take(&mut s.find);
    tab.open = s.open.take();
    tab.history = std::mem::take(&mut s.history);
    tab.environments = std::mem::take(&mut s.environments);
    tab.environment_path = s.environment_path.take();
}

fn load_active(s: &mut State) {
    let tab = &mut s.tabs[s.active_tab];
    s.method = tab.method.clone();
    s.url = tab.url.clone();
    s.draft = std::mem::take(&mut tab.draft);
    s.request_tab = tab.request_tab;
    s.tab = tab.tab;
    s.outcome = tab.outcome.take();
    s.find = std::mem::take(&mut tab.find);
    s.open = tab.open.take();
    s.history = std::mem::take(&mut tab.history);
    s.environments = std::mem::take(&mut tab.environments);
    s.environment_path = tab.environment_path.take();
    s.autosave = None;
}

/// Opens a fresh tab next to the active one. The old session is parked, pending edits included.
pub fn new_tab(s: &mut State) {
    sidebar::flush_autosave(s);
    save_active(s);
    s.tabs.push(OpenTab::default());
    s.active_tab = s.tabs.len() - 1;
    load_active(s);
}

/// Switches to `index`. Refused while a request is in flight: its reply belongs to this tab.
pub fn select(s: &mut State, index: usize) -> bool {
    if index == s.active_tab || index >= s.tabs.len() || s.is_sending() {
        return false;
    }
    sidebar::flush_autosave(s);
    save_active(s);
    s.active_tab = index;
    load_active(s);
    true
}

/// Next (`forward`) or previous tab, wrapping around.
pub fn cycle(s: &mut State, forward: bool) -> bool {
    let count = s.tabs.len();
    if count < 2 {
        return false;
    }
    let index = if forward {
        (s.active_tab + 1) % count
    } else {
        (s.active_tab + count - 1) % count
    };
    select(s, index)
}

/// Closes one tab; the last tab is only emptied, so the strip never disappears.
pub fn close(s: &mut State, index: usize) -> bool {
    if index >= s.tabs.len() || (index == s.active_tab && s.is_sending()) {
        return false;
    }
    sidebar::flush_autosave(s);
    if s.tabs.len() == 1 {
        s.tabs[0] = OpenTab::default();
        s.active_tab = 0;
        load_active(s);
        return true;
    }
    s.tabs.remove(index);
    if index == s.active_tab {
        if s.active_tab >= s.tabs.len() {
            s.active_tab = s.tabs.len() - 1;
        }
        load_active(s);
    } else if index < s.active_tab {
        s.active_tab -= 1;
    }
    true
}

/// Before a request is opened from the sidebar: reuse a pristine tab, focus a tab that
/// already shows it, or make room with a new tab so nothing open is silently replaced.
pub fn ensure_tab_for_open(s: &mut State, id: &str) {
    if s.open.as_ref().is_some_and(|open| open.id() == id) {
        return;
    }
    let parked = s.tabs.iter().enumerate().position(|(index, tab)| {
        index != s.active_tab && tab.open.as_ref().is_some_and(|open| open.id() == id)
    });
    if let Some(index) = parked {
        select(s, index);
        return;
    }
    if !is_pristine(s) {
        new_tab(s);
    }
}
