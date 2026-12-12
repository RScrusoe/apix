//! Sidebar and open-request behavior: the workspace tree, structural edits through
//! `apix-store`, opening a request into the editor, and debounced autosave. Everything here
//! is a plain function of `State`, so it runs the same in the app and in tests.

use std::path::Path;
use std::time::Duration;

use apix_core::Request;
use rune::TextEdit;
use rune_kit::{PaneState, TreeModel};

use crate::history;
use crate::prefs::DEFAULT_SIDEBAR_WIDTH;
use crate::state::{Effect, Outcome, State};
use crate::workspace::{self, Kind, Node, node_id};

pub const AUTOSAVE_DELAY: Duration = Duration::from_millis(600);
const NEW_REQUEST_NAME: &str = "New request";
const NEW_FOLDER_NAME: &str = "New folder";

pub struct Sidebar {
    pub pane: PaneState,
    pub tree: TreeModel<Node>,
    pub loaded: bool,
    /// Set once a frame has been drawn; the tree loads on the next one.
    pub armed: bool,
    /// Id of the row being renamed in place.
    pub rename: Option<String>,
    pub rename_edit: TextEdit,
    pub confirm_delete: Option<String>,
    /// The sidebar took keyboard focus by chord, which rune cannot hand to a tree directly:
    /// window-level arrows drive the tree while nothing else holds focus.
    pub keys: bool,
}

impl Sidebar {
    pub fn new(width: f32) -> Self {
        Self {
            pane: PaneState::new(DEFAULT_SIDEBAR_WIDTH).with_width(width),
            tree: workspace::new_tree(),
            loaded: false,
            armed: false,
            rename: None,
            rename_edit: TextEdit::new(""),
            confirm_delete: None,
            keys: false,
        }
    }

    pub fn cursor(&self) -> Option<&Node> {
        self.tree.cursor().and_then(|id| self.tree.get(id))
    }
}

/// The request in the editor and where it lives on disk.
pub struct OpenRequest {
    pub collection: String,
    pub rel: String,
    /// As last written to (or read from) disk.
    pub saved: Request,
}

impl OpenRequest {
    pub fn id(&self) -> String {
        node_id(&self.collection, &self.rel)
    }
}

pub struct PendingSave {
    seen: Request,
    due: f64,
}

pub fn load_workspace(s: &mut State) {
    let Some(paths) = &s.paths else { return };
    match workspace::load(paths.workspace()) {
        Ok(tree) => {
            s.sidebar.tree = tree;
            if let Some(first) = s.sidebar.tree.visible_id(0).map(str::to_string) {
                s.sidebar.tree.select(&first);
            }
        }
        Err(error) => s.notice = Some(format!("Could not open the workspace: {error}")),
    }
    s.sidebar.loaded = true;
}

pub fn toggle(s: &mut State) {
    cancel_rename(s);
    s.sidebar.pane.toggle();
    s.sidebar.keys = false;
}

pub fn focus(s: &mut State) {
    s.sidebar.pane.set_open(true);
    s.url.focused = false;
    s.sidebar.keys = true;
    if s.sidebar.tree.cursor().is_none()
        && let Some(first) = s.sidebar.tree.visible_id(0).map(str::to_string)
    {
        s.sidebar.tree.select(&first);
    }
}

pub fn set_width(s: &mut State, width: f32) {
    s.sidebar.pane.set_width(width);
}

pub fn open_node(s: &mut State, id: &str) -> Vec<Effect> {
    let Some(node) = s.sidebar.tree.get(id).cloned() else {
        return Vec::new();
    };
    match &node.kind {
        Kind::Request(request) => open_request(s, &node, request),
        Kind::Folder | Kind::Collection => {
            if s.sidebar.tree.has_children(id) {
                s.sidebar.tree.toggle(id);
            }
            Vec::new()
        }
    }
}

fn open_request(s: &mut State, node: &Node, request: &Request) -> Vec<Effect> {
    if s.open.as_ref().is_some_and(|open| open.id() == node.id()) {
        return Vec::new();
    }
    flush_autosave(s);
    let mut effects = Vec::new();
    if s.is_sending() {
        effects.extend(crate::state::cancel(s));
    }
    s.method = request.method.clone();
    s.url = TextEdit::new(&request.url);
    s.open = Some(OpenRequest {
        collection: node.collection.clone(),
        rel: node.rel.clone(),
        saved: request.clone(),
    });
    s.sidebar.tree.select(&node.id());
    s.autosave = None;
    s.outcome = None;
    s.history = s
        .paths
        .as_ref()
        .map(|paths| history::load(&paths.history_file(&node.collection, &node.rel)))
        .unwrap_or_default();
    if let Some(entry) = s.history.show_newest() {
        s.outcome = Some(Outcome::Done(Box::new(entry.reply.clone())));
    }
    effects
}

