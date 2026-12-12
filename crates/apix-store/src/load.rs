use std::fs;
use std::path::{Path, PathBuf};

use apix_core::{Collection, Item};

use crate::disk::{FOLDER_FILE, REQUEST_EXTENSION, read_folder_meta, read_request};
use crate::error::{LoadWarning, StoreError};

/// Mirrors one `Item`: where it lives, relative to the collection directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathNode {
    pub rel_path: PathBuf,
    /// Empty for requests.
    pub children: Vec<PathNode>,
}

#[derive(Debug, Clone)]
pub struct LoadedCollection {
    pub collection: Collection,
    /// Parallel to `collection.items`, recursively, index for index.
    pub paths: Vec<PathNode>,
    pub warnings: Vec<LoadWarning>,
}

impl LoadedCollection {
    /// Path of the item reached by following `indices` through the tree.
    pub fn path_at(&self, indices: &[usize]) -> Option<&Path> {
        let (first, rest) = indices.split_first()?;
        let mut node = self.paths.get(*first)?;
        for index in rest {
            node = node.children.get(*index)?;
        }
        Some(&node.rel_path)
    }
}

pub fn load_collection(dir: &Path) -> Result<LoadedCollection, StoreError> {
    let metadata = fs::metadata(dir).map_err(|e| StoreError::io(dir, e))?;
    if !metadata.is_dir() {
        return Err(StoreError::NotFound(dir.to_path_buf()));
    }
    let mut warnings = Vec::new();
    let meta = folder_meta_or_warn(dir, Path::new(""), &mut warnings);
    let name = meta.name.clone().unwrap_or_else(|| dir_name(dir));
    let (items, paths) = load_children(dir, Path::new(""), meta.order, &mut warnings)?;
    Ok(LoadedCollection {
        collection: Collection { name, items },
        paths,
        warnings,
    })
}

fn dir_name(dir: &Path) -> String {
    let canonical = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    canonical
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn folder_meta_or_warn(
    dir: &Path,
    rel_dir: &Path,
    warnings: &mut Vec<LoadWarning>,
) -> crate::dto::FolderFile {
    read_folder_meta(dir).unwrap_or_else(|error| {
        warnings.push(LoadWarning {
            path: rel_dir.join(FOLDER_FILE),
            message: error.to_string(),
        });
        Default::default()
    })
}

struct Entry {
    slug: String,
    path: PathBuf,
    is_dir: bool,
}

fn list_entries(dir: &Path) -> Result<Vec<Entry>, StoreError> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| StoreError::io(dir, e))? {
        let entry = entry.map_err(|e| StoreError::io(dir, e))?;
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if file_name.starts_with('.') || file_name == FOLDER_FILE {
            continue;
        }
        let path = entry.path();
        let is_dir = path.is_dir();
        let slug = if is_dir {
            file_name
        } else {
            match file_name.strip_suffix(&format!(".{REQUEST_EXTENSION}")) {
                Some(stem) => stem.to_string(),
                None => continue,
            }
        };
        entries.push(Entry { slug, path, is_dir });
    }
    Ok(entries)
}

/// Listed slugs first, in listed order; everything else alphabetically (folders before a
/// same-named request so the result is deterministic).
fn sort_entries(entries: &mut [Entry], order: &[String]) {
    entries.sort_by(|a, b| {
        let position = |entry: &Entry| order.iter().position(|slug| *slug == entry.slug);
        match (position(a), position(b)) {
            (Some(x), Some(y)) => x.cmp(&y).then(b.is_dir.cmp(&a.is_dir)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.slug.cmp(&b.slug).then(b.is_dir.cmp(&a.is_dir)),
        }
    });
}

fn load_children(
    dir: &Path,
    rel_dir: &Path,
    order: Vec<String>,
    warnings: &mut Vec<LoadWarning>,
) -> Result<(Vec<Item>, Vec<PathNode>), StoreError> {
    let mut entries = list_entries(dir)?;
    sort_entries(&mut entries, &order);
    let mut items = Vec::new();
    let mut nodes = Vec::new();
    for entry in entries {
        let file_name = entry
            .path
            .file_name()
            .map(PathBuf::from)
            .unwrap_or_default();
        let rel_path = rel_dir.join(file_name);
        if entry.is_dir {
            let meta = folder_meta_or_warn(&entry.path, &rel_path, warnings);
            let name = meta.name.clone().unwrap_or_else(|| entry.slug.clone());
            let (children, child_nodes) =
                load_children(&entry.path, &rel_path, meta.order, warnings)?;
            items.push(Item::Folder {
                name,
                items: children,
            });
            nodes.push(PathNode {
                rel_path,
                children: child_nodes,
            });
        } else {
            match read_request(&entry.path) {
                Ok(request) => {
                    items.push(Item::Request(request));
                    nodes.push(PathNode {
                        rel_path,
                        children: Vec::new(),
                    });
                }
                Err(error) => warnings.push(LoadWarning {
                    path: rel_path,
                    message: error.to_string(),
                }),
            }
        }
    }
    Ok((items, nodes))
}
