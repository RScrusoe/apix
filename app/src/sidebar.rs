//! Sidebar and open-request behavior: the workspace tree, structural edits through
//! `apix-store`, opening a request into the editor, and debounced autosave. Everything here
//! is a plain function of `State`, so it runs the same in the app and in tests.

use std::cell::OnceCell;
use std::path::Path;
use std::time::Duration;

use apix_core::Request;
use rune::{PointerPress, TextEdit};
use rune_kit::{PaneState, TreeModel};

use crate::environment::EnvironmentSet;
use crate::history;
use crate::prefs::DEFAULT_SIDEBAR_WIDTH;
use crate::request_editor;
use crate::state::{Effect, State, Toast};
use crate::workspace::{self, Kind, Node, node_id};

pub const AUTOSAVE_DELAY: Duration = Duration::from_millis(600);
const NEW_REQUEST_NAME: &str = "New request";
const NEW_FOLDER_NAME: &str = "New folder";

pub struct Sidebar {
    pub pane: PaneState,
    pub tree: TreeModel<Node>,
    /// A workspace read requested by an edit but not run yet: a burst of edits reads the disk
    /// once, and the first requested selection wins so the row a burst opened stays selected.
    pending_reload: Option<Option<String>>,
    pub loaded: bool,
    /// A workspace read is running on a worker; the frame hook must not start another.
    pub loading: bool,
    /// Identifies the newest workspace read; a worker result with an older value is dropped.
    pub load_generation: u64,
    /// The row to reveal once the newest worker read lands, with its generation.
    reload_select: Option<(u64, String)>,
    /// Set once a frame has been drawn; the tree loads on the next one.
    pub armed: bool,
    /// Id of the row being renamed in place.
    pub rename: Option<String>,
    pub rename_edit: TextEdit,
    /// Rows marked with Shift+arrows; empty means only the cursor row is selected.
    pub marked: Vec<String>,
    pub clipboard: Option<Clipboard>,
    pub context_target: Option<String>,
    pub context_point: Option<PointerPress>,
    pub drag_source: Option<String>,
    pub drag_target: Option<String>,
    /// The visible row under the pointer and where the request would land relative to it.
    pub drag_row: Option<usize>,
    pub drag_side: DropSide,
    /// The pointer during a drag, in window points, so the dragged row can follow it.
    pub drag_point: Option<[f32; 2]>,
    /// The sidebar took keyboard focus by chord, which rune cannot hand to a tree directly:
    /// window-level arrows drive the tree while nothing else holds focus.
    pub keys: bool,
    /// Narrows the tree by name; empty shows everything.
    pub filter: TextEdit,
    /// Every request id in the tree, sorted, built on first use and dropped after a reload:
    /// the palette filters this instead of walking the tree per frame and per arrow key.
    request_ids: OnceCell<Vec<String>>,
}

impl Sidebar {
    pub fn new(width: f32) -> Self {
        Self {
            pane: PaneState::new(DEFAULT_SIDEBAR_WIDTH).with_width(width),
            tree: workspace::new_tree(),
            pending_reload: None,
            loaded: false,
            loading: false,
            load_generation: 0,
            reload_select: None,
            armed: false,
            rename: None,
            rename_edit: TextEdit::new(""),
            marked: Vec::new(),
            clipboard: None,
            context_target: None,
            context_point: None,
            drag_source: None,
            drag_target: None,
            drag_row: None,
            drag_side: DropSide::default(),
            drag_point: None,
            keys: false,
            filter: TextEdit::new(""),
            request_ids: OnceCell::new(),
        }
    }

    /// Every request id in the tree, depth first and sorted, whether or not its folder is
    /// open. Cached until the tree is replaced.
    pub fn request_ids(&self) -> &[String] {
        self.request_ids.get_or_init(|| {
            let mut ids: Vec<String> = self
                .tree
                .children(None)
                .flat_map(|root| self.tree.subtree(root))
                .filter(|node| node.is_request())
                .map(|node| node.id())
                .collect();
            ids.sort();
            ids
        })
    }

    /// Swaps in a freshly read tree, dropping the cached request list with it.
    pub fn replace_tree(&mut self, tree: TreeModel<Node>) {
        self.tree = tree;
        self.request_ids.take();
    }

    pub fn cursor(&self) -> Option<&Node> {
        self.tree.cursor().and_then(|id| self.tree.get(id))
    }

    /// Marked rows when there are any, else the cursor row.
    pub fn selection(&self) -> Vec<String> {
        if !self.marked.is_empty() {
            return self.marked.clone();
        }
        self.tree
            .cursor()
            .map(|id| vec![id.to_string()])
            .unwrap_or_default()
    }

    /// Queues a read; the first selection wins so a burst keeps the row it opened first.
    fn request_reload(&mut self, select: Option<&str>) {
        if self.pending_reload.is_none() {
            self.pending_reload = Some(select.map(str::to_string));
        }
    }

