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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn resolve_with(raw: Value, inherited: Auth) -> (Auth, Vec<String>) {
        let mut warnings = Vec::new();
        let auth = resolve(
            Some(&raw),
            &inherited,
            "Collection / Request",
            &mut warnings,
        );
        (auth, warnings)
    }

    #[test]
    fn null_or_non_object_auth_inherits() {
        for raw in [json!(null), json!("bearer"), json!([])] {
            let (auth, warnings) = resolve_with(raw, Auth::Bearer { token: "t".into() });
            assert_eq!(auth, Auth::Bearer { token: "t".into() });
            assert!(warnings.is_empty());
        }
    }

    #[test]
    fn noauth_is_explicit_and_does_not_inherit() {
        let (auth, warnings) = resolve_with(
            json!({"type": "noauth"}),
            Auth::Basic {
                username: "u".into(),
                password: "p".into(),
            },
        );
        assert_eq!(auth, Auth::None);
        assert!(warnings.is_empty());
    }

    #[test]
    fn v21_array_params_and_v20_object_params_read_the_same() {
        let v21 = json!({"type": "apikey", "apikey": [
            {"key": "key", "value": "X-Key"},
            {"key": "value", "value": "secret"},
            {"key": "in", "value": "query"}
        ]});
        let v20 = json!({"type": "apikey", "apikey": {
            "key": "X-Key", "value": "secret", "in": "query"
        }});
        for raw in [v21, v20] {
            let (auth, _) = resolve_with(raw, Auth::None);
            assert_eq!(
                auth,
                Auth::ApiKey {
                    name: "X-Key".into(),
                    value: "secret".into(),
                    location: ApiKeyLocation::Query,
                }
            );
        }
    }

    #[test]
    fn an_api_key_without_an_in_param_goes_to_the_header() {
        let (auth, _) = resolve_with(json!({"type": "apikey", "apikey": []}), Auth::None);
        assert_eq!(
            auth,
            Auth::ApiKey {
                name: String::new(),
                value: String::new(),
                location: ApiKeyLocation::Header,
            }
        );
    }

    #[test]
    fn unsupported_types_warn_once_and_become_no_auth() {
        let (auth, warnings) = resolve_with(
            json!({"type": "oauth2", "oauth2": []}),
            Auth::Bearer { token: "t".into() },
        );
        assert_eq!(auth, Auth::None);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("oauth2"), "{warnings:?}");
        assert!(warnings[0].contains("Collection / Request"), "{warnings:?}");
    }

    #[test]
    fn scalar_values_are_rendered_as_text() {
        let (auth, _) = resolve_with(
            json!({"type": "bearer", "bearer": [{"key": "token", "value": 12345}]}),
            Auth::None,
        );
        assert_eq!(
            auth,
            Auth::Bearer {
                token: "12345".into()
            }
        );
    }
}
