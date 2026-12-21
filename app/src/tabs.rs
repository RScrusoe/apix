//! Open-request tabs. The active tab's session lives in `State`; the others are parked here.
//! Saving and loading a session is a move, never a copy, so no request body or response is
//! duplicated while tabs are switched.

use apix_core::{Method, Request};
use rune::TextEdit;

use crate::environment::EnvironmentSet;
use crate::history::History;
use crate::request_editor::{self, Draft, Tab as RequestTab};
use crate::sidebar::{self, LoadedRequest, OpenRequest};
use crate::state::{Action, Outcome, ResponseFind, State, Tab, Toast};
use crate::transport::Reply;

/// How many closed tabs ⌘⇧T can bring back, newest last.
const CLOSED_KEPT: usize = 10;

/// Everything one tab owns that is not shared across the app.
pub struct OpenTab {
    method: Method,
    url: TextEdit,
    draft: Draft,
    request_tab: RequestTab,
    tab: Tab,
    outcome: Option<Outcome>,
    previous: Option<Reply>,
    find: ResponseFind,
    open: Option<OpenRequest>,
    /// The open-request load this tab is waiting for; a delivery with another value is stale.
    generation: u64,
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
            previous: None,
            find: ResponseFind::default(),
            open: None,
            generation: 0,
            history: History::default(),
            environments: EnvironmentSet::default(),
            environment_path: None,
        }
    }
}

impl OpenTab {
    /// What this parked tab shows in the strip: its URL and its saved request, if any.
    pub fn identity(&self) -> TabIdentity<'_> {
        TabIdentity {
            method: &self.method,
            url: &self.url.text,
            saved_name: self.open.as_ref().map(shown_name),
        }
    }

    pub fn method(&self) -> &Method {
        &self.method
    }

    /// Keeps what ⌘⇧T reopens (the request and its edits) and drops the response, which can
    /// be large, so closed tabs never grow the idle footprint.
    fn forget_response(&mut self) {
        self.outcome = None;
        self.previous = None;
        self.find = ResponseFind::default();
        self.history = History::default();
    }

    /// A cheap stand-in for `dirty`, for the tab chip drawn every frame: a parked tab bound
    /// to a file was flushed before it was parked, so only unbound ones can hold edits.
    pub fn unsaved(&self) -> bool {
        self.open.is_none() && base_unsaved(&self.draft, &self.method, &self.url.text)
    }

    /// Whether this parked tab holds edits its saved request does not have.
    pub fn dirty(&self) -> bool {
        match &self.open {
            Some(open) => {
                request_editor::request_with_draft(
                    &open.saved,
                    &self.draft,
                    &self.method,
                    &self.url.text,
                ) != open.saved
            }
            None => {
                let empty = Request::default();
                request_editor::request_with_draft(
                    &empty,
                    &self.draft,
                    &self.method,
                    &self.url.text,
                ) != empty
            }
        }
    }
}

