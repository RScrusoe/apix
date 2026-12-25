use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use apix_core::{Collection, Item, Request};

use crate::disk::{
    FOLDER_FILE, REQUEST_EXTENSION, read_folder_meta, read_request, resolve, write_folder_meta,
    write_request,
};
use crate::dto::FolderFile;
use crate::error::StoreError;
use crate::load::load_collection;
use crate::slug::{first_free, slugify, unique_slug};

fn request_file_name(slug: &str) -> String {
    format!("{slug}.{REQUEST_EXTENSION}")
}

fn slug_of(rel: &Path) -> String {
    let name = rel
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    name.strip_suffix(&format!(".{REQUEST_EXTENSION}"))
        .map(str::to_string)
        .unwrap_or(name)
}

fn existing_item(root: &Path, rel: &Path) -> Result<PathBuf, StoreError> {
    let has_name = rel
        .components()
        .any(|c| matches!(c, std::path::Component::Normal(_)));
    if !has_name {
        return Err(StoreError::InvalidPath(rel.to_path_buf()));
    }
    let path = resolve(root, rel)?;
    if path.exists() {
        Ok(path)
    } else {
        Err(StoreError::NotFound(rel.to_path_buf()))
    }
}

fn existing_dir(root: &Path, rel: &Path) -> Result<PathBuf, StoreError> {
    let path = resolve(root, rel)?;
    if path.is_dir() {
        Ok(path)
    } else {
        Err(StoreError::NotFound(rel.to_path_buf()))
    }
}

/// Lowercase slugs already used by children of `dir`, folders and requests share one namespace.
fn taken_slugs(dir: &Path) -> Result<HashSet<String>, StoreError> {
    let mut taken = HashSet::new();
    for entry in fs::read_dir(dir).map_err(|e| StoreError::io(dir, e))? {
        let entry = entry.map_err(|e| StoreError::io(dir, e))?;
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name.starts_with('.') || name == FOLDER_FILE {
            continue;
        }
        let suffix = format!(".{REQUEST_EXTENSION}");
        taken.insert(
            name.strip_suffix(&suffix)
                .map(str::to_string)
                .unwrap_or(name),
        );
    }
    Ok(taken)
}

fn edit_order(dir: &Path, edit: impl FnOnce(&mut Vec<String>)) -> Result<(), StoreError> {
    let mut meta = read_folder_meta(dir)?;
    let before = meta.order.clone();
    edit(&mut meta.order);
    if meta.order != before {
        write_folder_meta(dir, &meta)?;
    }
    Ok(())
}

/// New items only join an order list that already exists; otherwise they sort alphabetically.
fn order_push(dir: &Path, slug: &str) -> Result<(), StoreError> {
    edit_order(dir, |order| {
        if !order.is_empty() {
            order.push(slug.to_string());
        }
    })
}

fn order_remove(dir: &Path, slug: &str) -> Result<(), StoreError> {
    edit_order(dir, |order| order.retain(|s| s != slug))
}

fn order_replace(dir: &Path, old: &str, new: &str) -> Result<(), StoreError> {
    edit_order(dir, |order| {
        for slug in order.iter_mut().filter(|s| *s == old) {
            *slug = new.to_string();
        }
    })
}

/// Overwrites (or creates) the request file at `rel_path`.
pub fn save_request(root: &Path, rel_path: &Path, request: &Request) -> Result<(), StoreError> {
    let path = resolve(root, rel_path)?;
    if rel_path.extension().and_then(|e| e.to_str()) != Some(REQUEST_EXTENSION) {
        return Err(StoreError::InvalidPath(rel_path.to_path_buf()));
    }
    write_request(&path, request)
}

/// Creates `<slug>.toml` inside `parent_rel` (use `""` for the root); returns its relative path.
pub fn create_request(
    root: &Path,
    parent_rel: &Path,
    request: &Request,
) -> Result<PathBuf, StoreError> {
    let parent = existing_dir(root, parent_rel)?;
    let slug = unique_slug(&request.name, &taken_slugs(&parent)?);
    write_request(&parent.join(request_file_name(&slug)), request)?;
    order_push(&parent, &slug)?;
    Ok(parent_rel.join(request_file_name(&slug)))
}

/// Duplicates a request beside its source and returns the new relative path.
/// The copy's display name and file slug are both made unique among its siblings.
pub fn duplicate_request(root: &Path, rel_path: &Path) -> Result<PathBuf, StoreError> {
    let path = existing_item(root, rel_path)?;
    if !path.is_file()
        || rel_path
            .extension()
            .and_then(|extension| extension.to_str())
            != Some(REQUEST_EXTENSION)
    {
        return Err(StoreError::NotARequest(rel_path.to_path_buf()));
    }

    let mut request = read_request(&path)?;
    let parent_rel = rel_path.parent().unwrap_or(Path::new(""));
    let parent = path.parent().unwrap_or(root);
    let taken = taken_slugs(parent)?;
    let base_name = format!("{} copy", request.name);
    let mut copy_name = base_name.clone();
    let mut suffix = 2;
    while taken.contains(&slugify(&copy_name).to_lowercase()) {
        copy_name = format!("{base_name} {suffix}");
        suffix += 1;
    }
    request.name = copy_name;
    create_request(root, parent_rel, &request)
}