pub fn new_request(s: &mut State) {
    let draft = Request {
        name: NEW_REQUEST_NAME.into(),
        ..Request::default()
    };
    create(s, |paths_dir, container| {
        apix_store::create_request(paths_dir, Path::new(container), &draft)
    });
}

pub fn new_folder(s: &mut State) {
    create(s, |dir, container| {
        apix_store::create_folder(dir, Path::new(container), NEW_FOLDER_NAME)
    });
}

fn create(
    s: &mut State,
    make: impl Fn(&Path, &str) -> Result<std::path::PathBuf, apix_store::StoreError>,
) {
    let Some(target) = creation_target(s) else {
        s.notice = Some("No collection to add to".into());
        return;
    };
    let Some(paths) = s.paths.clone() else { return };
    flush_autosave(s);
    match make(&paths.collection_dir(&target.collection), &target.container) {
        Ok(rel) => {
            let id = node_id(&target.collection, &rel.to_string_lossy());
            reload_tree(s, Some(&id));
            s.sidebar.tree.expand_to(&id);
            open_node(s, &id);
            begin_rename(s);
        }
        Err(error) => s.notice = Some(format!("Could not create: {error}")),
    }
}

struct Target {
    collection: String,
    container: String,
}

fn creation_target(s: &State) -> Option<Target> {
    let node = s.sidebar.cursor().or_else(|| {
        let first = s.sidebar.tree.children(None).next()?;
        s.sidebar.tree.get(first)
    })?;
    Some(Target {
        collection: node.collection.clone(),
        container: node.container_rel(),
    })
}

pub fn begin_rename(s: &mut State) {
    let Some(node) = s.sidebar.cursor().filter(|n| n.kind != Kind::Collection) else {
        s.notice = Some("Collections cannot be renamed yet".into());
        return;
    };
    let (id, name) = (node.id(), node.name.clone());
    s.sidebar.rename_edit = TextEdit::new(&name);
    let end = name.len();
    s.sidebar.rename_edit.set_selection(0, end);
    s.sidebar.rename_edit.focused = true;
    s.sidebar.rename = Some(id);
    s.sidebar.keys = false;
}

pub fn cancel_rename(s: &mut State) {
    s.sidebar.rename = None;
    s.sidebar.rename_edit.focused = false;
}

pub fn commit_rename(s: &mut State) {
    let Some(id) = s.sidebar.rename.take() else {
        return;
    };
    s.sidebar.rename_edit.focused = false;
    let new_name = s.sidebar.rename_edit.text.trim().to_string();
    let (Some(node), Some(paths)) = (s.sidebar.tree.get(&id).cloned(), s.paths.clone()) else {
        return;
    };
    if new_name.is_empty() || new_name == node.name {
        return;
    }
    flush_autosave(s);
    let dir = paths.collection_dir(&node.collection);
    match apix_store::rename(&dir, Path::new(&node.rel), &new_name) {
        Ok(new_rel) => {
            let new_rel = new_rel.to_string_lossy().replace('\\', "/");
            relocate_history(s, &node, &new_rel);
            follow_open_request(s, &node, &new_rel, &new_name);
            reload_tree(s, Some(&node_id(&node.collection, &new_rel)));
        }
        Err(error) => s.notice = Some(format!("Could not rename: {error}")),
    }
}

fn relocate_history(s: &State, node: &Node, new_rel: &str) {
    let Some(paths) = &s.paths else { return };
    let (from, to) = if node.is_request() {
        (
            paths.history_file(&node.collection, &node.rel),
            paths.history_file(&node.collection, new_rel),
        )
    } else {
        (
            paths.history_dir(&node.collection, &node.rel),
            paths.history_dir(&node.collection, new_rel),
        )
    };
    let _ = history::relocate(&from, &to);
}

/// The open request keeps its place when it, or a folder above it, is renamed.
fn follow_open_request(s: &mut State, node: &Node, new_rel: &str, new_name: &str) {
    let Some(open) = s.open.as_mut().filter(|o| o.collection == node.collection) else {
        return;
    };
    if open.rel == node.rel {
        open.rel = new_rel.to_string();
        open.saved.name = new_name.to_string();
    } else if let Some(rest) = open.rel.strip_prefix(&format!("{}/", node.rel)) {
        open.rel = format!("{new_rel}/{rest}");
    }
}

