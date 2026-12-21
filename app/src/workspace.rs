//! The sidebar's tree: every collection in the workspace folder, built from `apix-store`.

use std::fs;
use std::io;
use std::path::Path;

use apix_core::{Collection, Item, Method, Request};
use apix_store::{PathNode, load_collection, save_collection};
use rune_kit::TreeModel;

pub const TREE_KEY: &str = "sidebar-tree";
pub const FIRST_COLLECTION: &str = "Scratch";

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Collection,
    Folder,
    /// The request as last read or saved, so opening it needs no disk access.
    Request(Box<Request>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub name: String,
    pub kind: Kind,
    /// Directory name of the collection under the workspace root.
    pub collection: String,
    /// Path inside the collection, `/`-separated, empty for the collection itself.
    pub rel: String,
}

impl Node {
    pub fn id(&self) -> String {
        node_id(&self.collection, &self.rel)
    }

    pub fn is_request(&self) -> bool {
        matches!(self.kind, Kind::Request(_))
    }

    pub fn is_folder(&self) -> bool {
        matches!(self.kind, Kind::Folder)
    }

    /// Rows a person can drag: requests and folders to move, collections to reorder.
    pub fn is_draggable(&self) -> bool {
        self.is_request() || self.is_folder() || self.kind == Kind::Collection
    }

    /// Rows a drag can land inside: folders and collections.
    pub fn is_container(&self) -> bool {
        matches!(self.kind, Kind::Folder | Kind::Collection)
    }

    pub fn request(&self) -> Option<&Request> {
        match &self.kind {
            Kind::Request(request) => Some(request),
            _ => None,
        }
    }

    pub fn method(&self) -> Option<&Method> {
        self.request().map(|request| &request.method)
    }

    /// The folder new items go into when this row is selected: a folder or collection itself,
    /// a request's parent.
    pub fn container_rel(&self) -> String {
        match self.kind {
            Kind::Request(_) => self
                .rel
                .rsplit_once('/')
                .map_or(String::new(), |(parent, _)| parent.to_string()),
            _ => self.rel.clone(),
        }
    }
}

pub fn node_id(collection: &str, rel: &str) -> String {
    if collection.is_empty() {
        rel.to_string()
    } else if rel.is_empty() {
        collection.to_string()
    } else {
        format!("{collection}/{rel}")
    }
}

pub fn label(node: &Node) -> &str {
    &node.name
}

pub fn new_tree() -> TreeModel<Node> {
    TreeModel::new().key(TREE_KEY)
}

/// Reads every collection folder under `root`, creating the root and a first empty
/// collection when the workspace is new.
pub fn load(root: &Path) -> io::Result<TreeModel<Node>> {
    fs::create_dir_all(root)?;
    let mut dirs = apix_store::collection_order(root).map_err(io::Error::other)?;
    if dirs.is_empty() {
        let first = root.join(FIRST_COLLECTION);
        save_collection(
            &first,
            &Collection {
                name: FIRST_COLLECTION.into(),
                items: Vec::new(),
            },
        )
        .map_err(io::Error::other)?;
        dirs.push(FIRST_COLLECTION.into());
    }
    let mut tree = new_tree();
    for dir_name in dirs {
        let Ok(loaded) = load_collection(&root.join(&dir_name)) else {
            continue;
        };
        let collection = Node {
            name: loaded.collection.name.clone(),
            kind: Kind::Collection,
            collection: dir_name.clone(),
            rel: String::new(),
        };
        let id = collection.id();
        tree.insert(None, id.clone(), collection);
        insert_items(
            &mut tree,
            &id,
            &dir_name,
            &loaded.collection.items,
            &loaded.paths,
        );
        tree.set_expanded(&id, true);
    }
    Ok(tree)
}

fn insert_items(
    tree: &mut TreeModel<Node>,
    parent: &str,
    collection: &str,
    items: &[Item],
    paths: &[PathNode],
) {
    for (item, path) in items.iter().zip(paths) {
        let rel = path.rel_path.to_string_lossy().replace('\\', "/");
        let (name, kind) = match item {
            Item::Folder { name, .. } => (name.clone(), Kind::Folder),
            Item::Request(request) => (
                request.name.clone(),
                Kind::Request(Box::new(request.clone())),
            ),
        };
        let node = Node {
            name,
            kind,
            collection: collection.to_string(),
            rel,
        };
        let id = node.id();
        tree.insert(Some(parent), id.clone(), node);
        if let Item::Folder { items, .. } = item {
            insert_items(tree, &id, collection, items, &path.children);
        }
    }
}

pub fn has_requests(tree: &TreeModel<Node>) -> bool {
    tree.children(None)
        .any(|root| tree.subtree(root).any(Node::is_request))
}

#[cfg(test)]
mod tests {
    use super::*;
    use apix_core::Request;
    use apix_store::{create_folder, create_request};

    fn named(name: &str, method: Method) -> Request {
        Request {
            name: name.into(),
            method,
            url: "https://example.com".into(),
            ..Request::default()
        }
    }

    fn ids(tree: &TreeModel<Node>) -> Vec<String> {
        (0..tree.visible_len())
            .filter_map(|row| tree.visible_id(row).map(str::to_string))
            .collect()
    }

