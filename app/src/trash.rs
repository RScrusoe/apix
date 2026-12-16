//! Deleted requests and folders wait in Trash for a fixed retention period, then purge.
//!
//! Each deleted item becomes one directory under the trash root holding its files, its
//! response history, and a `meta.toml` with where it came from and when it was deleted.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::Paths;

/// How long a deleted item can be restored before it is purged.
pub const RETENTION: std::time::Duration = std::time::Duration::from_secs(14 * 24 * 60 * 60);

const META: &str = "meta.toml";
const ITEM: &str = "item";
const HISTORY: &str = "history";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Meta {
    collection: String,
    rel: String,
    name: String,
    is_request: bool,
    deleted_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashEntry {
    /// Directory name inside the trash root.
    pub id: String,
    pub collection: String,
    pub rel: String,
    pub name: String,
    pub is_request: bool,
    pub deleted_at: u64,
}

impl TrashEntry {
    fn dir(&self, paths: &Paths) -> PathBuf {
        paths.trash_root().join(&self.id)
    }
}

/// Moves one request or folder (with its history) into Trash and returns what was trashed,
/// so the caller can offer Undo.
pub fn trash(
    paths: &Paths,
    collection: &str,
    rel: &str,
    name: &str,
    is_request: bool,
    now: u64,
) -> io::Result<TrashEntry> {
    let item = paths.collection_dir(collection).join(rel);
    let entry_dir = new_entry_dir(&paths.trash_root(), now)?;
    let moved = move_path(&item, &entry_dir.join(ITEM));
    if let Err(error) = moved {
        let _ = fs::remove_dir_all(&entry_dir);
        return Err(error);
    }
    let history = if is_request {
        paths.history_file(collection, rel)
    } else {
        paths.history_dir(collection, rel)
    };
    if history.exists() {
        let _ = move_path(&history, &entry_dir.join(HISTORY));
    }
    let meta = Meta {
        collection: collection.to_string(),
        rel: rel.to_string(),
        name: name.to_string(),
        is_request,
        deleted_at: now,
    };
    let text = toml::to_string(&meta).map_err(io::Error::other)?;
    fs::write(entry_dir.join(META), text)?;
    Ok(TrashEntry {
        id: entry_dir
            .file_name()
            .map(|id| id.to_string_lossy().into_owned())
            .unwrap_or_default(),
        collection: meta.collection,
        rel: meta.rel,
        name: meta.name,
        is_request,
        deleted_at: now,
    })
}

/// Every trashed item, newest first. Unreadable entries are skipped.
pub fn list(paths: &Paths) -> Vec<TrashEntry> {
    let mut entries: Vec<TrashEntry> = read_entries(paths)
        .into_iter()
        .map(|(_, entry)| entry)
        .collect();
    entries.sort_by(|a, b| b.deleted_at.cmp(&a.deleted_at).then(a.id.cmp(&b.id)));
    entries
}

/// Removes entries older than [`RETENTION`]; returns how many went.
pub fn purge(paths: &Paths, now: u64) -> usize {
    let expired: Vec<(PathBuf, TrashEntry)> = read_entries(paths)
        .into_iter()
        .filter(|(_, entry)| now.saturating_sub(entry.deleted_at) >= RETENTION.as_secs())
        .collect();
    let mut removed = 0;
    for (dir, _) in expired {
        if fs::remove_dir_all(&dir).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Puts an entry back where it came from, or beside it with a new name, and returns the
/// restored path relative to its collection.
pub fn restore(paths: &Paths, entry: &TrashEntry) -> io::Result<String> {
    let dir = entry.dir(paths);
    let rel = free_rel(paths, entry)?;
    let target = paths.collection_dir(&entry.collection).join(&rel);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    move_path(&dir.join(ITEM), &target)?;
    let history = dir.join(HISTORY);
    if history.exists() {
        let to = if entry.is_request {
            paths.history_file(&entry.collection, &rel)
        } else {
            paths.history_dir(&entry.collection, &rel)
        };
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        move_path(&history, &to)?;
    }
    fs::remove_dir_all(&dir)?;
    Ok(rel)
}

pub fn empty(paths: &Paths) -> io::Result<()> {
    let root = paths.trash_root();
    if !root.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(&root)? {
        let path = entry?.path();
        if path.is_dir() {
            fs::remove_dir_all(&path)?;
        }
    }
    Ok(())
}

fn read_entries(paths: &Paths) -> Vec<(PathBuf, TrashEntry)> {
    let root = paths.trash_root();
    let Ok(dirs) = fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for dir in dirs.flatten().map(|entry| entry.path()) {
        if !dir.is_dir() {
            continue;
        }
        let Ok(text) = fs::read_to_string(dir.join(META)) else {
            continue;
        };
        let Ok(meta) = toml::from_str::<Meta>(&text) else {
            continue;
        };
        let Some(id) = dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            continue;
        };
        found.push((
            dir,
            TrashEntry {
                id,
                collection: meta.collection,
                rel: meta.rel,
                name: meta.name,
                is_request: meta.is_request,
                deleted_at: meta.deleted_at,
            },
        ));
    }
    found
}

fn new_entry_dir(root: &Path, now: u64) -> io::Result<PathBuf> {
    fs::create_dir_all(root)?;
    for counter in 0..1000 {
        let dir = root.join(format!("{now}-{counter}"));
        if !dir.exists() {
            fs::create_dir_all(&dir)?;
            return Ok(dir);
        }
    }
    Err(io::Error::other("the trash has no free slot"))
}

/// The original path if it is free, else a `-restored` sibling with a counter.
fn free_rel(paths: &Paths, entry: &TrashEntry) -> io::Result<String> {
    let original = Path::new(&entry.rel);
    let parent = original.parent().map(|p| p.to_string_lossy().into_owned());
    let file_name = original
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| entry.name.clone());
    let collection = paths.collection_dir(&entry.collection);
    let join = |name: &str| match &parent {
        Some(parent) if !parent.is_empty() => format!("{parent}/{name}"),
        _ => name.to_string(),
    };
    if !collection.join(&entry.rel).exists() {
        return Ok(entry.rel.clone());
    }
    let (stem, extension) = if entry.is_request {
        match file_name.rsplit_once('.') {
            Some((stem, extension)) => (stem.to_string(), Some(extension.to_string())),
            None => (file_name.clone(), None),
        }
    } else {
        (file_name.clone(), None)
    };
    for counter in 0..1000 {
        let suffix = if counter == 0 {
            "-restored".to_string()
        } else {
            format!("-restored-{counter}")
        };
        let candidate = match &extension {
            Some(extension) => format!("{stem}{suffix}.{extension}"),
            None => format!("{stem}{suffix}"),
        };
        let rel = join(&candidate);
        if !collection.join(&rel).exists() {
            return Ok(rel);
        }
    }
    Err(io::Error::other("no free name to restore to"))
}

/// `fs::rename`, falling back to a recursive copy when the two sides are on different volumes.
fn move_path(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if error.raw_os_error() == Some(libc_exdev()) => {
            copy_recursive(from, to)?;
            remove_any(from)
        }
        Err(error) => Err(error),
    }
}

