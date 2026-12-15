//! Reading and searching the workspace: every saved request, by path.

use std::fs;
use std::path::Path;

use apix_core::{Item, Request};
use apix_store::{PathNode, load_collection};

use crate::{Config, ToolError};

/// One saved request plus where it lives.
#[derive(Clone, Debug)]
pub struct Entry {
    /// Collection-relative path, e.g. `Scratch/folder/ping.toml`.
    pub id: String,
    pub collection: String,
    /// Folder display names above the request, empty at the collection root.
    pub folder: String,
    pub request: Request,
}

/// Every request in every collection, collections and folders in sorted order.
pub fn index(workspace: &Path) -> Result<Vec<Entry>, ToolError> {
    let mut entries = Vec::new();
    let dir = match fs::read_dir(workspace) {
        Ok(dir) => dir,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(entries),
        Err(error) => return Err(ToolError::Io(error)),
    };
    let mut collections: Vec<_> = dir
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    collections.sort();
    for path in collections {
        let collection = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let loaded = load_collection(&path)?;
        walk(
            &collection,
            "",
            &loaded.collection.items,
            &loaded.paths,
            &mut entries,
        );
    }
    Ok(entries)
}

fn walk(collection: &str, folder: &str, items: &[Item], paths: &[PathNode], out: &mut Vec<Entry>) {
    for (item, node) in items.iter().zip(paths) {
        match item {
            Item::Folder { name, items } => {
                let child = if folder.is_empty() {
                    name.clone()
                } else {
                    format!("{folder}/{name}")
                };
                walk(collection, &child, items, &node.children, out);
            }
            Item::Request(request) => out.push(Entry {
                id: format!("{collection}/{}", node.rel_path.display()),
                collection: collection.to_string(),
                folder: folder.to_string(),
                request: request.clone(),
            }),
        }
    }
}

/// The entry at `id`, matched case-insensitively. A bare `folder/name.toml` also works when it
/// is unique, so the session does not have to repeat the collection name.
pub fn find(config: &Config, id: &str) -> Result<Entry, ToolError> {
    let wanted = id.trim().trim_start_matches('/').to_lowercase();
    let entries = index(&config.workspace)?;
    let exact = entries
        .iter()
        .find(|entry| entry.id.to_lowercase() == wanted);
    if let Some(entry) = exact {
        return Ok(entry.clone());
    }
    // A path segment boundary, so `ping.toml` never resolves to `xping.toml`.
    let tail = format!("/{wanted}");
    let suffix: Vec<_> = entries
        .iter()
        .filter(|entry| entry.id.to_lowercase().ends_with(&tail))
        .collect();
    match suffix.as_slice() {
        [entry] => Ok((*entry).clone()),
        [] => Err(ToolError::NoRequest(id.to_string())),
        _ => Err(ToolError::Arguments(format!(
            "{id} matches {} requests; use the full path",
            suffix.len()
        ))),
    }
}

pub fn search(config: &Config, args: &serde_json::Value) -> Result<String, ToolError> {
    let query = args.get("query").and_then(|q| q.as_str()).unwrap_or("");
    let method = args
        .get("method")
        .and_then(|m| m.as_str())
        .map(str::to_ascii_uppercase);
    let limit = args
        .get("limit")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(20) as usize;
    let entries = index(&config.workspace)?;
    if entries.is_empty() {
        return Ok("The workspace has no saved requests.".into());
    }
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|term| term.to_lowercase())
        .collect();
    let mut matches: Vec<(i64, &Entry)> = entries
        .iter()
        .filter(|entry| {
            method
                .as_deref()
                .is_none_or(|m| entry.request.method.as_str().eq_ignore_ascii_case(m))
        })
        .filter_map(|entry| score(entry, &terms).map(|score| (score, entry)))
        .collect();
    matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    if matches.is_empty() {
        return Ok(format!("No saved request matches \"{query}\"."));
    }
    let mut out = String::new();
    for (rank, (_, entry)) in matches.iter().take(limit).enumerate() {
        out.push_str(&format!(
            "{}. [{}] {}  {}\n   path: {}\n",
            rank + 1,
            entry.request.method,
            entry.request.name,
            redact_url(&entry.request.url),
            entry.id
        ));
    }
    if matches.len() > limit {
        out.push_str(&format!(
            "… {} more; narrow the query or raise limit.\n",
            matches.len() - limit
        ));
    }
    Ok(out)
}

/// Query values that look like credentials never leave the workspace: the session sees the
/// parameter name and `***` instead.
fn redact_url(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return url.to_string();
    };
    let pairs: Vec<String> = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((name, _)) if looks_secret(name) => format!("{name}=***"),
            _ => pair.to_string(),
        })
        .collect();
    format!("{base}?{}", pairs.join("&"))
}

fn looks_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "key",
        "token",
        "secret",
        "pass",
        "auth",
        "sig",
        "session",
        "cookie",
        "credential",
    ]
    .iter()
    .any(|needle| name.contains(needle))
}

/// A match only when every term appears somewhere; the score decides the order.
fn score(entry: &Entry, terms: &[String]) -> Option<i64> {
    let name = entry.request.name.to_lowercase();
    let url = entry.request.url.to_lowercase();
    let method = entry.request.method.as_str().to_lowercase();
    let place = format!("{}/{}", entry.collection, entry.folder).to_lowercase();
    let mut total = 0;
    for term in terms {
        let mut hit = 0;
        if name.contains(term) {
            hit += 20;
        }
        if url.contains(term) {
            hit += 10;
        }
        if method.contains(term) {
            hit += 6;
        }
        if place.contains(term) {
            hit += 4;
        }
        if hit == 0 {
            return None;
        }
        total += hit;
    }
    // An empty query still lists everything, in path order.
    Some(total)
}

pub fn get(config: &Config, args: &serde_json::Value) -> Result<String, ToolError> {
    let path = args
        .get("path")
        .and_then(|p| p.as_str())
        .ok_or_else(|| ToolError::Arguments("path is required".into()))?;
    let entry = find(config, path)?;
    let value = serde_json::json!({
        "path": entry.id,
        "collection": entry.collection,
        "folder": entry.folder,
        "name": entry.request.name,
        "method": entry.request.method.as_str(),
        "url": entry.request.url,
        "headers": entry.request.headers,
        "auth": entry.request.auth,
        "body": entry.request.body,
    });
    Ok(serde_json::to_string_pretty(&value).unwrap_or_default())
}