    #[test]
    fn a_new_workspace_is_created_with_one_empty_scratch_collection() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("collections");
        let tree = load(&root).unwrap();
        assert!(root.join("Scratch").is_dir());
        assert_eq!(ids(&tree), vec!["Scratch"]);
        assert!(!has_requests(&tree));
    }

    #[test]
    fn loading_again_does_not_seed_a_second_collection() {
        let dir = tempfile::tempdir().unwrap();
        load(dir.path()).unwrap();
        let tree = load(dir.path()).unwrap();
        assert_eq!(ids(&tree), vec!["Scratch"]);
    }

    #[test]
    fn collections_folders_and_requests_nest_with_path_ids() {
        let dir = tempfile::tempdir().unwrap();
        let scratch = dir.path().join("Scratch");
        load(dir.path()).unwrap();
        let folder = create_folder(&scratch, Path::new(""), "Users").unwrap();
        create_request(&scratch, &folder, &named("List users", Method::Get)).unwrap();
        create_request(&scratch, Path::new(""), &named("Ping", Method::Post)).unwrap();

        let tree = load(dir.path()).unwrap();
        assert_eq!(
            ids(&tree),
            vec!["Scratch", "Scratch/ping.toml", "Scratch/users",],
            "folders start collapsed, so their requests are not rows yet"
        );
        let ping = tree.get("Scratch/ping.toml").unwrap();
        assert_eq!(ping.method(), Some(&Method::Post));
        assert_eq!(
            tree.get("Scratch/users/list-users.toml").unwrap().name,
            "List users"
        );
        assert!(has_requests(&tree));
    }

    #[test]
    fn node_ids_join_collection_and_relative_path() {
        assert_eq!(node_id("Scratch", ""), "Scratch");
        assert_eq!(node_id("Scratch", "a/b.toml"), "Scratch/a/b.toml");
        assert_eq!(
            node_id("", "Scratch"),
            "Scratch",
            "an item trashed outside a collection keeps its own path"
        );
        let node = Node {
            name: "Label".into(),
            kind: Kind::Folder,
            collection: "C".into(),
            rel: "x".into(),
        };
        assert_eq!(node.id(), "C/x");
        assert_eq!(label(&node), "Label");
        assert!(node.request().is_none());
        assert!(node.method().is_none());
        assert!(!node.is_request());
    }

    #[test]
    fn collection_directories_sort_case_insensitively_and_skip_hidden_ones() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["beta", "Alpha", ".hidden"] {
            std::fs::create_dir_all(dir.path().join(name)).unwrap();
        }
        std::fs::write(dir.path().join("a-file.txt"), "x").unwrap();
        let tree = load(dir.path()).unwrap();
        assert_eq!(ids(&tree), vec!["Alpha", "beta"]);
    }

    #[test]
    fn a_malformed_collection_is_skipped_but_the_rest_loads() {
        let dir = tempfile::tempdir().unwrap();
        load(dir.path()).unwrap();
        let broken = dir.path().join("Broken");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("bad.toml"), "not = [valid").unwrap();
        let tree = load(dir.path()).unwrap();
        let rows = ids(&tree);
        assert!(rows.contains(&"Scratch".to_string()));
        assert!(
            rows.contains(&"Broken".to_string()),
            "a collection with one bad request still shows its other rows"
        );
    }

    #[test]
    fn folders_are_collapsed_until_the_collection_row_expands() {
        let dir = tempfile::tempdir().unwrap();
        load(dir.path()).unwrap();
        let scratch = dir.path().join("Scratch");
        let folder = create_folder(&scratch, Path::new(""), "Nested").unwrap();
        create_request(&scratch, &folder, &named("Inside", Method::Get)).unwrap();
        let tree = load(dir.path()).unwrap();
        assert!(tree.is_expanded("Scratch"));
        assert!(!tree.is_expanded("Scratch/nested"));
    }

    #[test]
    fn has_requests_sees_through_folders() {
        let dir = tempfile::tempdir().unwrap();
        load(dir.path()).unwrap();
        let scratch = dir.path().join("Scratch");
        let folder = create_folder(&scratch, Path::new(""), "Deep").unwrap();
        assert!(!has_requests(&load(dir.path()).unwrap()));
        create_request(&scratch, &folder, &named("Hidden", Method::Get)).unwrap();
        assert!(has_requests(&load(dir.path()).unwrap()));
    }

    #[test]
    fn a_container_is_the_folder_itself_or_a_requests_parent() {
        let request = Node {
            name: "r".into(),
            kind: Kind::Request(Box::default()),
            collection: "C".into(),
            rel: "a/b/r.toml".into(),
        };
        assert_eq!(request.container_rel(), "a/b");
        let folder = Node {
            kind: Kind::Folder,
            rel: "a/b".into(),
            ..request.clone()
        };
        assert_eq!(folder.container_rel(), "a/b");
        let top = Node {
            rel: "r.toml".into(),
            ..request
        };
        assert_eq!(top.container_rel(), "");
    }

    /// Reads 500 request files, the shape a real workspace grows into. Run with
    /// `cargo test -p apix --release -- --ignored workspace_load`.
    #[test]
    #[ignore]
    fn workspace_load_of_five_hundred_requests() {
        let dir = tempfile::tempdir().unwrap();
        load(dir.path()).unwrap();
        let scratch = dir.path().join("Scratch");
        let folder = create_folder(&scratch, Path::new(""), "bulk").unwrap();
        for at in 0..500 {
            let request = named(&format!("Request {at}"), Method::Get);
            create_request(&scratch, &folder, &request).unwrap();
        }
        let started = std::time::Instant::now();
        let tree = load(dir.path()).unwrap();
        let elapsed = started.elapsed();
        println!("workspace::load of 500 requests took {elapsed:?}");
        assert_eq!(tree.children(Some("Scratch/bulk")).count(), 500);
    }
}