fn libc_exdev() -> i32 {
    // EXDEV is 18 on every platform apix targets (macOS and Linux).
    18
}

fn copy_recursive(from: &Path, to: &Path) -> io::Result<()> {
    if from.is_dir() {
        fs::create_dir_all(to)?;
        for child in fs::read_dir(from)? {
            let child = child?;
            copy_recursive(&child.path(), &to.join(child.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to).map(|_| ())
    }
}

fn remove_any(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn workspace() -> (TempDir, Paths) {
        let dir = TempDir::new().unwrap();
        let paths = Paths::under(dir.path());
        fs::create_dir_all(paths.collection_dir("Scratch").join("users")).unwrap();
        (dir, paths)
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn trashing_moves_the_item_and_its_history_out_of_the_collection() {
        let (_dir, paths) = workspace();
        let item = paths.collection_dir("Scratch").join("users/list.toml");
        write(&item, "name = 'list'");
        write(&paths.history_file("Scratch", "users/list.toml"), "[]");

        trash(&paths, "Scratch", "users/list.toml", "List", true, 100).unwrap();

        assert!(!item.exists());
        assert!(!paths.history_file("Scratch", "users/list.toml").exists());
        let entries = list(&paths);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "List");
        assert_eq!(entries[0].rel, "users/list.toml");
        assert_eq!(entries[0].deleted_at, 100);
        assert!(entries[0].is_request);
    }

    #[test]
    fn restoring_returns_the_item_and_history_to_their_place() {
        let (_dir, paths) = workspace();
        let item = paths.collection_dir("Scratch").join("ping.toml");
        write(&item, "name = 'ping'");
        write(&paths.history_file("Scratch", "ping.toml"), "[]");
        trash(&paths, "Scratch", "ping.toml", "ping", true, 100).unwrap();

        let entry = list(&paths).remove(0);
        let rel = restore(&paths, &entry).unwrap();

        assert_eq!(rel, "ping.toml");
        assert_eq!(fs::read_to_string(&item).unwrap(), "name = 'ping'");
        assert!(paths.history_file("Scratch", "ping.toml").exists());
        assert!(list(&paths).is_empty());
    }

    #[test]
    fn restoring_a_folder_brings_its_whole_subtree_back() {
        let (_dir, paths) = workspace();
        let folder = paths.collection_dir("Scratch").join("users");
        write(&folder.join("list.toml"), "x");
        write(&folder.join("nested/one.toml"), "y");
        trash(&paths, "Scratch", "users", "users", false, 100).unwrap();
        assert!(!folder.exists());

        let entry = list(&paths).remove(0);
        assert_eq!(restore(&paths, &entry).unwrap(), "users");
        assert!(folder.join("nested/one.toml").exists());
    }

    #[test]
    fn restoring_over_a_taken_name_picks_a_free_one() {
        let (_dir, paths) = workspace();
        let item = paths.collection_dir("Scratch").join("ping.toml");
        write(&item, "old");
        trash(&paths, "Scratch", "ping.toml", "ping", true, 100).unwrap();
        write(&item, "new");

        let entry = list(&paths).remove(0);
        let rel = restore(&paths, &entry).unwrap();
        assert_eq!(rel, "ping-restored.toml");
        assert_eq!(fs::read_to_string(&item).unwrap(), "new");
    }

    #[test]
    fn purge_drops_only_entries_past_the_retention() {
        let (_dir, paths) = workspace();
        write(&paths.collection_dir("Scratch").join("old.toml"), "a");
        write(&paths.collection_dir("Scratch").join("new.toml"), "b");
        trash(&paths, "Scratch", "old.toml", "old", true, 0).unwrap();
        let now = RETENTION.as_secs();
        trash(&paths, "Scratch", "new.toml", "new", true, now).unwrap();

        assert_eq!(purge(&paths, now + 1), 1);
        let left = list(&paths);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, "new");
    }

    #[test]
    fn emptying_removes_every_entry() {
        let (_dir, paths) = workspace();
        write(&paths.collection_dir("Scratch").join("a.toml"), "a");
        write(&paths.collection_dir("Scratch").join("b.toml"), "b");
        trash(&paths, "Scratch", "a.toml", "a", true, 1).unwrap();
        trash(&paths, "Scratch", "b.toml", "b", true, 2).unwrap();
        empty(&paths).unwrap();
        assert!(list(&paths).is_empty());
        assert!(empty(&paths).is_ok(), "emptying an empty trash is fine");
    }

    #[test]
    fn trashing_a_missing_item_errors_and_leaves_no_entry() {
        let (_dir, paths) = workspace();
        let error = trash(&paths, "Scratch", "nope.toml", "nope", true, 1).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(list(&paths).is_empty());
    }

    #[test]
    fn two_deletions_at_the_same_time_get_distinct_ids() {
        let (_dir, paths) = workspace();
        for name in ["a", "b"] {
            write(
                &paths.collection_dir("Scratch").join(format!("{name}.toml")),
                "x",
            );
            trash(&paths, "Scratch", &format!("{name}.toml"), name, true, 7).unwrap();
        }
        let entries = list(&paths);
        assert_eq!(entries.len(), 2);
        assert_ne!(entries[0].id, entries[1].id);
        assert_eq!(entries[0].id, "7-0", "ties sort by id ascending");
    }

    #[test]
    fn restoring_recreates_a_deleted_parent_folder() {
        let (_dir, paths) = workspace();
        write(
            &paths.collection_dir("Scratch").join("users/list.toml"),
            "x",
        );
        trash(&paths, "Scratch", "users/list.toml", "list", true, 1).unwrap();
        fs::remove_dir_all(paths.collection_dir("Scratch").join("users")).ok();
        let entry = list(&paths).remove(0);
        assert_eq!(restore(&paths, &entry).unwrap(), "users/list.toml");
        assert!(
            paths
                .collection_dir("Scratch")
                .join("users/list.toml")
                .exists()
        );
    }

    #[test]
    fn restoring_a_folder_brings_back_its_history_directory() {
        let (_dir, paths) = workspace();
        write(
            &paths.collection_dir("Scratch").join("users/list.toml"),
            "x",
        );
        write(
            &paths.history_dir("Scratch", "users").join("list.json"),
            "[]",
        );
        trash(&paths, "Scratch", "users", "users", false, 1).unwrap();
        assert!(!paths.history_dir("Scratch", "users").exists());
        let entry = list(&paths).remove(0);
        restore(&paths, &entry).unwrap();
        assert!(
            paths
                .history_dir("Scratch", "users")
                .join("list.json")
                .exists()
        );
    }

    #[test]
    fn purge_keeps_an_entry_exactly_at_the_boundary_until_it_is_past() {
        let (_dir, paths) = workspace();
        write(&paths.collection_dir("Scratch").join("a.toml"), "a");
        trash(&paths, "Scratch", "a.toml", "a", true, 100).unwrap();
        let boundary = 100 + RETENTION.as_secs();
        assert_eq!(purge(&paths, boundary - 1), 0);
        assert_eq!(purge(&paths, boundary), 1);
    }

    #[test]
    fn unreadable_entries_are_skipped() {
        let (_dir, paths) = workspace();
        fs::create_dir_all(paths.trash_root().join("garbage")).unwrap();
        fs::write(paths.trash_root().join("garbage/meta.toml"), "not = [toml").unwrap();
        assert!(list(&paths).is_empty());
        assert_eq!(purge(&paths, u64::MAX), 0);
    }

    #[test]
    fn entries_are_listed_newest_first() {
        let (_dir, paths) = workspace();
        for (name, at) in [("a", 10), ("b", 30), ("c", 20)] {
            write(
                &paths.collection_dir("Scratch").join(format!("{name}.toml")),
                "x",
            );
            trash(&paths, "Scratch", &format!("{name}.toml"), name, true, at).unwrap();
        }
        let names: Vec<_> = list(&paths).into_iter().map(|entry| entry.name).collect();
        assert_eq!(names, ["b", "c", "a"]);
    }
}