/// Whether an unbound tab has anything worth keeping: a method, URL, headers, auth or body.
fn base_unsaved(draft: &Draft, method: &Method, url: &str) -> bool {
    let headers = draft
        .headers
        .iter()
        .any(|field| !field.name.text.trim().is_empty() || !field.value.text.trim().is_empty());
    let params = draft
        .params
        .iter()
        .any(|field| !field.name.text.is_empty() || !field.value.text.is_empty())
        || draft
            .path_params
            .iter()
            .any(|field| !field.value.text.is_empty());
    let auth = match draft.auth.kind {
        request_editor::AuthKind::None => false,
        request_editor::AuthKind::Bearer => !draft.auth.token.text.is_empty(),
        request_editor::AuthKind::Basic | request_editor::AuthKind::Digest => {
            !draft.auth.username.text.is_empty() || !draft.auth.password.text.is_empty()
        }
        request_editor::AuthKind::ApiKey => {
            !draft.auth.key.text.is_empty() || !draft.auth.value.text.is_empty()
        }
        request_editor::AuthKind::Jwt => !draft.auth.jwt_secret.text.is_empty(),
        request_editor::AuthKind::Cookie => !draft.auth.cookie.text.is_empty(),
    };
    let body = match draft.body.mode {
        request_editor::BodyMode::None => false,
        request_editor::BodyMode::Raw => !draft.body.raw.text.is_empty(),
        request_editor::BodyMode::Graphql => !draft.body.graphql_query.text.is_empty(),
        request_editor::BodyMode::Form => draft
            .body
            .form
            .iter()
            .any(|field| !field.name.text.is_empty() || !field.value.text.is_empty()),
        request_editor::BodyMode::Multipart => draft
            .body
            .parts
            .iter()
            .any(|part| !part.name.text.is_empty() || !part.value.text.is_empty()),
        request_editor::BodyMode::Binary => !draft.body.binary_path.text.is_empty(),
    };
    *method != Method::Get
        || !url.trim().is_empty()
        || headers
        || params
        || auth
        || body
        || draft.body.mode != request_editor::BodyMode::None
}

/// Cheap unsaved check for the active chip: a bound tab's pending edits are the autosave
/// queue, an unbound one's are its content.
pub fn active_unsaved(s: &State) -> bool {
    if s.open.is_some() {
        s.autosave.is_some()
    } else {
        base_unsaved(&s.draft, &s.method, &s.url.text)
    }
}

/// Whether the active tab holds edits its saved request does not have.
pub fn active_dirty(s: &State) -> bool {
    match &s.open {
        Some(open) => {
            request_editor::request_with_draft(&open.saved, &s.draft, &s.method, &s.url.text)
                != open.saved
        }
        None => {
            let empty = Request::default();
            request_editor::request_with_draft(&empty, &s.draft, &s.method, &s.url.text) != empty
        }
    }
}

/// The request's own name, as the sidebar shows it; its file path when it has none.
fn shown_name(open: &OpenRequest) -> &str {
    let name = open.saved.name.trim();
    if name.is_empty() { &open.rel } else { name }
}

/// The identity of the active tab, read from the live session.
pub fn active_identity(s: &State) -> TabIdentity<'_> {
    TabIdentity {
        method: &s.method,
        url: &s.url.text,
        saved_name: s.open.as_ref().map(shown_name),
    }
}

/// A default name for an unsaved request being written to the workspace.
pub fn active_title(s: &State) -> String {
    match &s.open {
        Some(open) => request_name(&open.rel),
        None => url_title(&s.url.text),
    }
}

/// What one tab shows in the strip, before duplicates are told apart.
pub struct TabIdentity<'a> {
    pub method: &'a Method,
    pub url: &'a str,
    pub saved_name: Option<&'a str>,
}

impl TabIdentity<'_> {
    /// The full title for accessibility: the method, then what the chip shows beside it.
    pub fn label(&self, title: &str) -> String {
        format!("{} {title}", self.method.as_str())
    }
}