/// Duplicates a folder with its whole subtree beside the source. The copy gets a unique name.
pub fn duplicate_folder(root: &Path, rel_path: &Path) -> Result<PathBuf, StoreError> {
    let path = existing_item(root, rel_path)?;
    if !path.is_dir() {
        return Err(StoreError::InvalidPath(rel_path.to_path_buf()));
    }
    let loaded = load_collection(&path)?;
    let name = format!("{} copy", loaded.collection.name);
    let parent_rel = rel_path.parent().unwrap_or(Path::new(""));
    let new_rel = create_folder(root, parent_rel, &name)?;
    save_collection(
        &root.join(&new_rel),
        &Collection {
            name,
            items: loaded.collection.items,
        },
    )?;
    Ok(new_rel)
}

/// Renames a top-level collection directory and its stored display name, keeping its place
/// in the workspace order. Returns the new collection directory name.
pub fn rename_collection(
    root: &Path,
    collection: &str,
    new_name: &str,
) -> Result<PathBuf, StoreError> {
    let order = collection_order(root)?;
    let renamed = rename(root, Path::new(collection), new_name)?;
    let new_slug = renamed.to_string_lossy().into_owned();
    let order = order
        .into_iter()
        .map(|name| {
            if name == collection {
                new_slug.clone()
            } else {
                name
            }
        })
        .collect();
    set_collection_order(root, order)?;
    Ok(renamed)
}

/// Duplicates a top-level collection with its whole tree under a unique `<name> copy`
/// name. Returns the new collection directory name.
pub fn duplicate_collection(root: &Path, collection: &str) -> Result<PathBuf, StoreError> {
    let path = existing_dir(root, Path::new(collection))?;
    let loaded = load_collection(&path)?;
    let taken = taken_slugs(root)?;
    let base = format!("{} copy", loaded.collection.name);
    let mut name = base.clone();
    let mut suffix = 2;
    while taken.contains(&slugify(&name).to_lowercase()) {
        name = format!("{base} {suffix}");
        suffix += 1;
    }
    let slug = unique_slug(&name, &taken);
    save_collection(
        &root.join(&slug),
        &Collection {
            name,
            items: loaded.collection.items,
        },
    )?;
    place_collection_after(root, collection, &slug)?;
    Ok(PathBuf::from(slug))
}

pub fn create_folder(root: &Path, parent_rel: &Path, name: &str) -> Result<PathBuf, StoreError> {
    let parent = existing_dir(root, parent_rel)?;
    let slug = unique_slug(name, &taken_slugs(&parent)?);
    let dir = parent.join(&slug);
    fs::create_dir(&dir).map_err(|e| StoreError::io(&dir, e))?;
    write_folder_meta(
        &dir,
        &FolderFile {
            name: Some(name.to_string()),
            order: Vec::new(),
        },
    )?;
    order_push(&parent, &slug)?;
    Ok(parent_rel.join(slug))
}

/// Renames the display name and moves the file or directory to the matching slug.
/// Returns the new relative path (unchanged when the slug stays the same).
pub fn rename(root: &Path, rel_path: &Path, new_name: &str) -> Result<PathBuf, StoreError> {
    let path = existing_item(root, rel_path)?;
    let parent = path.parent().unwrap_or(root).to_path_buf();
    let old_slug = slug_of(rel_path);
    let mut taken = taken_slugs(&parent)?;
    taken.remove(&old_slug.to_lowercase());
    let new_slug = unique_slug(new_name, &taken);
    let is_dir = path.is_dir();

    if is_dir {
        let mut meta = read_folder_meta(&path)?;
        meta.name = Some(new_name.to_string());
        write_folder_meta(&path, &meta)?;
    } else {
        let mut request = read_request(&path)?;
        request.name = new_name.to_string();
        write_request(&path, &request)?;
    }

    if new_slug == old_slug {
        return Ok(rel_path.to_path_buf());
    }
    let new_file_name = if is_dir {
        new_slug.clone()
    } else {
        request_file_name(&new_slug)
    };
    let new_path = parent.join(&new_file_name);
    fs::rename(&path, &new_path).map_err(|e| StoreError::io(&path, e))?;
    order_replace(&parent, &old_slug, &new_slug)?;
    Ok(rel_path.with_file_name(new_file_name))
}

/// Moves an item into another folder (`""` for the root), appending it to that folder's order
/// when one exists. Returns the new relative path.
pub fn move_item(
    root: &Path,
    rel_path: &Path,
    new_parent_rel: &Path,
) -> Result<PathBuf, StoreError> {
    move_item_between(root, rel_path, root, new_parent_rel)
}

