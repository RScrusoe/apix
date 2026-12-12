use apix_core::{ApiKeyLocation, Auth};
use serde_json::Value;

use crate::scalar_text;

/// `None`/`null` inherits; `noauth` is an explicit "no auth" that also stops inheritance
/// for descendants.
pub(crate) fn resolve(
    raw: Option<&Value>,
    inherited: &Auth,
    path: &str,
    warnings: &mut Vec<String>,
) -> Auth {
    let Some(raw) = raw.filter(|v| v.is_object()) else {
        return inherited.clone();
    };
    let kind = raw.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "noauth" => Auth::None,
        "bearer" => Auth::Bearer {
            token: param(raw, "bearer", "token"),
        },
        "basic" => Auth::Basic {
            username: param(raw, "basic", "username"),
            password: param(raw, "basic", "password"),
        },
        "apikey" => Auth::ApiKey {
            name: param(raw, "apikey", "key"),
            value: param(raw, "apikey", "value"),
            location: match param(raw, "apikey", "in").as_str() {
                "query" => ApiKeyLocation::Query,
                _ => ApiKeyLocation::Header,
            },
        },
        other => {
            warnings.push(format!(
                "{path}: unsupported auth type '{other}', imported as no auth"
            ));
            Auth::None
        }
    }
}

/// v2.1 stores params as `[{key, value}]`, v2.0 as `{key: value}`.
fn param(auth: &Value, kind: &str, key: &str) -> String {
    match auth.get(kind) {
        Some(Value::Array(entries)) => entries
            .iter()
            .find(|entry| entry.get("key").and_then(Value::as_str) == Some(key))
            .map(|entry| scalar_text(entry.get("value")))
            .unwrap_or_default(),
        Some(object @ Value::Object(_)) => scalar_text(object.get(key)),
        _ => String::new(),
    }
}