pub fn begin_delete(s: &mut State) {
    match s.sidebar.cursor() {
        Some(node) if node.kind != Kind::Collection => {
            s.sidebar.confirm_delete = Some(node.id());
        }
        Some(_) => s.notice = Some("Collections cannot be deleted yet".into()),
        None => {}
    }
}

pub fn confirm_delete(s: &mut State) {
    let Some(id) = s.sidebar.confirm_delete.take() else {
        return;
    };
    let (Some(node), Some(paths)) = (s.sidebar.tree.get(&id).cloned(), s.paths.clone()) else {
        return;
    };
    flush_autosave(s);
    let dir = paths.collection_dir(&node.collection);
    if let Err(error) = apix_store::delete(&dir, Path::new(&node.rel)) {
        s.notice = Some(format!("Could not delete: {error}"));
        return;
    }
    let history_path = if node.is_request() {
        paths.history_file(&node.collection, &node.rel)
    } else {
        paths.history_dir(&node.collection, &node.rel)
    };
    let _ = if node.is_request() {
        history::remove(&history_path)
    } else {
        std::fs::remove_dir_all(&history_path)
    };
    let row = s.sidebar.tree.visible_row(&id).unwrap_or(0);
    let was_open = s.open.as_ref().is_some_and(|open| {
        open.collection == node.collection
            && (open.rel == node.rel || open.rel.starts_with(&format!("{}/", node.rel)))
    });
    if was_open {
        s.open = None;
        s.autosave = None;
    }
    reload_tree(s, None);
    let last = s.sidebar.tree.visible_len().saturating_sub(1);
    let neighbor = s.sidebar.tree.visible_id(row.min(last)).map(str::to_string);
    if let Some(id) = neighbor {
        s.sidebar.tree.select(&id);
    }
}

fn all_ids(tree: &TreeModel<Node>) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack: Vec<String> = tree.children(None).map(str::to_string).collect();
    while let Some(id) = stack.pop() {
        stack.extend(tree.children(Some(&id)).map(str::to_string));
        found.push(id);
    }
    found
}

/// Re-reads the workspace after a structural edit, keeping every folder as open or closed as
/// it was.
fn reload_tree(s: &mut State, select: Option<&str>) {
    let Some(paths) = &s.paths else { return };
    let previous: Vec<(String, bool)> = all_ids(&s.sidebar.tree)
        .into_iter()
        .map(|id| {
            let open = s.sidebar.tree.is_expanded(&id);
            (id, open)
        })
        .collect();
    match workspace::load(paths.workspace()) {
        Ok(mut tree) => {
            for (id, open) in previous {
                if tree.contains(&id) {
                    tree.set_expanded(&id, open);
                }
            }
            if let Some(id) = select {
                tree.expand_to(id);
                tree.select(id);
            }
            s.sidebar.tree = tree;
        }
        Err(error) => s.notice = Some(format!("Could not reload the workspace: {error}")),
    }
}

/// What the editor holds, as the request it would save.
pub fn editor_request(s: &State) -> Option<Request> {
    s.open.as_ref().map(|open| Request {
        method: s.method.clone(),
        url: s.url.text.clone(),
        ..open.saved.clone()
    })
}

pub fn flush_autosave(s: &mut State) {
    s.autosave = None;
    let Some(current) = editor_request(s) else {
        return;
    };
    if s.open.as_ref().is_some_and(|open| open.saved != current) {
        save_open(s, current);
    }
}

fn save_open(s: &mut State, request: Request) {
    let (Some(paths), Some(open)) = (&s.paths, &s.open) else {
        return;
    };
    let dir = paths.collection_dir(&open.collection);
    let result = apix_store::save_request(&dir, Path::new(&open.rel), &request);
    let id = open.id();
    match result {
        Ok(()) => {
            if let Some(node) = s.sidebar.tree.get_mut(&id) {
                node.kind = Kind::Request(Box::new(request.clone()));
            }
            if let Some(open) = s.open.as_mut() {
                open.saved = request;
            }
        }
        Err(error) => s.notice = Some(format!("Could not save: {error}")),
    }
}