/// Moves an item from one collection tree into a folder of another (or the same) one,
/// appending it to the destination's order when one exists. Returns the new relative path
/// inside `dest_root`.
pub fn move_item_between(
    source_root: &Path,
    rel_path: &Path,
    dest_root: &Path,
    new_parent_rel: &Path,
) -> Result<PathBuf, StoreError> {
    let path = existing_item(source_root, rel_path)?;
    let new_parent = existing_dir(dest_root, new_parent_rel)?;
    let old_parent = path.parent().unwrap_or(source_root).to_path_buf();
    if path.is_dir() && new_parent.starts_with(&path) {
        return Err(StoreError::MoveIntoSelf(rel_path.to_path_buf()));
    }
    if new_parent == old_parent {
        return Ok(rel_path.to_path_buf());
    }
    let old_slug = slug_of(rel_path);
    let new_slug = first_free(old_slug.clone(), &taken_slugs(&new_parent)?);
    let new_file_name = if path.is_dir() {
        new_slug.clone()
    } else {
        request_file_name(&new_slug)
    };
    let new_path = new_parent.join(&new_file_name);
    fs::rename(&path, &new_path).map_err(|e| StoreError::io(&path, e))?;
    order_remove(&old_parent, &old_slug)?;
    order_push(&new_parent, &new_slug)?;
    Ok(new_parent_rel.join(new_file_name))
}

/// Permanently removes a request file or a whole folder.
pub fn delete(root: &Path, rel_path: &Path) -> Result<(), StoreError> {
    let path = existing_item(root, rel_path)?;
    let parent = path.parent().unwrap_or(root).to_path_buf();
    let result = if path.is_dir() {
        fs::remove_dir_all(&path)
    } else {
        fs::remove_file(&path)
    };
    result.map_err(|e| StoreError::io(&path, e))?;
    order_remove(&parent, &slug_of(rel_path))
}

/// Persists a new child order for `parent_rel`; `order` holds slugs (file stems / dir names).
pub fn reorder(root: &Path, parent_rel: &Path, order: Vec<String>) -> Result<(), StoreError> {
    let parent = existing_dir(root, parent_rel)?;
    let mut meta = read_folder_meta(&parent)?;
    meta.order = order;
    write_folder_meta(&parent, &meta)
}

fn collection_dirs(root: &Path) -> Result<Vec<String>, StoreError> {
    let mut names = Vec::new();
    for entry in fs::read_dir(root).map_err(|e| StoreError::io(root, e))? {
        let entry = entry.map_err(|e| StoreError::io(root, e))?;
        if !entry.path().is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with('.') {
            names.push(name);
        }
    }
    names.sort_by_key(|name| name.to_lowercase());
    Ok(names)
}

/// The workspace's collections in shown order: those the stored order lists, in that
/// order, then any others alphabetically (so a new or imported collection lands last).
pub fn collection_order(root: &Path) -> Result<Vec<String>, StoreError> {
    let mut names = collection_dirs(root)?;
    let order = read_folder_meta(root)?.order;
    names.sort_by_key(|name| {
        order
            .iter()
            .position(|slug| slug == name)
            .unwrap_or(usize::MAX)
    });
    Ok(names)
}

/// Persists the workspace's collection order (directory names).
pub fn set_collection_order(root: &Path, order: Vec<String>) -> Result<(), StoreError> {
    let mut meta = read_folder_meta(root)?;
    if meta.order == order {
        return Ok(());
    }
    meta.order = order;
    write_folder_meta(root, &meta)
}

/// Makes `collection` the last one in the stored order, materializing the order from the
/// shown tree first when the workspace has none yet.
pub fn append_collection(root: &Path, collection: &str) -> Result<(), StoreError> {
    let mut order = collection_order(root)?;
    order.retain(|name| name != collection);
    order.push(collection.to_string());
    set_collection_order(root, order)
}

/// Moves `new` to sit right after `original` in the stored order.
pub fn place_collection_after(root: &Path, original: &str, new: &str) -> Result<(), StoreError> {
    let mut order = collection_order(root)?;
    order.retain(|name| name != new);
    let at = order
        .iter()
        .position(|name| name == original)
        .map_or(order.len(), |at| at + 1);
    order.insert(at, new.to_string());
    set_collection_order(root, order)
}

/// Writes a whole collection tree, creating `dir` if needed. Files whose slug matches an
/// existing one are overwritten; unrelated files are left alone.
pub fn save_collection(dir: &Path, collection: &Collection) -> Result<(), StoreError> {
    write_tree(dir, &collection.name, &collection.items)
}

fn write_tree(dir: &Path, name: &str, items: &[Item]) -> Result<(), StoreError> {
    fs::create_dir_all(dir).map_err(|e| StoreError::io(dir, e))?;
    let mut taken = HashSet::new();
    let mut order = Vec::new();
    for item in items {
        let display_name = match item {
            Item::Folder { name, .. } => name,
            Item::Request(request) => &request.name,
        };
        let slug = unique_slug(display_name, &taken);
        taken.insert(slug.to_lowercase());
        match item {
            Item::Folder { name, items } => write_tree(&dir.join(&slug), name, items)?,
            Item::Request(request) => write_request(&dir.join(request_file_name(&slug)), request)?,
        }
        order.push(slug);
    }
    write_folder_meta(
        dir,
        &FolderFile {
            name: Some(name.to_string()),
            order,
        },
    )
}