/// The visible title of every tab, in strip order. Two tabs that would read the same get
/// their host appended, so a path alone never hides which server it points at.
pub fn titles(tabs: &[TabIdentity<'_>]) -> Vec<String> {
    let base: Vec<String> = tabs.iter().map(base_title).collect();
    base.iter()
        .enumerate()
        .map(|(index, title)| {
            // The chip shows the method beside the title, so only tabs that read the same with
            // their method need the host to tell them apart.
            let shared = base
                .iter()
                .zip(tabs)
                .filter(|(other, tab)| *other == title && tab.method == tabs[index].method)
                .count()
                > 1;
            match host(tabs[index].url) {
                Some(host) if shared => format!("{title} · {host}"),
                _ => title.clone(),
            }
        })
        .collect()
}

fn base_title(tab: &TabIdentity<'_>) -> String {
    if let Some(rel) = tab.saved_name {
        return request_name(rel);
    }
    match url_parts(tab.url) {
        Some(parts) => path_title(parts.path),
        None => url_title(tab.url),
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

struct UrlParts<'a> {
    host: &'a str,
    path: &'a str,
}

fn url_parts(url: &str) -> Option<UrlParts<'_>> {
    let (_, rest) = url.trim().split_once("://")?;
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let (authority, path) = match rest.find('/') {
        Some(index) => rest.split_at(index),
        None => (rest, ""),
    };
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if host.is_empty() {
        return None;
    }
    Some(UrlParts { host, path })
}

fn host(url: &str) -> Option<&str> {
    url_parts(url).map(|parts| parts.host)
}

/// The last two path segments, so a tab says `v1/users` rather than the whole URL.
fn path_title(path: &str) -> String {
    let segments: Vec<&str> = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    let tail = match segments.as_slice() {
        [] => "/".to_string(),
        [only] => (*only).to_string(),
        [.., parent, last] => format!("{parent}/{last}"),
    };
    shorten_middle(&tail, crate::theme::request_editor::TAB_TITLE_MAX_CHARS)
}

/// Shortens `text` to `max` characters, keeping both ends and eliding the middle.
fn shorten_middle(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max || max < 2 {
        return text.to_string();
    }
    let keep = max - 1;
    let front = keep.div_ceil(2);
    let back = keep - front;
    let mut short: String = chars[..front].iter().collect();
    short.push('…');
    short.extend(chars[chars.len() - back..].iter());
    short
}

/// A tab with nothing worth keeping can be reused when a request is opened over it.
fn is_pristine(s: &State) -> bool {
    s.open.is_none() && !active_dirty(s) && s.outcome.is_none() && !s.is_sending()
}

fn save_active(s: &mut State) {
    let tab = &mut s.tabs[s.active_tab];
    tab.method = s.method.clone();
    tab.url = s.url.clone();
    tab.draft = std::mem::take(&mut s.draft);
    tab.request_tab = s.request_tab;
    tab.tab = s.tab;
    tab.outcome = s.outcome.take();
    tab.previous = s.previous.take();
    tab.find = std::mem::take(&mut s.find);
    tab.open = s.open.take();
    tab.generation = s.open_generation;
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
    s.previous = tab.previous.take();
    s.previous_open = false;
    s.find = std::mem::take(&mut tab.find);
    s.open = tab.open.take();
    s.open_generation = tab.generation;
    s.history = std::mem::take(&mut tab.history);
    s.environments = std::mem::take(&mut tab.environments);
    s.environment_path = tab.environment_path.take();
    s.autosave = None;
}

/// Applies an open-request load to the tab that asked for it while it is parked. The tab's
/// fields were moved out of `State` when it was parked, so the delivery lands here instead.
pub fn deliver_parked_request_loaded(s: &mut State, loaded: LoadedRequest) -> bool {
    let Some(tab) = s
        .tabs
        .iter_mut()
        .find(|tab| tab.generation == loaded.generation && tab.open.is_some())
    else {
        return false;
    };
    if tab.draft.body.same_content(&loaded.baseline_body) {
        tab.draft.body = loaded.draft.body;
    }
    if tab.environments.active.is_none() && tab.environments.environments.is_empty() {
        tab.environments = loaded.environments;
        tab.environment_path = loaded.environment_path;
    }
    tab.history = loaded.history;
    if let Some(entry) = tab.history.show_newest() {
        tab.outcome = Some(Outcome::Done(Box::new(entry.reply())));
    }
    true
}

/// Opens a fresh tab next to the active one. The old session is parked, pending edits included.
pub fn new_tab(s: &mut State) {
    sidebar::flush_autosave(s);
    save_active(s);
    s.tabs.push(OpenTab::default());
    s.active_tab = s.tabs.len() - 1;
    load_active(s);
    s.sidebar.keys = false;
    s.url.focused = true;
}

/// Copies the active tab right after it. A saved tab is duplicated as its own saved copy;
/// an unsaved one stays unsaved. The response is not copied.
pub fn duplicate(s: &mut State) {
    sidebar::flush_autosave(s);
    let mut copy = OpenTab {
        method: s.method.clone(),
        url: s.url.clone(),
        draft: s.draft.clone(),
        request_tab: s.request_tab,
        tab: s.tab,
        outcome: None,
        previous: None,
        find: ResponseFind::default(),
        open: None,
        generation: 0,
        history: History::default(),
        environments: s.environments.clone(),
        environment_path: s.environment_path.clone(),
    };
    if s.open.is_some() {
        copy.open = sidebar::duplicate_open(s);
    }
    save_active(s);
    s.tabs.insert(s.active_tab + 1, copy);
    s.active_tab += 1;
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

/// Closes one tab; the last tab is only emptied, so the strip never disappears. Every closed
/// tab is kept for ⌘⇧T, and an unsaved one also offers Undo in a toast.
pub fn close(s: &mut State, index: usize) -> bool {
    if index >= s.tabs.len() || (index == s.active_tab && s.is_sending()) {
        return false;
    }
    sidebar::flush_autosave(s);
    if index == s.active_tab {
        save_active(s);
    }
    let mut closed = s.tabs.remove(index);
    let dirty = closed.dirty();
    closed.forget_response();
    s.closed_tabs.push(closed);
    if s.closed_tabs.len() > CLOSED_KEPT {
        s.closed_tabs.remove(0);
    }
    if dirty {
        s.notice =
            Some(Toast::warning("Closed unsaved tab").with_action("Undo", Action::ReopenTab));
    }
    if s.tabs.is_empty() {
        s.tabs.push(OpenTab::default());
        s.active_tab = 0;
        load_active(s);
        return true;
    }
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

/// Brings back the newest closed tab, or selects an open tab for the same request.
pub fn reopen(s: &mut State) -> bool {
    if s.is_sending() {
        return false;
    }
    let Some(tab) = s.closed_tabs.pop() else {
        return false;
    };
    sidebar::flush_autosave(s);
    save_active(s);
    if let Some(id) = tab.open.as_ref().map(OpenRequest::id)
        && let Some(index) = s
            .tabs
            .iter()
            .position(|other| other.open.as_ref().is_some_and(|open| open.id() == id))
    {
        if index != s.active_tab {
            select(s, index);
        }
        return true;
    }
    s.tabs.push(tab);
    s.active_tab = s.tabs.len() - 1;
    load_active(s);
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

/// Applies `f` to the request in the editor and to every parked tab's request, so a rename
/// or a move follows into tabs that are not showing.
pub fn for_each_open(s: &mut State, mut f: impl FnMut(&mut OpenRequest)) {
    if let Some(open) = s.open.as_mut() {
        f(open);
    }
    let active = s.active_tab;
    for (index, tab) in s.tabs.iter_mut().enumerate() {
        if index == active {
            continue;
        }
        if let Some(open) = tab.open.as_mut() {
            f(open);
        }
    }
}

/// Applies `f` to every tab's environment file path, the one in the editor included.
pub fn for_each_environment_path(s: &mut State, mut f: impl FnMut(&mut std::path::PathBuf)) {
    if let Some(path) = s.environment_path.as_mut() {
        f(path);
    }
    let active = s.active_tab;
    for (index, tab) in s.tabs.iter_mut().enumerate() {
        if index == active {
            continue;
        }
        if let Some(path) = tab.environment_path.as_mut() {
            f(path);
        }
    }
}

/// Unbinds the request from the editor and from parked tabs where `affected` says so.
pub fn forget_open(s: &mut State, mut affected: impl FnMut(&OpenRequest) -> bool) {
    if s.open.as_ref().is_some_and(&mut affected) {
        s.open = None;
        s.autosave = None;
    }
    let active = s.active_tab;
    for (index, tab) in s.tabs.iter_mut().enumerate() {
        if index == active {
            continue;
        }
        if tab.open.as_ref().is_some_and(&mut affected) {
            tab.open = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(method: Method, url: &str, saved: Option<&str>) -> String {
        titles(&[TabIdentity {
            method: &method,
            url,
            saved_name: saved,
        }])
        .remove(0)
    }

    #[test]
    fn a_parked_tab_is_dirty_only_when_it_holds_edits() {
        let mut tab = OpenTab::default();
        assert!(!tab.dirty());
        assert!(!tab.unsaved());
        tab.url = TextEdit::new("https://a.test");
        assert!(tab.dirty());
        assert!(tab.unsaved());
        tab.url = TextEdit::new("");
        tab.draft.body.mode = request_editor::BodyMode::Raw;
        tab.draft.body.raw = TextEdit::new("{}");
        assert!(tab.dirty(), "a body-only edit counts");
        assert!(tab.unsaved());
    }

    #[test]
    fn a_bound_tab_is_dirty_until_its_edits_are_saved() {
        let mut s = State {
            open: Some(OpenRequest {
                collection: "Scratch".into(),
                rel: "ping.toml".into(),
                saved: Request::default(),
            }),
            ..State::default()
        };
        assert!(!active_dirty(&s));
        s.url = TextEdit::new("https://a.test");
        assert!(active_dirty(&s));
    }

    #[test]
    fn a_tab_is_titled_by_its_method_and_last_path_segments() {
        let cases: &[(Method, &str, Option<&str>, &str)] = &[
            (
                Method::Get,
                "https://api.example.com/v1/users",
                None,
                "v1/users",
            ),
            (
                Method::Post,
                "https://api.example.com/graphql",
                None,
                "graphql",
            ),
            (Method::Get, "https://api.example.com/a/b/c/d", None, "c/d"),
            (
                Method::Get,
                "https://api.example.com/v1/users?limit=2&expand=orgs",
                None,
                "v1/users",
            ),
            (Method::Get, "https://api.example.com/", None, "/"),
            (Method::Get, "", None, "New request"),
            (Method::Get, "not a url", None, "not a url"),
            (
                Method::Get,
                "https://api.example.com/v1/users",
                Some("Scratch/create-user.toml"),
                "create-user",
            ),
        ];
        for (method, url, saved, expected) in cases {
            assert_eq!(
                title(method.clone(), url, *saved),
                *expected,
                "{method} {url} saved={saved:?}"
            );
        }
    }

    #[test]
    fn a_long_path_is_shortened_in_the_middle() {
        let title = title(
            Method::Get,
            "https://api.example.com/a/very-long-segment-name-here/another-long-one",
            None,
        );
        assert_eq!(title.chars().count(), 28);
        assert_eq!(title, "very-long-segm…ther-long-one");
    }

    #[test]
    fn tabs_that_read_the_same_get_their_host_appended() {
        let method = Method::Get;
        let tabs = [
            TabIdentity {
                method: &method,
                url: "https://api.one.test/v1/users",
                saved_name: None,
            },
            TabIdentity {
                method: &method,
                url: "https://api.two.test/v1/users",
                saved_name: None,
            },
            TabIdentity {
                method: &method,
                url: "https://api.one.test/v1/orders",
                saved_name: None,
            },
        ];
        assert_eq!(
            titles(&tabs),
            vec![
                "v1/users · api.one.test",
                "v1/users · api.two.test",
                "v1/orders",
            ]
        );
    }

    #[test]
    fn a_different_method_is_enough_to_tell_tabs_apart() {
        let (get, post) = (Method::Get, Method::Post);
        let tabs = [
            TabIdentity {
                method: &get,
                url: "https://api.one.test/v1/users",
                saved_name: None,
            },
            TabIdentity {
                method: &post,
                url: "https://api.two.test/v1/users",
                saved_name: None,
            },
        ];
        assert_eq!(titles(&tabs), ["v1/users", "v1/users"]);
    }
}
