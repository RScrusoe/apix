//! Postman Collection v2.0 / v2.1 JSON → `apix_core::Collection`.

mod auth;
mod request;

use apix_core::{Auth, Collection, Item};
use serde_json::Value;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("not a Postman collection: {0}")]
    NotPostman(&'static str),
    #[error("unsupported Postman collection schema: {0}")]
    UnsupportedVersion(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub collection: Collection,
    /// Collection-level `variable` entries, for a future environment feature.
    pub variables: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

pub fn import(json: &str) -> Result<Imported, ImportError> {
    let root: Value = serde_json::from_str(json)?;
    let info = root
        .get("info")
        .filter(|v| v.is_object())
        .ok_or(ImportError::NotPostman("missing info"))?;
    let entries = root
        .get("item")
        .and_then(Value::as_array)
        .ok_or(ImportError::NotPostman("missing item array"))?;
    let name = info
        .get("name")
        .and_then(Value::as_str)
        .ok_or(ImportError::NotPostman("missing info.name"))?;
    if let Some(schema) = info.get("schema").and_then(Value::as_str)
        && !schema.contains("/collection/v2")
    {
        return Err(ImportError::UnsupportedVersion(schema.to_string()));
    }

    let mut warnings = Vec::new();
    if root.get("event").is_some_and(has_scripts) {
        warnings.push(format!("collection '{name}': scripts skipped"));
    }
    let inherited = auth::resolve(root.get("auth"), &Auth::None, name, &mut warnings);
    let items = convert_items(entries, &inherited, name, &mut warnings);
    Ok(Imported {
        collection: Collection {
            name: name.to_string(),
            items,
        },
        variables: variables(root.get("variable")),
        warnings,
    })
}

fn has_scripts(events: &Value) -> bool {
    events.as_array().is_some_and(|events| !events.is_empty())
}

fn convert_items(
    entries: &[Value],
    inherited: &Auth,
    path: &str,
    warnings: &mut Vec<String>,
) -> Vec<Item> {
    entries
        .iter()
        .filter_map(|entry| convert_item(entry, inherited, path, warnings))
        .collect()
}

fn convert_item(
    entry: &Value,
    inherited: &Auth,
    parent_path: &str,
    warnings: &mut Vec<String>,
) -> Option<Item> {
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Untitled");
    let path = format!("{parent_path} / {name}");
    if entry.get("event").is_some_and(has_scripts) {
        warnings.push(format!("{path}: scripts skipped"));
    }
    if let Some(children) = entry.get("item").and_then(Value::as_array) {
        let folder_auth = auth::resolve(entry.get("auth"), inherited, &path, warnings);
        let items = convert_items(children, &folder_auth, &path, warnings);
        return Some(Item::Folder {
            name: name.to_string(),
            items,
        });
    }
    match entry.get("request") {
        Some(raw) => Some(Item::Request(request::convert(
            name,
            raw,
            entry.get("auth"),
            inherited,
            &path,
            warnings,
        ))),
        None => {
            warnings.push(format!("{path}: neither folder nor request, skipped"));
            None
        }
    }
}

fn variables(raw: Option<&Value>) -> Vec<(String, String)> {
    raw.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|variable| {
            let key = variable
                .get("key")
                .or_else(|| variable.get("id"))?
                .as_str()?;
            Some((key.to_string(), scalar_text(variable.get("value"))))
        })
        .collect()
}

/// Postman stores numbers/booleans unquoted in places; templates only ever need their text.
pub(crate) fn scalar_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}
