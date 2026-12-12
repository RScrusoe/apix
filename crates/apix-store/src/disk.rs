//! Low-level file helpers: atomic writes, TOML (de)serialization, folder metadata.

use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::dto::{FolderFile, RequestFile};
use crate::error::StoreError;
use apix_core::Request;

pub(crate) const FOLDER_FILE: &str = "_folder.toml";
pub(crate) const REQUEST_EXTENSION: &str = "toml";

/// Temp file + rename so a crash never leaves a half-written request behind.
pub(crate) fn write_atomic(path: &Path, contents: &str) -> Result<(), StoreError> {
    let parent = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| StoreError::io(parent, e))?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temp = parent.join(format!(".{file_name}.tmp-{}", std::process::id()));
    fs::write(&temp, contents).map_err(|e| StoreError::io(&temp, e))?;
    fs::rename(&temp, path).map_err(|e| {
        let _ = fs::remove_file(&temp);
        StoreError::io(path, e)
    })
}

fn to_toml<T: serde::Serialize>(path: &Path, value: &T) -> Result<String, StoreError> {
    let serialize_error = |message: String| StoreError::Serialize {
        path: path.to_path_buf(),
        message,
    };
    let pretty = toml::to_string_pretty(value).map_err(|e| serialize_error(e.to_string()))?;
    let mut document: toml_edit::DocumentMut = pretty
        .parse()
        .map_err(|e: toml_edit::TomlError| serialize_error(e.to_string()))?;
    if let Some(body) = document.get_mut("body") {
        prefer_literal_text(body.get_mut("text"));
        if let Some(parts) = body
            .get_mut("parts")
            .and_then(|p| p.as_array_of_tables_mut())
        {
            parts
                .iter_mut()
                .for_each(|part| prefer_literal_text(part.get_mut("text")));
        }
    }
    Ok(document.to_string())
}

/// Multi-line text as a `'''` literal string keeps JSON bodies readable and diff-friendly
/// (no escaped quotes). Text that cannot be expressed that way keeps the serializer's form.
fn prefer_literal_text(slot: Option<&mut toml_edit::Item>) {
    let Some(slot) = slot else { return };
    let Some(text) = slot.as_str().map(str::to_string) else {
        return;
    };
    let literal_safe = text.contains('\n')
        && !text.contains("'''")
        && !text.ends_with('\'')
        && text
            .chars()
            .all(|c| c == '\n' || c == '\t' || !c.is_control());
    if !literal_safe {
        return;
    }
    let leading_newline = if text.starts_with('\n') { "\n" } else { "" };
    let literal = format!("v = '''\n{leading_newline}{text}'''");
    let Ok(parsed) = literal.parse::<toml_edit::DocumentMut>() else {
        return;
    };
    let Some(mut value) = parsed.get("v").and_then(|v| v.as_value()).cloned() else {
        return;
    };
    if value.as_str() != Some(text.as_str()) {
        return;
    }
    value.decor_mut().set_prefix(" ");
    *slot = toml_edit::Item::Value(value);
}

pub(crate) fn write_request(path: &Path, request: &Request) -> Result<(), StoreError> {
    write_atomic(path, &to_toml(path, &RequestFile::from(request))?)
}

pub(crate) fn read_request(path: &Path) -> Result<Request, StoreError> {
    let malformed = |message: String| StoreError::Malformed {
        path: path.to_path_buf(),
        message,
    };
    let text = fs::read_to_string(path).map_err(|e| StoreError::io(path, e))?;
    let file: RequestFile = toml::from_str(&text).map_err(|e| malformed(e.to_string()))?;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    file.into_request(&stem).map_err(malformed)
}

pub(crate) fn read_folder_meta(dir: &Path) -> Result<FolderFile, StoreError> {
    let path = dir.join(FOLDER_FILE);
    match fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).map_err(|e| StoreError::Malformed {
            path,
            message: e.to_string(),
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(FolderFile::default()),
        Err(e) => Err(StoreError::io(path, e)),
    }
}

pub(crate) fn write_folder_meta(dir: &Path, meta: &FolderFile) -> Result<(), StoreError> {
    let path = dir.join(FOLDER_FILE);
    write_atomic(&path, &to_toml(&path, meta)?)
}

/// Rejects absolute paths and `..` so callers cannot escape the collection directory.
pub(crate) fn resolve(root: &Path, rel: &Path) -> Result<PathBuf, StoreError> {
    let safe = rel
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if safe {
        Ok(root.join(rel))
    } else {
        Err(StoreError::InvalidPath(rel.to_path_buf()))
    }
}