    fn take_reload(&mut self) -> Option<Option<String>> {
        self.pending_reload.take()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Clipboard {
    Copy(Vec<String>),
    Cut(Vec<String>),
}

impl Clipboard {
    pub fn ids(&self) -> &[String] {
        match self {
            Self::Copy(ids) | Self::Cut(ids) => ids,
        }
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
    /// The state revision `seen` was read at, so an unchanged frame only checks the deadline.
    revision: u64,
    due: f64,
}

/// Reads the workspace on a worker; the tree arrives through the delivery hook. Without a
/// runner (unit tests, scenes) the read happens here, exactly as before.
pub fn load_workspace(s: &mut State) -> Vec<Effect> {
    let Some(paths) = s.paths.clone() else {
        return Vec::new();
    };
    s.sidebar.load_generation += 1;
    let generation = s.sidebar.load_generation;
    if s.runner.is_some() {
        s.sidebar.loading = true;
        return vec![Effect::LoadWorkspace {
            generation,
            paths,
            now: (s.clock)(),
        }];
    }
    let result = read_workspace(&paths, (s.clock)());
    apply_workspace_result(s, generation, result);
    Vec::new()
}

/// The worker half of [`load_workspace`]: purge the trash, then read every collection.
pub fn read_workspace(paths: &crate::paths::Paths, now: u64) -> Result<TreeModel<Node>, String> {
    crate::trash::purge(paths, now);
    workspace::load(paths.workspace()).map_err(|error| error.to_string())
}

/// Lands a read only if it is still the newest one; an edit or reload since then wins.
pub fn apply_workspace_result(
    s: &mut State,
    generation: u64,
    result: Result<TreeModel<Node>, String>,
) {
    if generation != s.sidebar.load_generation {
        return;
    }
    s.sidebar.loading = false;
    match result {
        Ok(mut tree) => {
            for (id, open) in all_ids(&s.sidebar.tree)
                .into_iter()
                .map(|id| {
                    let open = s.sidebar.tree.is_expanded(&id);
                    (id, open)
                })
                .collect::<Vec<_>>()
            {
                if tree.contains(&id) {
                    tree.set_expanded(&id, open);
                }
            }
            let cursor = s.sidebar.tree.cursor().map(str::to_string);
            let cursor_row = cursor
                .as_deref()
                .and_then(|id| s.sidebar.tree.visible_row(id));
            match cursor {
                Some(id) if tree.contains(&id) => tree.select(&id),
                _ => {
                    // The row is gone (a delete): keep its place, now holding its neighbor.
                    let row = cursor_row.map(|row| row.min(tree.visible_len().saturating_sub(1)));
                    let fallback = row
                        .and_then(|row| tree.visible_id(row))
                        .or_else(|| tree.visible_id(0))
                        .map(str::to_string);
                    if let Some(id) = fallback {
                        tree.select(&id);
                    }
                }
            }
            if let Some((at, id)) = s.sidebar.reload_select.clone()
                && at == generation
            {
                s.sidebar.reload_select = None;
                tree.expand_to(&id);
                tree.select(&id);
            }
            s.sidebar.replace_tree(tree);
            if s.palette.is_some() {
                s.refresh_palette();
            }
            s.touch();
        }
        Err(error) => s.notice = Some(format!("Could not open the workspace: {error}").into()),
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
        Kind::Request(request) => {
            crate::tabs::ensure_tab_for_open(s, &node.id());
            open_request(s, &node, request)
        }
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
    // The body is shown as stored until the worker delivers its pretty-printed version.
    s.draft = request_editor::Draft::from_request_unformatted(request);
    let environment_path = s
        .paths
        .as_ref()
        .map(|paths| paths.environments_file(&node.collection));
    let history_path = s
        .paths
        .as_ref()
        .map(|paths| paths.history_file(&node.collection, &node.rel));
    s.environments = EnvironmentSet::default();
    s.environment_path = environment_path.clone();
    s.environment_rows.clear();
    s.open = Some(OpenRequest {
        collection: node.collection.clone(),
        rel: node.rel.clone(),
        saved: request.clone(),
    });
    s.sidebar.tree.select(&node.id());
    s.autosave = None;
    s.outcome = None;
    s.history = history::History::default();
    s.open_generation = s.next_open_generation;
    s.next_open_generation += 1;
    let load = OpenLoad {
        generation: s.open_generation,
        request: request.clone(),
        environment_path,
        history_path,
    };
    if s.runner.is_some() {
        effects.push(Effect::LoadRequest(load));
    } else {
        // No worker (plain unit tests): read it here, exactly as before.
        let loaded = read_open(&load);
        crate::state::deliver_request_loaded(s, loaded);
    }
    effects
}

/// What a worker needs to finish opening a request, and the generation its result belongs to.
pub struct OpenLoad {
    pub generation: u64,
    pub request: Request,
    pub environment_path: Option<std::path::PathBuf>,
    pub history_path: Option<std::path::PathBuf>,
}

/// The finished part of an open: draft, environments and history, ready to apply.
#[derive(Clone)]
pub struct LoadedRequest {
    pub generation: u64,
    pub draft: request_editor::Draft,
    /// The body as it was before formatting, so an edit made meanwhile is never overwritten.
    pub baseline_body: request_editor::BodyDraft,
    pub environments: EnvironmentSet,
    pub environment_path: Option<std::path::PathBuf>,
    pub history: history::History,
}

/// Reads everything opening a request needs. Runs on a worker in the app; the newest history
/// entry is warmed there so showing it costs nothing on the UI thread.
pub fn read_open(load: &OpenLoad) -> LoadedRequest {
    let baseline_body = request_editor::Draft::from_request_unformatted(&load.request).body;
    let draft = request_editor::Draft::from_request(&load.request);
    let environments = load
        .environment_path
        .as_ref()
        .and_then(|path| EnvironmentSet::load(path).ok())
        .unwrap_or_default();
    let mut history = load
        .history_path
        .as_ref()
        .map(|path| history::load(path))
        .unwrap_or_default();
    if let Some(entry) = history.show_newest() {
        entry.warm();
    }
    LoadedRequest {
        generation: load.generation,
        draft,
        baseline_body,
        environments,
        environment_path: load.environment_path.clone(),
        history,
    }
}

pub fn new_request(s: &mut State) {
    s.sidebar.pane.set_open(true);
    let draft = Request {
        name: NEW_REQUEST_NAME.into(),
        ..Request::default()
    };
    let node = Kind::Request(Box::new(draft.clone()));
    create(s, node, |paths_dir, container| {
        apix_store::create_request(paths_dir, Path::new(container), &draft)
    });
}

/// Duplicates the request behind the active tab and returns the new binding, so a duplicated
/// saved tab is saved too, as its own copy rather than a second editor on one file.
pub fn duplicate_open(s: &mut State) -> Option<OpenRequest> {
    let paths = s.paths.clone()?;
    let open = s.open.as_ref()?;
    let (collection, rel, saved) = (
        open.collection.clone(),
        open.rel.clone(),
        open.saved.clone(),
    );
    let dir = paths.collection_dir(&collection);
    match apix_store::duplicate_request(&dir, Path::new(&rel)) {
        Ok(new_rel) => {
            let new_rel = new_rel.to_string_lossy().into_owned();
            let id = node_id(&collection, &new_rel);
            reload_tree(s, Some(&id));
            s.sidebar.tree.expand_to(&id);
            Some(OpenRequest {
                collection,
                rel: new_rel,
                saved,
            })
        }
        Err(error) => {
            s.notice = Some(format!("Could not duplicate: {error}").into());
            None
        }
    }
}

/// Writes the active unsaved tab into the workspace as a new request and binds the tab to it,
/// so the editor keeps its content instead of being replaced by a fresh tab.
pub fn save_as_new(s: &mut State) {
    let Some(target) = creation_target(s) else {
        s.notice = Some("No collection to add to".into());
        return;
    };
    let Some(paths) = s.paths.clone() else { return };
    flush_autosave(s);
    let mut request =
        request_editor::request_with_draft(&Request::default(), &s.draft, &s.method, &s.url.text);
    if request.name.trim().is_empty() {
        request.name = crate::tabs::active_title(s);
    }
    let result = apix_store::create_request(
        &paths.collection_dir(&target.collection),
        Path::new(&target.container),
        &request,
    );
    match result {
        Ok(rel) => {
            let id = node_id(&target.collection, &rel.to_string_lossy());
            reload_tree(s, Some(&id));
            s.sidebar.tree.expand_to(&id);
            s.open = Some(OpenRequest {
                collection: target.collection.clone(),
                rel: rel.to_string_lossy().into_owned(),
                saved: request,
            });
            s.autosave = None;
            s.notice = Some("Saved as a new request".into());
        }
        Err(error) => s.notice = Some(format!("Could not save: {error}").into()),
    }
}

pub fn new_folder(s: &mut State) {
    s.sidebar.pane.set_open(true);
    create(s, Kind::Folder, |dir, container| {
        apix_store::create_folder(dir, Path::new(container), NEW_FOLDER_NAME)
    });
}

/// Re-applies the filter box's text to the tree. An empty query shows everything.
pub fn apply_filter(s: &mut State) {
    let query = s.sidebar.filter.text.trim().to_lowercase();
    if query.is_empty() {
        s.sidebar.tree.clear_filter();
        return;
    }
    s.sidebar.tree.filter(|node| node_matches(node, &query));
}

fn node_matches(node: &Node, query: &str) -> bool {
    node.name.to_lowercase().contains(query)
        || node
            .method()
            .is_some_and(|method| method.as_str().to_lowercase().contains(query))
        || node
            .request()
            .is_some_and(|request| request.url.to_lowercase().contains(query))
}

fn create(
    s: &mut State,
    kind: Kind,
    make: impl Fn(&Path, &str) -> Result<std::path::PathBuf, apix_store::StoreError>,
) {
    let Some(target) = creation_target(s) else {
        s.notice = Some("No collection to add to".into());
        return;
    };
    let Some(paths) = s.paths.clone() else { return };
    flush_autosave(s);
    // A new row must be visible even when a filter is narrowing the tree.
    s.sidebar.filter = TextEdit::new("");
    s.sidebar.tree.clear_filter();
    match make(&paths.collection_dir(&target.collection), &target.container) {
        Ok(rel) => {
            let rel = rel.to_string_lossy().replace('\\', "/");
            let id = node_id(&target.collection, &rel);
            let parent = node_id(&target.collection, &target.container);
            // The row is drawn from memory right away; the worker reload then reconciles it
            // with the disk without dropping the row the burst opened.
            let node = Node {
                name: match &kind {
                    Kind::Request(request) => request.name.clone(),
                    _ => NEW_FOLDER_NAME.to_string(),
                },
                kind,
                collection: target.collection.clone(),
                rel,
            };
            if s.sidebar.tree.contains(&parent) {
                s.sidebar.tree.insert(Some(&parent), id.clone(), node);
            }
            s.sidebar.tree.expand_to(&id);
            s.sidebar.tree.select(&id);
            reload_tree(s, Some(&id));
            open_node(s, &id);
            begin_rename(s);
        }
        Err(error) => s.notice = Some(format!("Could not create: {error}").into()),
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
    let Some(node) = s.sidebar.cursor() else {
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
    s.sidebar.keys = true;
}

pub fn commit_rename(s: &mut State) {
    let Some(id) = s.sidebar.rename.clone() else {
        return;
    };
    let new_name = s.sidebar.rename_edit.text.trim().to_string();
    let (Some(node), Some(paths)) = (s.sidebar.tree.get(&id).cloned(), s.paths.clone()) else {
        return;
    };
    if new_name.is_empty() {
        s.notice = Some("A name is required".into());
        return;
    }
    if new_name == node.name {
        cancel_rename(s);
        return;
    }
    let is_collection = node.kind == Kind::Collection;
    let parent = if is_collection {
        None
    } else {
        Some(match node.rel.rsplit_once('/') {
            Some((parent, _)) => node_id(&node.collection, parent),
            None => node.collection.clone(),
        })
    };
    let taken = s
        .sidebar
        .tree
        .children(parent.as_deref())
        .any(|sibling_id| {
            sibling_id != id
                && s.sidebar
                    .tree
                    .get(sibling_id)
                    .is_some_and(|sibling| sibling.name.eq_ignore_ascii_case(&new_name))
        });
    if taken {
        s.notice = Some(format!("A \"{new_name}\" already exists here").into());
        return;
    }
    s.sidebar.rename = None;
    s.sidebar.rename_edit.focused = false;
    s.sidebar.keys = true;
    flush_autosave(s);
    if is_collection {
        match apix_store::rename_collection(paths.workspace(), &node.collection, &new_name) {
            Ok(new_dir) => {
                let new_dir = new_dir.to_string_lossy().into_owned();
                follow_collection_rename(s, &node.collection, &new_dir);
                reload_tree(s, Some(&new_dir));
            }
            Err(error) => s.notice = Some(format!("Could not rename: {error}").into()),
        }
        return;
    }
    let dir = paths.collection_dir(&node.collection);
    match apix_store::rename(&dir, Path::new(&node.rel), &new_name) {
        Ok(new_rel) => {
            let new_rel = new_rel.to_string_lossy().replace('\\', "/");
            relocate_history(s, &node, &node.collection, &new_rel);
            follow_open_request(s, &node, &node.collection, &new_rel, &new_name);
            reload_tree(s, Some(&node_id(&node.collection, &new_rel)));
        }
        Err(error) => s.notice = Some(format!("Could not rename: {error}").into()),
    }
}

fn relocate_history(s: &State, node: &Node, to_collection: &str, new_rel: &str) {
    let Some(paths) = &s.paths else { return };
    let (from, to) = if node.is_request() {
        (
            paths.history_file(&node.collection, &node.rel),
            paths.history_file(to_collection, new_rel),
        )
    } else {
        (
            paths.history_dir(&node.collection, &node.rel),
            paths.history_dir(to_collection, new_rel),
        )
    };
    let _ = history::relocate(&from, &to);
}

/// Every open request keeps its place when it, or a folder above it, is moved or renamed.
fn follow_open_request(
    s: &mut State,
    node: &Node,
    to_collection: &str,
    new_rel: &str,
    new_name: &str,
) {
    let collection = node.collection.clone();
    let destination = to_collection.to_string();
    let (old_rel, is_request) = (node.rel.clone(), node.is_request());
    let prefix = format!("{}/", node.rel);
    crate::tabs::for_each_open(s, |open| {
        if open.collection != collection {
            return;
        }
        if open.rel == old_rel {
            open.collection = destination.clone();
            open.rel = new_rel.to_string();
            if is_request {
                open.saved.name = new_name.to_string();
            }
        } else if let Some(rest) = open.rel.strip_prefix(&prefix) {
            open.collection = destination.clone();
            open.rel = format!("{new_rel}/{rest}");
        }
    });
}

/// A renamed collection takes its open requests, history and environments with it.
fn follow_collection_rename(s: &mut State, old: &str, new: &str) {
    let Some(paths) = s.paths.clone() else {
        return;
    };
    let old_history = paths.history_dir(old, "");
    let new_history = paths.history_dir(new, "");
    let _ = history::relocate(&old_history, &new_history);
    let old_env = paths.environments_file(old);
    let new_env = paths.environments_file(new);
    if old_env.exists()
        && let Some(parent) = new_env.parent()
    {
        let _ = std::fs::create_dir_all(parent);
        let _ = std::fs::rename(&old_env, &new_env);
    }
    crate::tabs::for_each_open(s, |open| {
        if open.collection == old {
            open.collection = new.to_string();
        }
    });
    crate::tabs::for_each_environment_path(s, |path| {
        if *path == old_env {
            *path = new_env.clone();
        }
    });
}

pub fn begin_delete(s: &mut State) {
    let deletable = s.sidebar.selection();
    if deletable.is_empty() {
        return;
    }
    delete(s, deletable);
}

pub fn open_context_menu(s: &mut State, id: &str, point: PointerPress) {
    if s.sidebar.tree.get(id).is_none() {
        return;
    }
    s.sidebar.tree.select(id);
    if !s.sidebar.marked.iter().any(|marked| marked == id) {
        s.sidebar.marked.clear();
        s.sidebar.marked.push(id.to_string());
    }
    s.sidebar.context_target = Some(id.to_string());
    s.sidebar.context_point = Some(point);
}

pub fn close_context_menu(s: &mut State) {
    s.sidebar.context_target = None;
    s.sidebar.context_point = None;
}

pub fn duplicate_context_item(s: &mut State) {
    let ids = s.sidebar.selection();
    s.sidebar.context_point = None;
    let Some(paths) = s.paths.clone() else {
        return;
    };
    flush_autosave(s);
    let mut first_new: Option<String> = None;
    let mut first_request: Option<String> = None;
    for id in ids {
        let Some(node) = s.sidebar.tree.get(&id).cloned() else {
            continue;
        };
        let result = if node.kind == Kind::Collection {
            apix_store::duplicate_collection(paths.workspace(), &node.collection)
                .map(|dir| dir.to_string_lossy().into_owned())
        } else {
            let dir = paths.collection_dir(&node.collection);
            let duplicated = if node.is_request() {
                apix_store::duplicate_request(&dir, Path::new(&node.rel))
            } else {
                apix_store::duplicate_folder(&dir, Path::new(&node.rel))
            };
            duplicated.map(|rel| {
                let rel = rel.to_string_lossy().replace('\\', "/");
                node_id(&node.collection, &rel)
            })
        };
        match result {
            Ok(duplicate_id) => {
                if node.is_request() {
                    first_request.get_or_insert_with(|| duplicate_id.clone());
                }
                first_new.get_or_insert(duplicate_id);
                request_reload(s, first_new.as_deref());
            }
            Err(error) => s.notice = Some(format!("Could not duplicate: {error}").into()),
        }
    }
    s.sidebar.marked.clear();
    flush_reload(s);
    if let Some(request) = first_request {
        open_node(s, &request);
    }
}

pub fn rename_context_request(s: &mut State) {
    let Some(id) = s.sidebar.context_target.take() else {
        return;
    };
    s.sidebar.context_point = None;
    if s.sidebar.tree.contains(&id) {
        s.sidebar.tree.select(&id);
        begin_rename(s);
    }
}

pub fn delete_context_request(s: &mut State) {
    let Some(id) = s.sidebar.context_target.take() else {
        return;
    };
    s.sidebar.context_point = None;
    if s.sidebar.tree.contains(&id) {
        s.sidebar.tree.select(&id);
        begin_delete(s);
    }
}

/// Marks the cursor row, keeping the row it moved away from when the marks were empty.
pub fn extend_selection(s: &mut State, from: Option<String>) {
    if s.sidebar.marked.is_empty()
        && let Some(from) = from
    {
        s.sidebar.marked.push(from);
    }
    if let Some(now) = s.sidebar.tree.cursor().map(str::to_string)
        && !s.sidebar.marked.contains(&now)
    {
        s.sidebar.marked.push(now);
    }
}

pub fn copy_selection(s: &mut State, cut: bool) {
    let ids = s.sidebar.selection();
    if ids.is_empty() {
        return;
    }
    s.sidebar.clipboard = Some(if cut {
        Clipboard::Cut(ids)
    } else {
        Clipboard::Copy(ids)
    });
}

pub fn paste_selection(s: &mut State) {
    let Some(clipboard) = s.sidebar.clipboard.clone() else {
        s.notice = Some("Nothing to paste".into());
        return;
    };
    let target_id = s
        .sidebar
        .context_target
        .clone()
        .or_else(|| s.sidebar.tree.cursor().map(str::to_string));
    let (Some(target), Some(paths)) = (
        target_id.and_then(|id| s.sidebar.tree.get(&id).cloned()),
        s.paths.clone(),
    ) else {
        return;
    };
    s.sidebar.context_point = None;
    let destination = target.container_rel();
    flush_autosave(s);
    let mut pasted = 0;
    let mut first_new: Option<String> = None;
    for id in clipboard.ids() {
        let Some(node) = s.sidebar.tree.get(id).cloned() else {
            continue;
        };
        if node.kind == Kind::Collection {
            continue;
        }
        let source_dir = paths.collection_dir(&node.collection);
        let destination_dir = paths.collection_dir(&target.collection);
        let source = Path::new(&node.rel);
        let result = match &clipboard {
            Clipboard::Cut(_) => apix_store::move_item_between(
                &source_dir,
                source,
                &destination_dir,
                Path::new(&destination),
            ),
            Clipboard::Copy(_) => {
                let duplicate = if node.is_request() {
                    apix_store::duplicate_request(&source_dir, source)
                } else {
                    apix_store::duplicate_folder(&source_dir, source)
                };
                duplicate.and_then(|copy| {
                    apix_store::move_item_between(
                        &source_dir,
                        &copy,
                        &destination_dir,
                        Path::new(&destination),
                    )
                })
            }
        };
        match result {
            Ok(new_rel) => {
                let new_rel = new_rel.to_string_lossy().replace('\\', "/");
                if matches!(clipboard, Clipboard::Cut(_)) {
                    relocate_history(s, &node, &target.collection, &new_rel);
                    follow_open_request(s, &node, &target.collection, &new_rel, &node.name);
                }
                first_new.get_or_insert_with(|| node_id(&node.collection, &new_rel));
                request_reload(s, first_new.as_deref());
                pasted += 1;
            }
            Err(error) => s.notice = Some(format!("Could not paste: {error}").into()),
        }
    }
    if matches!(clipboard, Clipboard::Cut(_)) && pasted > 0 {
        s.sidebar.clipboard = None;
    }
    if pasted > 0 {
        s.sidebar.marked.clear();
        flush_reload(s);
    }
}

pub fn collapse_all(s: &mut State) {
    for id in all_ids(&s.sidebar.tree) {
        s.sidebar.tree.set_expanded(&id, false);
    }
}

/// Collapses the cursor's entry and everything under it.
pub fn collapse_children(s: &mut State) {
    let Some(id) = s.sidebar.tree.cursor().map(str::to_string) else {
        return;
    };
    let mut stack: Vec<String> = s
        .sidebar
        .tree
        .children(Some(&id))
        .map(str::to_string)
        .collect();
    s.sidebar.tree.set_expanded(&id, false);
    while let Some(descendant) = stack.pop() {
        s.sidebar.tree.set_expanded(&descendant, false);
        stack.extend(
            s.sidebar
                .tree
                .children(Some(&descendant))
                .map(str::to_string),
        );
    }
}

/// Where a dragged row would land relative to the row under the pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DropSide {
    Before,
    #[default]
    After,
    /// Dropped onto a folder: it becomes a child.
    Into,
}

/// Which part of a row a pointer at `fraction` (0 at the top, 1 at the bottom) means: the top
/// and bottom quarters insert beside the row, the middle half nests inside a container.
/// A request has no inside, so its middle picks the nearer half.
pub fn drop_side(fraction: f32, target: &Node) -> DropSide {
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction < 0.25 {
        DropSide::Before
    } else if fraction > 0.75 {
        DropSide::After
    } else if target.is_container() {
        DropSide::Into
    } else if fraction < 0.5 {
        DropSide::Before
    } else {
        DropSide::After
    }
}

/// The container a drop lands in, and its collection.
fn drop_destination(target: &Node, side: DropSide) -> (String, String) {
    let rel = match side {
        DropSide::Into => target.container_rel(),
        _ => match target.kind {
            Kind::Collection => String::new(),
            _ => target
                .rel
                .rsplit_once('/')
                .map_or(String::new(), |(parent, _)| parent.to_string()),
        },
    };
    (target.collection.clone(), rel)
}

/// Whether `target`/`side` is a legal landing place for `source`: not itself, not inside
/// its own subtree, a request stays in its collection, and a collection only reorders
/// among collections.
pub fn drop_is_valid(
    tree: &TreeModel<Node>,
    source_id: &str,
    target_id: &str,
    side: DropSide,
) -> bool {
    let (Some(source), Some(target)) = (tree.get(source_id), tree.get(target_id)) else {
        return false;
    };
    if source_id == target_id {
        return false;
    }
    if source.kind == Kind::Collection {
        return target.kind == Kind::Collection
            && matches!(side, DropSide::Before | DropSide::After);
    }
    if target.kind == Kind::Collection && side != DropSide::Into {
        return false;
    }
    let (collection, rel) = drop_destination(target, side);
    if source.is_request() && collection != source.collection {
        return false;
    }
    if source.kind == Kind::Folder
        && collection == source.collection
        && (rel == source.rel || rel.starts_with(&format!("{}/", source.rel)))
    {
        return false;
    }
    true
}

pub fn item_drag_start(s: &mut State, id: &str) {
    if s.sidebar.tree.get(id).is_some_and(Node::is_draggable) {
        s.sidebar.drag_source = Some(id.to_string());
        s.sidebar.drag_target = Some(id.to_string());
        s.sidebar.drag_row = None;
        s.sidebar.drag_side = DropSide::default();
    }
}

pub fn item_drag_point(s: &mut State, point: [f32; 2]) {
    s.sidebar.drag_point = Some(point);
}

pub fn item_drag_target(s: &mut State, target: Option<&str>, row: Option<usize>, side: DropSide) {
    let valid = match (s.sidebar.drag_source.as_deref(), target) {
        (Some(source), Some(target)) => drop_is_valid(&s.sidebar.tree, source, target, side),
        _ => false,
    };
    if valid {
        s.sidebar.drag_target = target.map(str::to_string);
        s.sidebar.drag_row = row;
        s.sidebar.drag_side = side;
    } else {
        s.sidebar.drag_target = None;
        s.sidebar.drag_row = None;
        s.sidebar.drag_side = DropSide::default();
    }
}

pub fn item_drag_end(s: &mut State, cancelled: bool) {
    let source_id = s.sidebar.drag_source.take();
    let target_id = s.sidebar.drag_target.take();
    let side = s.sidebar.drag_side;
    s.sidebar.drag_point = None;
    s.sidebar.drag_row = None;
    s.sidebar.drag_side = DropSide::default();
    if !cancelled && let (Some(source), Some(target)) = (source_id, target_id) {
        drop_item(s, &source, &target, side);
    }
}

fn drop_item(s: &mut State, source_id: &str, target_id: &str, side: DropSide) {
    if !drop_is_valid(&s.sidebar.tree, source_id, target_id, side) {
        return;
    }
    let (Some(source), Some(target), Some(paths)) = (
        s.sidebar.tree.get(source_id).cloned(),
        s.sidebar.tree.get(target_id).cloned(),
        s.paths.clone(),
    ) else {
        return;
    };
    if source.kind == Kind::Collection {
        reorder_collection(s, &source, &target, side);
        return;
    }
    let (destination_collection, destination) = drop_destination(&target, side);
    let source_parent = source.container_rel();
    flush_autosave(s);
    let source_dir = paths.collection_dir(&source.collection);
    let destination_dir = paths.collection_dir(&destination_collection);
    let moved = match apix_store::move_item_between(
        &source_dir,
        Path::new(&source.rel),
        &destination_dir,
        Path::new(&destination),
    ) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(error) => {
            s.notice = Some(format!("Could not move {}: {error}", source.name).into());
            return;
        }
    };
    if source_parent != destination || source.collection != destination_collection {
        relocate_history(s, &source, &destination_collection, &moved);
        follow_open_request(s, &source, &destination_collection, &moved, &source.name);
    }

    let moved_slug = rel_slug(&moved, source.is_request());
    if let Err(error) = reorder_around(s, source_id, &destination_dir, &target, side, moved_slug) {
        s.notice = Some(format!("Could not reorder: {error}").into());
        return;
    }

    let moved_id = node_id(&destination_collection, &moved);
    let select = match &s.open {
        Some(open)
            if open.collection == destination_collection
                && (open.rel == moved || open.rel.starts_with(&format!("{moved}/"))) =>
        {
            open.id()
        }
        _ => moved_id,
    };
    reload_tree(s, Some(&select));
}

/// Writes the destination container's order with the moved row placed beside or inside the
/// row it was dropped on. The tree still shows the state before the move, so the source is
/// taken out before the target's position is read.
fn reorder_around(
    s: &State,
    source_id: &str,
    collection_dir: &Path,
    target: &Node,
    side: DropSide,
    moved_slug: String,
) -> Result<(), apix_store::StoreError> {
    let parent_rel = match side {
        DropSide::Into => target.container_rel(),
        _ => target
            .rel
            .rsplit_once('/')
            .map_or(String::new(), |(parent, _)| parent.to_string()),
    };
    let parent_id = node_id(&target.collection, &parent_rel);
    let mut order: Vec<String> = s
        .sidebar
        .tree
        .children(Some(&parent_id))
        .filter_map(|id| s.sidebar.tree.get(id))
        .filter(|node| node.id() != source_id)
        .map(item_slug)
        .collect();
    let at = match side {
        DropSide::Into => order.len(),
        _ => {
            let target_slug = item_slug(target);
            order.iter().position(|slug| slug == &target_slug).map_or(
                order.len(),
                |at| match side {
                    DropSide::After => at + 1,
                    _ => at,
                },
            )
        }
    };
    order.insert(at.min(order.len()), moved_slug);
    apix_store::reorder(collection_dir, Path::new(&parent_rel), order)
}

/// Puts a dragged collection before or after another one and persists the workspace order.
fn reorder_collection(s: &mut State, source: &Node, target: &Node, side: DropSide) {
    let Some(paths) = s.paths.clone() else {
        return;
    };
    let mut order: Vec<String> = s
        .sidebar
        .tree
        .children(None)
        .filter_map(|id| s.sidebar.tree.get(id))
        .filter(|node| node.kind == Kind::Collection)
        .map(|node| node.collection.clone())
        .collect();
    order.retain(|name| name != &source.collection);
    let target_at = order
        .iter()
        .position(|name| name == &target.collection)
        .unwrap_or(order.len().saturating_sub(1));
    let at = match side {
        DropSide::After => target_at + 1,
        _ => target_at,
    };
    order.insert(at.min(order.len()), source.collection.clone());
    if let Err(error) = apix_store::set_collection_order(paths.workspace(), order) {
        s.notice = Some(format!("Could not reorder: {error}").into());
        return;
    }
    reload_tree(s, Some(&source.id()));
}

fn item_slug(node: &Node) -> String {
    rel_slug(&node.rel, node.is_request())
}

fn rel_slug(rel: &str, is_request: bool) -> String {
    let path = Path::new(rel);
    if is_request {
        path.file_stem()
    } else {
        path.file_name()
    }
    .map(|slug| slug.to_string_lossy().into_owned())
    .unwrap_or_default()
}

/// Moves the rows to Trash at once and offers Undo in the toast; only "Empty trash" asks first.
fn delete(s: &mut State, ids: Vec<String>) {
    let Some(paths) = s.paths.clone() else {
        return;
    };
    flush_autosave(s);
    let now = (s.clock)();
    let first_row = ids
        .first()
        .and_then(|id| s.sidebar.tree.visible_row(id))
        .unwrap_or(0);
    let mut deleted = 0;
    let mut trashed = Vec::new();
    for id in &ids {
        let Some(node) = s.sidebar.tree.get(id).cloned() else {
            continue;
        };
        // A collection is a top-level folder: trash it as the whole item under no parent,
        // so restoring puts the directory back under the workspace root.
        let (collection, rel) = if node.kind == Kind::Collection {
            (String::new(), node.collection.clone())
        } else {
            (node.collection.clone(), node.rel.clone())
        };
        match crate::trash::trash(
            &paths,
            &collection,
            &rel,
            &node.name,
            node.is_request(),
            now,
        ) {
            Ok(entry) => {
                deleted += 1;
                trashed.push(entry);
                request_reload(s, None);
            }
            Err(error) => {
                s.notice = Some(format!("Could not move {} to Trash: {error}", node.name).into());
                continue;
            }
        }
        crate::tabs::forget_open(s, |open| open_is_under(open, &node));
    }
    if deleted == 0 {
        return;
    }
    s.sidebar.marked.clear();
    let name = trashed
        .first()
        .map(|entry| entry.name.clone())
        .unwrap_or_default();
    s.notice = Some(
        if deleted == 1 {
            Toast::danger(format!("Deleted “{name}”"))
        } else {
            Toast::danger(format!("Deleted {deleted} items"))
        }
        .with_action("Undo", crate::state::Action::UndoDelete(trashed)),
    );
    flush_reload(s);
    let last = s.sidebar.tree.visible_len().saturating_sub(1);
    let neighbor = s
        .sidebar
        .tree
        .visible_id(first_row.min(last))
        .map(str::to_string);
    if let Some(id) = neighbor {
        s.sidebar.tree.select(&id);
    }
}

/// Whether an open request lives in the deleted row: the row itself, inside a deleted
/// folder, or anywhere in a deleted collection.
fn open_is_under(open: &OpenRequest, node: &Node) -> bool {
    if open.collection != node.collection {
        return false;
    }
    match node.kind {
        Kind::Collection => true,
        _ => open.rel == node.rel || open.rel.starts_with(&format!("{}/", node.rel)),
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

/// Queues a workspace read after a structural edit. A burst of edits before the flush reads
/// the disk once, and the first requested selection wins.
pub(crate) fn request_reload(s: &mut State, select: Option<&str>) {
    s.sidebar.request_reload(select);
}

/// Runs the read a burst of edits requested, if any, keeping every folder as open or closed
/// as it was.
pub(crate) fn flush_reload(s: &mut State) {
    let Some(select) = s.sidebar.take_reload() else {
        return;
    };
    reload_now(s, select.as_deref());
}

/// One edit, one read.
pub(crate) fn reload_tree(s: &mut State, select: Option<&str>) {
    request_reload(s, select);
    flush_reload(s);
}

fn reload_now(s: &mut State, select: Option<&str>) {
    let Some(paths) = s.paths.clone() else {
        return;
    };
    // A read that started earlier is now stale: this one is newer.
    s.sidebar.load_generation += 1;
    let generation = s.sidebar.load_generation;
    if let Some(runner) = s.runner.clone() {
        // The edit already hit the disk; the tree re-read is worker work, not UI work.
        if let Some(id) = select {
            s.sidebar.reload_select = Some((generation, id.to_string()));
        }
        s.sidebar.loading = true;
        crate::effects::spawn_workspace_load(runner, generation, paths, (s.clock)());
        return;
    }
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
            s.sidebar.replace_tree(tree);
            if s.palette.is_some() {
                s.refresh_palette();
            }
            s.sidebar.loaded = true;
        }
        Err(error) => s.notice = Some(format!("Could not reload the workspace: {error}").into()),
    }
    s.sidebar.loading = false;
}

/// What the editor holds, as the request it would save.
pub fn editor_request(s: &State) -> Option<Request> {
    s.open.as_ref().map(|open| {
        request_editor::request_with_draft(&open.saved, &s.draft, &s.method, &s.url.text)
    })
}

pub fn flush_autosave(s: &mut State) {
    s.autosave = None;
    s.autosave_checked = None;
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
        Err(error) => s.notice = Some(format!("Could not save: {error}").into()),
    }
}

/// Saves once typing has paused. Each change restarts the wait, and the wait is one
/// scheduled wake, never a repeating timer.
pub fn autosave_tick(s: &mut State, now: f64) -> Vec<Effect> {
    if s.open.is_none() {
        s.autosave = None;
        s.autosave_checked = None;
        return Vec::new();
    }
    let revision = s.revision;
    // A pending save whose content has not changed since it was armed needs only its deadline
    // checked: rebuilding the whole request every frame would be wasted work.
    if let Some(pending) = &s.autosave
        && pending.revision == revision
    {
        if now + 0.05 >= pending.due {
            let Some(current) = editor_request(s) else {
                s.autosave = None;
                return Vec::new();
            };
            s.autosave = None;
            save_open(s, current);
        }
        return Vec::new();
    }
    // The last full check covered this revision and found nothing to save.
    if s.autosave_checked == Some(revision) {
        return Vec::new();
    }
    let Some(current) = editor_request(s) else {
        s.autosave = None;
        s.autosave_checked = None;
        return Vec::new();
    };
    if s.open.as_ref().is_some_and(|open| open.saved == current) {
        s.autosave = None;
        s.autosave_checked = Some(revision);
        return Vec::new();
    }
    let wait = AUTOSAVE_DELAY.as_secs_f64();
    // Back to the content already queued: keep its deadline instead of restarting the wait.
    if let Some(pending) = &mut s.autosave
        && pending.seen == current
    {
        pending.revision = revision;
        return Vec::new();
    }
    s.autosave = Some(PendingSave {
        seen: current,
        revision,
        due: now + wait,
    });
    vec![Effect::WakeAfter(AUTOSAVE_DELAY)]
}

/// Whether the tree has anything a person could open.
pub fn is_empty(s: &State) -> bool {
    !workspace::has_requests(&s.sidebar.tree)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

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
    fn a_burst_of_reload_requests_reads_the_workspace_once() {
        let (dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        request_reload(&mut s, Some("Scratch/ping.toml"));
        std::fs::remove_file(dir.path().join("collections/Scratch/users/list.toml")).unwrap();
        request_reload(&mut s, None);
        assert!(
            s.sidebar.tree.contains("Scratch/users/list.toml"),
            "nothing is read before the flush"
        );

        flush_reload(&mut s);

        assert!(!s.sidebar.tree.contains("Scratch/users/list.toml"));
        assert!(s.sidebar.tree.is_expanded("Scratch"), "expands survive");
        assert_eq!(
            cursor_id(&s),
            "Scratch/ping.toml",
            "the first selection wins"
        );
        assert!(s.sidebar.pending_reload.is_none());
    }

    #[test]
    fn flushing_without_a_request_leaves_the_tree_alone() {
        let (_dir, mut s) = loaded();
        let rows = visible(&s);
        flush_reload(&mut s);
        assert_eq!(visible(&s), rows);
    }

    #[test]
    fn one_edit_still_reads_immediately() {
        let (_dir, mut s) = loaded();
        reload_tree(&mut s, Some("Scratch/users"));
        assert_eq!(cursor_id(&s), "Scratch/users");
        assert!(s.sidebar.pending_reload.is_none());
    }

    #[test]
    fn the_request_id_cache_follows_tree_replacements() {
        let (_dir, mut s) = loaded();
        assert_eq!(s.sidebar.request_ids().len(), 2);
        s.sidebar.replace_tree(workspace::new_tree());
        assert!(
            s.sidebar.request_ids().is_empty(),
            "a replaced tree drops the cached ids"
        );
    }

    #[test]
    fn a_reload_refreshes_the_cached_palette_rows() {
        let (_dir, mut s) = loaded();
        s.palette = Some(crate::state::Palette::new(crate::state::PaletteScope::All));
        s.refresh_palette();
        let titles = |s: &State| -> Vec<String> {
            s.palette
                .as_ref()
                .unwrap()
                .matches
                .iter()
                .map(|entry| entry.title.clone())
                .collect()
        };
        assert!(titles(&s).contains(&"ping".to_string()));
        let scratch = s.paths.as_ref().unwrap().collection_dir("Scratch");
        apix_store::rename(&scratch, Path::new("ping.toml"), "pong").unwrap();
        reload_tree(&mut s, None);
        assert!(titles(&s).contains(&"pong".to_string()));
        assert!(!titles(&s).contains(&"ping".to_string()));
    }

    fn runner() -> crate::effects::Runner {
        crate::effects::Runner {
            transport: std::sync::Arc::new(crate::fake_transport::FakeTransport::default()),
            deliver: std::sync::Arc::new(|_job| {}),
            ai: std::sync::Arc::new(crate::ai::CliLauncher),
        }
    }

    /// A structural edit used to re-read and re-parse every request file on the UI thread.
    /// Run with `cargo test -p apix --release --bin apix -- --ignored --nocapture reload`.
    #[test]
    #[ignore = "perf: run with `cargo test -p apix --release --bin apix -- --ignored --nocapture reload`"]
    fn reloading_five_hundred_requests_runs_off_the_ui_thread() {
        let dir = TempDir::new().unwrap();
        let paths = Paths::under(dir.path());
        let scratch = paths.collection_dir("Scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        for at in 0..500 {
            let request = draft(&format!("Request {at}"), Method::Get, "https://a.test/x");
            apix_store::create_request(&scratch, Path::new(""), &request).unwrap();
        }
        let mut s = State::with_paths(paths);
        load_workspace(&mut s);
        let select = s.sidebar.request_ids()[0].clone();

        // Before: no runner, so the edit path reads every request file on this thread.
        let started = Instant::now();
        reload_now(&mut s, Some(&select));
        let before = started.elapsed();

        // After: the app has a runner, so the same reload is handed to a worker and returns.
        s.runner = Some(runner());
        let started = Instant::now();
        reload_tree(&mut s, Some(&select));
        let after = started.elapsed();
        assert!(s.sidebar.loading, "the read is on the worker");
        println!("500 requests: reload before {before:?}, after {after:?}");
        assert!(after < before);
    }

    /// The palette used to walk and sort every request on every frame and arrow key.
    /// Run with `cargo test -p apix --release --bin apix -- --ignored --nocapture palette`.
    #[test]
    #[ignore = "perf: run with `cargo test -p apix --release --bin apix -- --ignored --nocapture palette`"]
    fn palette_matching_a_thousand_requests_reuses_the_id_cache() {
        let dir = TempDir::new().unwrap();
        let paths = Paths::under(dir.path());
        let scratch = paths.collection_dir("Scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        for at in 0..1000 {
            let request = draft(&format!("Request {at}"), Method::Get, "https://a.test/x");
            apix_store::create_request(&scratch, Path::new(""), &request).unwrap();
        }
        let mut s = State::with_paths(paths);
        load_workspace(&mut s);
        s.palette = Some(crate::state::Palette::new(crate::state::PaletteScope::All));
        s.palette_query = TextEdit::new("request");

        let calls = 200;
        // Before: no cache, every call walked and sorted the whole tree.
        let started = Instant::now();
        for _ in 0..calls {
            s.sidebar.request_ids.take();
            std::hint::black_box(s.palette_matches());
        }
        let before = started.elapsed();
        // After: the ids are cached; only the query filter walks them.
        s.sidebar.request_ids.take();
        s.palette_matches();
        let started = Instant::now();
        for _ in 0..calls {
            std::hint::black_box(s.palette_matches());
        }
        let after = started.elapsed();
        // An arrow key no longer matches at all: it reads the stored list's length.
        s.refresh_palette();
        let stored = s.palette.as_ref().unwrap().matches.len();
        assert_eq!(
            s.palette_matches().len(),
            stored,
            "the stored list is what a move reads"
        );
        println!(
            "1000 requests x {calls} calls: before {before:?} ({:?}/call), after {after:?} \
             ({:?}/call); an arrow key reads {stored} stored rows",
            before / calls,
            after / calls
        );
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
    fn creating_a_folder_inside_a_selected_folder_builds_a_nested_tree() {
        let (dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/users");
        new_folder(&mut s);
        let created = s.sidebar.rename.clone().unwrap();
        assert_eq!(created, "Scratch/users/new-folder");
        assert!(
            dir.path()
                .join("collections/Scratch/users/new-folder")
                .is_dir()
        );
        assert!(s.sidebar.tree.is_expanded("Scratch/users"));
        assert!(s.sidebar.tree.contains(&created));
    }

    #[test]
    fn context_duplicate_creates_and_opens_a_copy_of_the_selected_request() {
        let (dir, mut s) = loaded();
        open_context_menu(
            &mut s,
            "Scratch/ping.toml",
            PointerPress { x: 20.0, y: 30.0 },
        );
        duplicate_context_item(&mut s);
        let duplicate = "Scratch/ping-copy.toml";
        assert!(
            dir.path()
                .join("collections/Scratch/ping-copy.toml")
                .exists()
        );
        assert_eq!(s.open.as_ref().unwrap().id(), duplicate);
        assert_eq!(s.sidebar.tree.get(duplicate).unwrap().name, "ping copy");
    }

    #[test]
    fn row_zones_pick_before_inside_or_after() {
        let node = |kind| Node {
            name: "n".into(),
            kind,
            collection: "C".into(),
            rel: "f".into(),
        };
        let folder = node(Kind::Folder);
        let collection = node(Kind::Collection);
        let request = node(Kind::Request(Box::default()));
        for container in [&folder, &collection] {
            assert_eq!(drop_side(0.1, container), DropSide::Before);
            assert_eq!(drop_side(0.5, container), DropSide::Into);
            assert_eq!(drop_side(0.9, container), DropSide::After);
        }
        assert_eq!(drop_side(0.1, &request), DropSide::Before);
        assert_eq!(drop_side(0.3, &request), DropSide::Before);
        assert_eq!(drop_side(0.7, &request), DropSide::After);
        assert_eq!(drop_side(0.9, &request), DropSide::After);
    }

    #[test]
    fn dragging_a_request_over_a_folder_moves_it_and_preserves_nested_navigation() {
        let (dir, mut s) = loaded();
        item_drag_start(&mut s, "Scratch/ping.toml");
        item_drag_target(&mut s, Some("Scratch/users"), None, DropSide::Into);
        item_drag_end(&mut s, false);
        assert!(!dir.path().join("collections/Scratch/ping.toml").exists());
        assert!(
            dir.path()
                .join("collections/Scratch/users/ping.toml")
                .exists()
        );
        assert!(s.sidebar.tree.contains("Scratch/users/ping.toml"));
    }

    #[test]
    fn dragging_a_request_onto_a_sibling_reorders_the_explicit_folder_order() {
        let (dir, mut s) = loaded();
        let root = Paths::under(dir.path()).collection_dir("Scratch");
        apix_store::create_request(
            &root,
            Path::new(""),
            &draft("zulu", Method::Get, "https://z.test"),
        )
        .unwrap();
        load_workspace(&mut s);
        item_drag_start(&mut s, "Scratch/zulu.toml");
        item_drag_target(&mut s, Some("Scratch/ping.toml"), None, DropSide::Before);
        item_drag_end(&mut s, false);
        let loaded = apix_store::load_collection(&root).unwrap();
        let ordered: Vec<_> = loaded
            .paths
            .iter()
            .map(|path| path.rel_path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(ordered.first().map(String::as_str), Some("zulu.toml"));
        assert!(s.sidebar.tree.contains("Scratch/zulu.toml"));
    }

    #[test]
    fn dragging_a_folder_onto_a_folder_moves_it_and_its_contents() {
        let (dir, mut s) = loaded();
        let scratch = Paths::under(dir.path()).collection_dir("Scratch");
        apix_store::create_folder(&scratch, Path::new(""), "archive").unwrap();
        load_workspace(&mut s);

        item_drag_start(&mut s, "Scratch/users");
        item_drag_target(&mut s, Some("Scratch/archive"), None, DropSide::Into);
        item_drag_end(&mut s, false);

        assert!(!dir.path().join("collections/Scratch/users").exists());
        assert!(
            dir.path()
                .join("collections/Scratch/archive/users/list.toml")
                .exists()
        );
        assert!(s.sidebar.tree.contains("Scratch/archive/users"));
    }

    #[test]
    fn dragging_a_folder_into_another_collection_moves_it_across() {
        let (dir, mut s) = loaded();
        let paths = Paths::under(dir.path());
        std::fs::create_dir_all(paths.workspace().join("Other")).unwrap();
        load_workspace(&mut s);

        item_drag_start(&mut s, "Scratch/users");
        item_drag_target(&mut s, Some("Other"), None, DropSide::Into);
        item_drag_end(&mut s, false);

        assert!(!dir.path().join("collections/Scratch/users").exists());
        assert!(
            dir.path()
                .join("collections/Other/users/list.toml")
                .exists()
        );
        assert!(s.sidebar.tree.contains("Other/users"));
    }

    #[test]
    fn dragging_a_folder_between_siblings_reorders_the_folder_order() {
        let (dir, mut s) = loaded();
        let scratch = Paths::under(dir.path()).collection_dir("Scratch");
        apix_store::create_folder(&scratch, Path::new(""), "zebra").unwrap();
        load_workspace(&mut s);

        item_drag_start(&mut s, "Scratch/zebra");
        item_drag_target(&mut s, Some("Scratch/ping.toml"), None, DropSide::Before);
        item_drag_end(&mut s, false);

        let loaded = apix_store::load_collection(&scratch).unwrap();
        let ordered: Vec<_> = loaded
            .paths
            .iter()
            .map(|path| path.rel_path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(ordered.first().map(String::as_str), Some("zebra"));
    }

    #[test]
    fn a_folder_cannot_be_dropped_into_its_own_descendant() {
        let (dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch/users", true);

        assert!(!drop_is_valid(
            &s.sidebar.tree,
            "Scratch/users",
            "Scratch/users/list.toml",
            DropSide::After
        ));
        item_drag_start(&mut s, "Scratch/users");
        item_drag_target(
            &mut s,
            Some("Scratch/users/list.toml"),
            None,
            DropSide::After,
        );
        item_drag_end(&mut s, false);

        assert!(
            dir.path()
                .join("collections/Scratch/users/list.toml")
                .exists()
        );
        assert!(!dir.path().join("collections/Scratch/users/users").exists());
    }

    #[test]
    fn moving_a_folder_keeps_an_open_request_and_its_history_on_the_new_path() {
        let (dir, mut s) = loaded();
        let paths = Paths::under(dir.path());
        let scratch = paths.collection_dir("Scratch");
        apix_store::create_folder(&scratch, Path::new(""), "archive").unwrap();
        load_workspace(&mut s);
        s.sidebar.tree.set_expanded("Scratch/users", true);
        open_node(&mut s, "Scratch/users/list.toml");
        std::fs::create_dir_all(paths.history_dir("Scratch", "users")).unwrap();
        std::fs::write(paths.history_file("Scratch", "users/list.toml"), "[]").unwrap();

        item_drag_start(&mut s, "Scratch/users");
        item_drag_target(&mut s, Some("Scratch/archive"), None, DropSide::Into);
        item_drag_end(&mut s, false);

        let open = s.open.as_ref().unwrap();
        assert_eq!(open.rel, "archive/users/list.toml");
        assert!(scratch.join("archive/users/list.toml").exists());
        assert!(
            paths
                .history_file("Scratch", "archive/users/list.toml")
                .exists()
        );
        assert!(!paths.history_file("Scratch", "users/list.toml").exists());
    }

    #[test]
    fn renaming_moves_the_file_and_the_history_and_the_open_request_follows() {
        let (dir, mut s) = loaded();
        let paths = Paths::under(dir.path());
        s.sidebar.tree.set_expanded("Scratch", true);
        open_node(&mut s, "Scratch/ping.toml");
        s.history.push(
            crate::history::Entry::new(1, scenes::sample_reply(), false),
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
    fn an_unchanged_rename_closes_and_a_blank_one_is_refused() {
        let (dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/ping.toml");
        begin_rename(&mut s);
        s.sidebar.rename_edit = TextEdit::new("   ");
        commit_rename(&mut s);
        assert!(dir.path().join("collections/Scratch/ping.toml").exists());
        assert_eq!(s.notice.as_deref(), Some("A name is required"));
        assert!(s.sidebar.rename.is_some(), "the field stays open to fix it");

        s.notice = None;
        s.sidebar.rename_edit = TextEdit::new("ping");
        commit_rename(&mut s);
        assert!(s.sidebar.rename.is_none());
        assert!(s.notice.is_none());
    }

    #[test]
    fn a_rename_onto_a_sibling_name_is_refused() {
        let (_dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/ping.toml");
        begin_rename(&mut s);
        s.sidebar.rename_edit = TextEdit::new("Users");
        commit_rename(&mut s);
        assert_eq!(s.notice.as_deref(), Some("A \"Users\" already exists here"));
        assert!(s.sidebar.rename.is_some());
    }

    #[test]
    fn copy_paste_puts_a_copy_in_the_target_folder() {
        let (dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/ping.toml");
        copy_selection(&mut s, false);
        s.sidebar.tree.select("Scratch/users");
        paste_selection(&mut s);
        assert!(
            dir.path()
                .join("collections/Scratch/users/ping-copy.toml")
                .exists()
        );
        assert!(dir.path().join("collections/Scratch/ping.toml").exists());
        assert!(matches!(s.sidebar.clipboard, Some(Clipboard::Copy(_))));
    }

    #[test]
    fn cut_paste_moves_the_item_and_forgets_the_clipboard() {
        let (dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/ping.toml");
        copy_selection(&mut s, true);
        s.sidebar.tree.select("Scratch/users");
        paste_selection(&mut s);
        assert!(!dir.path().join("collections/Scratch/ping.toml").exists());
        assert!(
            dir.path()
                .join("collections/Scratch/users/ping.toml")
                .exists()
        );
        assert!(s.sidebar.clipboard.is_none());
    }

    #[test]
    fn cut_paste_moves_a_folder_into_another_collection() {
        let (dir, mut s) = loaded();
        let paths = Paths::under(dir.path());
        std::fs::create_dir_all(paths.workspace().join("Other")).unwrap();
        load_workspace(&mut s);
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/users");
        copy_selection(&mut s, true);
        s.sidebar.tree.select("Other");
        paste_selection(&mut s);

        assert!(!dir.path().join("collections/Scratch/users").exists());
        assert!(
            dir.path()
                .join("collections/Other/users/list.toml")
                .exists()
        );
        assert!(s.sidebar.clipboard.is_none());
    }

    #[test]
    fn shift_extension_keeps_the_row_it_moved_from() {
        let (_dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/ping.toml");
        extend_selection(&mut s, Some("Scratch/users".into()));
        assert_eq!(s.sidebar.marked, ["Scratch/users", "Scratch/ping.toml"]);
        assert_eq!(
            s.sidebar.selection(),
            ["Scratch/users", "Scratch/ping.toml"]
        );
    }

    #[test]
    fn deleting_a_marked_set_trashes_every_row() {
        let (dir, mut s) = loaded();
        let paths = Paths::under(dir.path());
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.marked = vec!["Scratch/ping.toml".into(), "Scratch/users".into()];
        begin_delete(&mut s);
        assert!(!paths.collection_dir("Scratch").join("ping.toml").exists());
        assert!(!paths.collection_dir("Scratch").join("users").exists());
        assert_eq!(crate::trash::list(&paths).len(), 2);
        assert!(s.sidebar.marked.is_empty());
    }

    #[test]
    fn collapsing_can_target_one_subtree_or_everything() {
        let (_dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.set_expanded("Scratch/users", true);
        s.sidebar.tree.select("Scratch");
        collapse_children(&mut s);
        assert!(!s.sidebar.tree.is_expanded("Scratch"));
        assert!(!s.sidebar.tree.is_expanded("Scratch/users"));

        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.set_expanded("Scratch/users", true);
        collapse_all(&mut s);
        assert!(!s.sidebar.tree.is_expanded("Scratch"));
        assert!(!s.sidebar.tree.is_expanded("Scratch/users"));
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
    fn a_collection_renames_keeping_open_requests_and_history() {
        let (dir, mut s) = loaded();
        let paths = Paths::under(dir.path());
        s.sidebar.tree.set_expanded("Scratch", true);
        open_node(&mut s, "Scratch/ping.toml");
        s.history.push(
            crate::history::Entry::new(1, scenes::sample_reply(), false),
            5,
        );
        crate::history::save(&paths.history_file("Scratch", "ping.toml"), &s.history).unwrap();

        s.sidebar.tree.select("Scratch");
        begin_rename(&mut s);
        assert!(s.sidebar.rename.is_some());
        s.sidebar.rename_edit = TextEdit::new("Playground");
        commit_rename(&mut s);

        assert!(paths.collection_dir("playground").is_dir());
        assert!(!paths.collection_dir("Scratch").exists());
        assert_eq!(s.open.as_ref().unwrap().collection, "playground");
        assert_eq!(cursor_id(&s), "playground");
        assert!(
            paths
                .history_dir("playground", "")
                .join("ping.json")
                .exists(),
            "the collection's history moved with it"
        );
    }

    #[test]
    fn a_collection_deletes_to_trash_and_undo_restores_it() {
        let (dir, mut s) = loaded();
        let paths = Paths::under(dir.path());
        s.sidebar.tree.select("Scratch");
        begin_delete(&mut s);
        assert!(!paths.collection_dir("Scratch").join("ping.toml").exists());
        assert_eq!(crate::trash::list(&paths).len(), 1);

        let undo = s
            .notice
            .as_ref()
            .and_then(|toast| toast.action.as_ref())
            .map(|action| action.action.clone())
            .expect("the toast offers an action");
        let Action::UndoDelete(entries) = undo else {
            panic!("the toast action is Undo");
        };
        apply(&mut s, Action::UndoDelete(entries));
        assert!(paths.collection_dir("Scratch").join("ping.toml").exists());
        assert!(crate::trash::list(&paths).is_empty());
    }

    #[test]
    fn delete_moves_file_and_history_to_trash_at_once_and_offers_undo() {
        let (dir, mut s) = loaded();
        let paths = Paths::under(dir.path());
        s.sidebar.tree.set_expanded("Scratch", true);
        open_node(&mut s, "Scratch/ping.toml");
        s.history.push(
            crate::history::Entry::new(1, scenes::sample_reply(), false),
            5,
        );
        crate::history::save(&paths.history_file("Scratch", "ping.toml"), &s.history).unwrap();

        begin_delete(&mut s);
        assert!(!paths.collection_dir("Scratch").join("ping.toml").exists());
        assert!(!paths.history_file("Scratch", "ping.toml").exists());
        assert!(s.open.is_none());
        assert_eq!(
            crate::trash::list(&paths).len(),
            1,
            "the item waits in Trash"
        );
        assert!(s.sidebar.tree.cursor().is_some());
        assert!(
            matches!(
                s.notice.as_ref().and_then(|toast| toast.action.as_ref()),
                Some(action) if matches!(action.action, Action::UndoDelete(_))
            ),
            "the toast offers Undo"
        );
    }

    #[test]
    fn toggle_collapses_and_restores_the_pane_and_releases_the_keys() {
        let (_dir, mut s) = loaded();
        s.sidebar.keys = true;
        toggle(&mut s);
        assert_eq!(s.sidebar.pane.shown_width(), 0.0);
        assert!(!s.sidebar.keys);
        toggle(&mut s);
        assert!(s.sidebar.pane.shown_width() > 0.0);
    }

    #[test]
    fn set_width_resizes_the_pane() {
        let (_dir, mut s) = loaded();
        set_width(&mut s, 320.0);
        assert_eq!(s.sidebar.pane.width(), 320.0);
    }

    #[test]
    fn opening_an_unknown_node_does_nothing_and_a_folder_toggles() {
        let (_dir, mut s) = loaded();
        assert!(open_node(&mut s, "nope").is_empty());
        let expanded = s.sidebar.tree.is_expanded("Scratch/users");
        open_node(&mut s, "Scratch/users");
        assert_ne!(s.sidebar.tree.is_expanded("Scratch/users"), expanded);
    }

    #[test]
    fn the_editor_request_merges_the_saved_request_with_the_draft() {
        let (_dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        open_node(&mut s, "Scratch/ping.toml");
        s.method = Method::Put;
        s.draft
            .headers
            .push(crate::request_editor::Field::new("X-A", "b"));
        let request = editor_request(&s).unwrap();
        assert_eq!(request.method, Method::Put);
        assert_eq!(request.headers, vec![apix_core::KeyValue::new("X-A", "b")]);
        assert_eq!(request.url, "https://a.test/ping");
    }

    #[test]
    fn flush_autosave_writes_the_draft_and_clears_the_pending_save() {
        let (dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        open_node(&mut s, "Scratch/ping.toml");
        s.draft
            .headers
            .push(crate::request_editor::Field::new("X-Test", "1"));
        autosave_tick(&mut s, 0.0);
        assert!(s.autosave.is_some(), "a save is pending");
        flush_autosave(&mut s);
        assert!(s.autosave.is_none());
        let text =
            std::fs::read_to_string(dir.path().join("collections/Scratch/ping.toml")).unwrap();
        assert!(text.contains("X-Test"), "{text}");
    }

    #[test]
    fn switching_requests_saves_the_open_one_first() {
        let (dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        open_node(&mut s, "Scratch/ping.toml");
        s.draft
            .headers
            .push(crate::request_editor::Field::new("X-Before-Switch", "1"));
        open_node(&mut s, "Scratch/users/list.toml");
        let text =
            std::fs::read_to_string(dir.path().join("collections/Scratch/ping.toml")).unwrap();
        assert!(text.contains("X-Before-Switch"), "{text}");
        assert_eq!(s.open.as_ref().unwrap().rel, "users/list.toml");
    }

    #[test]
    fn closing_the_context_menu_clears_its_target() {
        let (_dir, mut s) = loaded();
        open_context_menu(
            &mut s,
            "Scratch/ping.toml",
            PointerPress { x: 10.0, y: 20.0 },
        );
        assert!(s.sidebar.context_point.is_some());
        close_context_menu(&mut s);
        assert!(s.sidebar.context_point.is_none());
        assert!(s.sidebar.context_target.is_none());
    }

    #[test]
    fn context_rename_and_delete_act_on_the_target_row() {
        let (dir, mut s) = loaded();
        open_context_menu(
            &mut s,
            "Scratch/ping.toml",
            PointerPress { x: 10.0, y: 20.0 },
        );
        rename_context_request(&mut s);
        assert!(s.sidebar.rename.is_some());
        cancel_rename(&mut s);

        open_context_menu(
            &mut s,
            "Scratch/ping.toml",
            PointerPress { x: 10.0, y: 20.0 },
        );
        delete_context_request(&mut s);
        assert!(!dir.path().join("collections/Scratch/ping.toml").exists());
    }

    #[test]
    fn context_duplicate_works_on_a_folder_subtree() {
        let (dir, mut s) = loaded();
        open_context_menu(&mut s, "Scratch/users", PointerPress { x: 10.0, y: 20.0 });
        duplicate_context_item(&mut s);
        let copy = dir.path().join("collections/Scratch/users-copy");
        assert!(copy.join("list.toml").exists(), "the subtree is copied");
    }

    #[test]
    fn a_collection_gets_a_context_menu() {
        let (_dir, mut s) = loaded();
        open_context_menu(&mut s, "Scratch", PointerPress { x: 10.0, y: 20.0 });
        assert!(s.sidebar.context_point.is_some());
        assert_eq!(s.sidebar.context_target.as_deref(), Some("Scratch"));
    }

    #[test]
    fn context_duplicate_copies_a_collection_and_selects_it() {
        let (dir, mut s) = loaded();
        let paths = Paths::under(dir.path());
        s.sidebar.tree.select("Scratch");
        duplicate_context_item(&mut s);
        let copy = paths.collection_dir("scratch-copy");
        assert!(copy.join("ping.toml").exists());
        assert!(copy.join("users/list.toml").exists());
        assert_eq!(cursor_id(&s), "scratch-copy");
        assert_eq!(
            s.sidebar.tree.get("scratch-copy").unwrap().name,
            "Scratch copy"
        );
    }

    #[test]
    fn the_undo_action_restores_a_deleted_row() {
        let (dir, mut s) = loaded();
        let paths = Paths::under(dir.path());
        s.sidebar.tree.set_expanded("Scratch", true);
        s.sidebar.tree.select("Scratch/ping.toml");
        begin_delete(&mut s);
        assert!(!paths.collection_dir("Scratch").join("ping.toml").exists());

        let undo = s
            .notice
            .as_ref()
            .and_then(|toast| toast.action.as_ref())
            .map(|action| action.action.clone())
            .expect("the toast offers an action");
        let Action::UndoDelete(entries) = undo else {
            panic!("the toast action is Undo");
        };
        apply(&mut s, Action::UndoDelete(entries));
        assert!(paths.collection_dir("Scratch").join("ping.toml").exists());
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
        s.touch();
        let effects = autosave_tick(&mut s, 2.0);
        assert!(matches!(effects.as_slice(), [Effect::WakeAfter(d)] if *d == AUTOSAVE_DELAY));
        assert!(autosave_tick(&mut s, 2.2).is_empty());
        let on_disk =
            || std::fs::read_to_string(dir.path().join("collections/Scratch/ping.toml")).unwrap();
        assert!(!on_disk().contains("changed"));

        s.url = TextEdit::new("https://a.test/changed-again");
        s.touch();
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
    fn autosave_ticks_rebuild_the_request_once_per_edit_not_per_frame() {
        let (_dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        open_node(&mut s, "Scratch/ping.toml");
        s.draft.body.mode = crate::request_editor::BodyMode::Graphql;
        s.draft.body.graphql_query = TextEdit::new("query { id }");
        s.draft.body.graphql_variables =
            TextEdit::new(format!("{{\"key\": \"{}\"}}", "value ".repeat(200_000)));
        s.touch();
        crate::request_editor::reset_to_request_calls();
        for frame in 0..100 {
            // All before the debounce deadline, so the count covers the per-frame check only.
            autosave_tick(&mut s, f64::from(frame) * 0.001);
        }
        assert_eq!(
            crate::request_editor::to_request_calls(),
            1,
            "the request is rebuilt once per edit, not once per tick"
        );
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
                crate::history::Entry::new(at, scenes::sample_reply(), false),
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

    fn loaded_request(generation: u64, at: u64) -> LoadedRequest {
        let mut history = crate::history::History::default();
        history.push(
            crate::history::Entry::new(at, scenes::sample_reply(), false),
            5,
        );
        LoadedRequest {
            generation,
            draft: request_editor::Draft::default(),
            baseline_body: request_editor::BodyDraft::default(),
            environments: EnvironmentSet::default(),
            environment_path: None,
            history,
        }
    }

    #[test]
    fn a_stale_open_result_never_replaces_a_newer_open() {
        let (_dir, mut s) = loaded();
        s.sidebar.tree.set_expanded("Scratch", true);
        open_node(&mut s, "Scratch/ping.toml");
        let generation = s.open_generation;
        assert!(generation > 0);

        crate::state::deliver_request_loaded(&mut s, loaded_request(generation - 1, 99));
        assert!(
            s.history.entries().iter().all(|entry| entry.at != 99),
            "an older read must not land on the request opened after it"
        );

        crate::state::deliver_request_loaded(&mut s, loaded_request(generation, 42));
        assert_eq!(s.history.entries()[0].at, 42, "the matching one lands");
    }

    #[test]
    fn a_stale_workspace_read_does_not_replace_a_newer_tree() {
        let (_dir, mut s) = loaded();
        assert!(s.sidebar.load_generation > 0);
        let stale = s.sidebar.load_generation - 1;
        apply_workspace_result(&mut s, stale, Ok(workspace::new_tree()));
        assert!(
            s.sidebar.tree.contains("Scratch"),
            "a read that started before the newest one is dropped"
        );
    }
}