/// Saves once typing has paused. Each change restarts the wait, and the wait is one
/// scheduled wake, never a repeating timer.
pub fn autosave_tick(s: &mut State, now: f64) -> Vec<Effect> {
    let Some(current) = editor_request(s) else {
        s.autosave = None;
        return Vec::new();
    };
    if s.open.as_ref().is_some_and(|open| open.saved == current) {
        s.autosave = None;
        return Vec::new();
    }
    let wait = AUTOSAVE_DELAY.as_secs_f64();
    match &s.autosave {
        Some(pending) if pending.seen == current => {
            if now + 0.05 >= pending.due {
                s.autosave = None;
                save_open(s, current);
            }
            Vec::new()
        }
        _ => {
            s.autosave = Some(PendingSave {
                seen: current,
                due: now + wait,
            });
            vec![Effect::WakeAfter(AUTOSAVE_DELAY)]
        }
    }
}

/// Whether the tree has anything a person could open.
pub fn is_empty(s: &State) -> bool {
    !workspace::has_requests(&s.sidebar.tree)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CommandId;
    use crate::paths::Paths;
    use crate::scenes;
    use crate::state::{Action, apply};
    use apix_core::Method;
    use tempfile::TempDir;

    fn draft(name: &str, method: Method, url: &str) -> Request {
        Request {
            name: name.into(),
            method,
            url: url.into(),
            ..Request::default()
        }
    }

    /// Scratch/ping.toml (POST), Scratch/users/list.toml (GET), loaded and ready.
    fn loaded() -> (TempDir, State) {
        let dir = TempDir::new().unwrap();
        let paths = Paths::under(dir.path());
        let scratch = paths.collection_dir("Scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        apix_store::create_request(
            &scratch,
            Path::new(""),
            &draft("ping", Method::Post, "https://a.test/ping"),
        )
        .unwrap();
        apix_store::create_folder(&scratch, Path::new(""), "users").unwrap();
        apix_store::create_request(
            &scratch,
            Path::new("users"),
            &draft("list", Method::Get, "https://a.test/users"),
        )
        .unwrap();
        let mut s = State::with_paths(paths);
        load_workspace(&mut s);
        (dir, s)
    }

    fn visible(s: &State) -> Vec<String> {
        (0..s.sidebar.tree.visible_len())
            .filter_map(|row| s.sidebar.tree.visible_id(row).map(str::to_string))
            .collect()
    }

    fn cursor_id(s: &State) -> String {
        s.sidebar.tree.cursor().unwrap().to_string()
    }

    #[test]
    fn loading_selects_the_first_row_and_marks_the_tree_loaded() {
        let (_dir, s) = loaded();
        assert!(s.sidebar.loaded);
        assert_eq!(cursor_id(&s), "Scratch");
        assert!(!is_empty(&s));
    }

    #[test]
    fn a_fresh_workspace_is_seeded_and_reads_as_empty() {
        let dir = TempDir::new().unwrap();
        let mut s = State::with_paths(Paths::under(dir.path()));
        load_workspace(&mut s);
        assert_eq!(visible(&s), vec!["Scratch"]);
        assert!(is_empty(&s));
    }

    #[test]
    fn the_tree_moves_expands_and_collapses_by_key() {
        let (_dir, mut s) = loaded();
        focus(&mut s);
        assert!(s.sidebar.keys);
        s.sidebar.tree.expand_to("Scratch/ping.toml");
        assert!(visible(&s).contains(&"Scratch/ping.toml".to_string()));
        s.sidebar.tree.set_expanded("Scratch", false);
        assert_eq!(visible(&s), vec!["Scratch"]);
        s.sidebar.tree.set_expanded("Scratch", true);
        assert!(visible(&s).len() >= 3);
    }

    #[test]
    fn opening_a_request_fills_the_editor_and_a_folder_toggles() {
        let (_dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        open_node(&mut s, "Scratch/ping.toml");
        assert_eq!(s.method, Method::Post);
        assert_eq!(s.url.text, "https://a.test/ping");
        assert_eq!(s.open.as_ref().unwrap().id(), "Scratch/ping.toml");

        let was = s.sidebar.tree.is_expanded("Scratch/users");
        open_node(&mut s, "Scratch/users");
        assert_ne!(s.sidebar.tree.is_expanded("Scratch/users"), was);
        assert_eq!(s.url.text, "https://a.test/ping", "a folder opens nothing");
    }

    #[test]
    fn a_new_request_lands_in_the_selected_folder_open_and_in_rename() {
        let (_dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/users");
        new_request(&mut s);
        let open = s.open.as_ref().unwrap();
        assert!(open.rel.starts_with("users/"), "created in {}", open.rel);
        assert_eq!(s.sidebar.rename.as_deref(), Some(open.id().as_str()));
        assert_eq!(s.sidebar.rename_edit.text, NEW_REQUEST_NAME);
    }

    #[test]
    fn a_new_request_beside_a_request_goes_to_its_parent() {
        let (_dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/ping.toml");
        new_request(&mut s);
        assert!(!s.open.as_ref().unwrap().rel.contains('/'));
    }

    #[test]
    fn a_new_folder_appears_selected_and_in_rename() {
        let (_dir, mut s) = loaded();
        new_folder(&mut s);
        let id = s.sidebar.rename.clone().unwrap();
        assert_eq!(cursor_id(&s), id);
        assert!(s.sidebar.tree.get(&id).unwrap().kind == Kind::Folder);
    }

    #[test]
    fn renaming_moves_the_file_and_the_history_and_the_open_request_follows() {
        let (dir, mut s) = loaded();
        let paths = Paths::under(dir.path());
        s.sidebar.tree.set_expanded("Scratch", true);
        open_node(&mut s, "Scratch/ping.toml");
        s.history.push(
            crate::history::Entry {
                at: 1,
                reply: scenes::sample_reply(),
                truncated: false,
            },
            5,
        );
        crate::history::save(&paths.history_file("Scratch", "ping.toml"), &s.history).unwrap();

        begin_rename(&mut s);
        s.sidebar.rename_edit = TextEdit::new("pong");
        commit_rename(&mut s);

        let open = s.open.as_ref().unwrap();
        assert_eq!(open.rel, "pong.toml");
        assert_eq!(open.saved.name, "pong");
        assert!(paths.collection_dir("Scratch").join("pong.toml").exists());
        assert!(!paths.history_file("Scratch", "ping.toml").exists());
        assert!(paths.history_file("Scratch", "pong.toml").exists());
        assert_eq!(cursor_id(&s), "Scratch/pong.toml");
        assert!(s.sidebar.rename.is_none());
    }

    #[test]
    fn renaming_a_folder_keeps_an_open_request_inside_it_in_place() {
        let (_dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.set_expanded("Scratch/users", true);
        open_node(&mut s, "Scratch/users/list.toml");
        s.sidebar.tree.select("Scratch/users");
        begin_rename(&mut s);
        s.sidebar.rename_edit = TextEdit::new("people");
        commit_rename(&mut s);
        assert_eq!(s.open.as_ref().unwrap().rel, "people/list.toml");
    }

    #[test]
    fn an_unchanged_or_blank_rename_touches_nothing() {
        let (dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/ping.toml");
        begin_rename(&mut s);
        s.sidebar.rename_edit = TextEdit::new("   ");
        commit_rename(&mut s);
        assert!(dir.path().join("collections/Scratch/ping.toml").exists());
        assert!(s.notice.is_none());
    }

    #[test]
    fn cancelling_a_rename_leaves_the_name() {
        let (_dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/ping.toml");
        begin_rename(&mut s);
        assert!(s.sidebar.rename.is_some());
        cancel_rename(&mut s);
        assert!(s.sidebar.rename.is_none());
        assert_eq!(
            s.sidebar.tree.get("Scratch/ping.toml").unwrap().name,
            "ping"
        );
    }

    #[test]
    fn collections_refuse_rename_and_delete_with_a_notice() {
        let (_dir, mut s) = loaded();
        s.sidebar.tree.select("Scratch");
        begin_rename(&mut s);
        assert!(s.sidebar.rename.is_none() && s.notice.is_some());
        s.notice = None;
        begin_delete(&mut s);
        assert!(s.sidebar.confirm_delete.is_none() && s.notice.is_some());
    }

    #[test]
    fn delete_asks_first_then_removes_file_history_and_selects_a_neighbor() {
        let (dir, mut s) = loaded();
        let paths = Paths::under(dir.path());
        s.sidebar.tree.set_expanded("Scratch", true);
        open_node(&mut s, "Scratch/ping.toml");
        s.history.push(
            crate::history::Entry {
                at: 1,
                reply: scenes::sample_reply(),
                truncated: false,
            },
            5,
        );
        crate::history::save(&paths.history_file("Scratch", "ping.toml"), &s.history).unwrap();

        begin_delete(&mut s);
        assert_eq!(
            s.sidebar.confirm_delete.as_deref(),
            Some("Scratch/ping.toml")
        );
        assert!(paths.collection_dir("Scratch").join("ping.toml").exists());

        confirm_delete(&mut s);
        assert!(!paths.collection_dir("Scratch").join("ping.toml").exists());
        assert!(!paths.history_file("Scratch", "ping.toml").exists());
        assert!(s.open.is_none());
        assert!(s.sidebar.confirm_delete.is_none());
        assert!(s.sidebar.tree.cursor().is_some());
    }

    #[test]
    fn dismiss_cancels_a_pending_delete() {
        let (dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/ping.toml");
        begin_delete(&mut s);
        assert!(s.overlay_open());
        apply(&mut s, Action::Dismiss);
        assert!(s.sidebar.confirm_delete.is_none());
        assert!(dir.path().join("collections/Scratch/ping.toml").exists());
    }

    #[test]
    fn toggling_collapses_and_restores_the_sidebar() {
        let (_dir, mut s) = loaded();
        assert!(s.sidebar.pane.shown_width() > 0.0);
        apply(&mut s, Action::Run(CommandId::ToggleSidebar));
        assert_eq!(s.sidebar.pane.shown_width(), 0.0);
        apply(&mut s, Action::Run(CommandId::ToggleSidebar));
        assert!(s.sidebar.pane.shown_width() > 0.0);
    }

    #[test]
    fn the_sidebar_width_persists_once_the_drag_settles() {
        let (dir, mut s) = loaded();
        apply(&mut s, Action::SidebarWidth(300.0));
        apply(&mut s, Action::SidebarWidthSettled);
        let saved = crate::prefs::Preferences::load(&Paths::under(dir.path()).preferences_file());
        assert_eq!(saved.sidebar_width, s.sidebar.pane.width());
        assert!(saved.sidebar_width > 250.0);
        apply(&mut s, Action::SidebarWidthReset);
        let saved = crate::prefs::Preferences::load(&Paths::under(dir.path()).preferences_file());
        assert_eq!(saved.sidebar_width, crate::prefs::DEFAULT_SIDEBAR_WIDTH);
    }

    #[test]
    fn edits_autosave_once_typing_pauses_and_not_before() {
        let (dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        open_node(&mut s, "Scratch/ping.toml");
        assert!(autosave_tick(&mut s, 1.0).is_empty(), "nothing edited yet");

        s.url = TextEdit::new("https://a.test/changed");
        let effects = autosave_tick(&mut s, 2.0);
        assert!(matches!(effects.as_slice(), [Effect::WakeAfter(d)] if *d == AUTOSAVE_DELAY));
        assert!(autosave_tick(&mut s, 2.2).is_empty());
        let on_disk =
            || std::fs::read_to_string(dir.path().join("collections/Scratch/ping.toml")).unwrap();
        assert!(!on_disk().contains("changed"));

        s.url = TextEdit::new("https://a.test/changed-again");
        autosave_tick(&mut s, 2.5);
        autosave_tick(&mut s, 2.9);
        assert!(
            !on_disk().contains("changed"),
            "each edit restarts the wait"
        );
        autosave_tick(&mut s, 3.2);
        assert!(on_disk().contains("changed-again"));
        assert!(s.autosave.is_none());
    }

    #[test]
    fn opening_another_request_flushes_pending_edits_first() {
        let (dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        open_node(&mut s, "Scratch/ping.toml");
        s.url = TextEdit::new("https://a.test/unsaved");
        autosave_tick(&mut s, 1.0);
        open_node(&mut s, "Scratch/users/list.toml");
        let text =
            std::fs::read_to_string(dir.path().join("collections/Scratch/ping.toml")).unwrap();
        assert!(text.contains("unsaved"));
        assert_eq!(s.url.text, "https://a.test/users");
    }

    #[test]
    fn opening_a_request_loads_its_saved_history_and_shows_the_newest() {
        let (dir, mut s) = loaded();
        let paths = Paths::under(dir.path());
        let mut saved = crate::history::History::default();
        for at in [10, 20] {
            saved.push(
                crate::history::Entry {
                    at,
                    reply: scenes::sample_reply(),
                    truncated: false,
                },
                5,
            );
        }
        crate::history::save(&paths.history_file("Scratch", "ping.toml"), &saved).unwrap();
        s.sidebar.tree.set_expanded("Scratch", true);
        assert!(s.history.is_empty(), "nothing loads before a request opens");
        open_node(&mut s, "Scratch/ping.toml");
        assert_eq!(s.history.len(), 2);
        assert_eq!(s.history.viewing(), Some(0));
        assert!(s.reply().is_some());
    }
}
