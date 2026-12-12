use std::path::PathBuf;

use apix_core::{Auth, Body, KeyValue, Method, Part, PartValue, Request};
use serde_json::Value;

use crate::{auth, scalar_text};

pub(crate) fn convert(
    name: &str,
    raw: &Value,
    item_auth: Option<&Value>,
    inherited: &Auth,
    path: &str,
    warnings: &mut Vec<String>,
) -> Request {
    if let Some(url) = raw.as_str() {
        return Request {
            name: name.to_string(),
            url: url.to_string(),
            auth: inherited.clone(),
            ..Request::default()
        };
    }
    let request_auth = raw.get("auth").or(item_auth);
    Request {
        name: name.to_string(),
        method: Method::parse(raw.get("method").and_then(Value::as_str).unwrap_or("GET")),
        url: raw
            .get("url")
            .map(|url| url_text(url, path, warnings))
            .unwrap_or_default(),
        headers: headers(raw.get("header")),
        auth: auth::resolve(request_auth, inherited, path, warnings),
        body: body(raw.get("body"), path, warnings),
    }
}

fn url_text(url: &Value, path: &str, warnings: &mut Vec<String>) -> String {
    match url {
        Value::String(text) => text.clone(),
        Value::Object(_) => {
            if has_disabled_query(url) {
                warnings.push(format!("{path}: disabled query parameters dropped"));
            }
            match url
                .get("raw")
                .and_then(Value::as_str)
                .filter(|raw| !raw.is_empty())
            {
                Some(raw) => raw.to_string(),
                None => rebuild_url(url),
            }
        }
        _ => String::new(),
    }
}

fn has_disabled_query(url: &Value) -> bool {
    url.get("query")
        .and_then(Value::as_array)
        .is_some_and(|query| {
            query
                .iter()
                .any(|param| param.get("disabled").and_then(Value::as_bool) == Some(true))
        })
}

fn rebuild_url(url: &Value) -> String {
    let mut text = String::new();
    if let Some(protocol) = url
        .get("protocol")
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
    {
        text.push_str(protocol);
        text.push_str("://");
    }
    text.push_str(&dotted_or_text(url.get("host"), "."));
    if let Some(port) = url
        .get("port")
        .map(|port| scalar_text(Some(port)))
        .filter(|p| !p.is_empty())
    {
        text.push(':');
        text.push_str(&port);
    }
    let path = path_text(url.get("path"));
    if !path.is_empty() {
        text.push('/');
        text.push_str(&path);
    }
    let query: Vec<String> = url
        .get("query")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|param| param.get("disabled").and_then(Value::as_bool) != Some(true))
        .filter_map(|param| {
            let key = param.get("key").and_then(Value::as_str)?;
            Some(match param.get("value") {
                Some(Value::Null) | None => key.to_string(),
                value => format!("{key}={}", scalar_text(value)),
            })
        })
        .collect();
    if !query.is_empty() {
        text.push('?');
        text.push_str(&query.join("&"));
    }
    text
}

fn dotted_or_text(value: Option<&Value>, separator: &str) -> String {
    match value {
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(separator),
        other => scalar_text(other),
    }
}

/// Path segments are plain strings or `{type, value}` objects.
fn path_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::Array(segments)) => segments
            .iter()
            .map(|segment| match segment {
                Value::Object(_) => scalar_text(segment.get("value")),
                other => scalar_text(Some(other)),
            })
            .collect::<Vec<_>>()
            .join("/"),
        other => scalar_text(other).trim_start_matches('/').to_string(),
    }
}

fn is_disabled(entry: &Value) -> bool {
    entry.get("disabled").and_then(Value::as_bool) == Some(true)
}

fn key_values(raw: Option<&Value>) -> Vec<KeyValue> {
    raw.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let name = entry.get("key").and_then(Value::as_str)?;
            Some(KeyValue {
                name: name.to_string(),
                value: scalar_text(entry.get("value")),
                enabled: !is_disabled(entry),
            })
        })
        .collect()
}

fn headers(raw: Option<&Value>) -> Vec<KeyValue> {
    match raw {
        // v2.0 allowed one "Name: value" string per header
        Some(Value::String(text)) => text
            .lines()
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| KeyValue::new(name.trim(), value.trim()))
            .collect(),
        other => key_values(other),
    }
}

fn body(raw: Option<&Value>, path: &str, warnings: &mut Vec<String>) -> Body {
    let Some(raw) = raw.filter(|v| v.is_object()) else {
        return Body::None;
    };
    match raw.get("mode").and_then(Value::as_str) {
        Some("raw") => Body::Raw {
            text: scalar_text(raw.get("raw")),
            content_type: raw_content_type(raw).to_string(),
        },
        Some("urlencoded") => Body::Form(key_values(raw.get("urlencoded"))),
        Some("formdata") => Body::Multipart(parts(raw.get("formdata"), path, warnings)),
        Some("file") => match file_source(raw.get("file")) {
            Some(src) => Body::Binary {
                path: PathBuf::from(src),
                content_type: None,
            },
            None => {
                warnings.push(format!("{path}: file body without a source path dropped"));
                Body::None
            }
        },
        Some("graphql") => graphql_body(raw.get("graphql"), path, warnings),
        Some(other) => {
            warnings.push(format!("{path}: unsupported body mode '{other}' dropped"));
            Body::None
        }
        None => Body::None,
    }
}

fn raw_content_type(body: &Value) -> &'static str {
    let language = body
        .pointer("/options/raw/language")
        .and_then(Value::as_str)
        .unwrap_or("text");
    match language {
        "json" => "application/json",
        "xml" => "application/xml",
        "html" => "text/html",
        "javascript" => "application/javascript",
        _ => "text/plain",
    }
}

/// v2.1 allows `src` to be a string or an array of strings; the first is used.
fn file_source(file: Option<&Value>) -> Option<String> {
    let src = file?.get("src")?;
    let text = match src {
        Value::Array(sources) => sources.first()?.as_str()?,
        other => other.as_str()?,
    };
    Some(text.to_string()).filter(|text| !text.is_empty())
}

fn parts(raw: Option<&Value>, path: &str, warnings: &mut Vec<String>) -> Vec<Part> {
    let mut parts = Vec::new();
    for entry in raw.and_then(Value::as_array).into_iter().flatten() {
        let Some(name) = entry.get("key").and_then(Value::as_str) else {
            continue;
        };
        let content_type = entry
            .get("contentType")
            .and_then(Value::as_str)
            .map(str::to_string);
        let value = if entry.get("type").and_then(Value::as_str) == Some("file") {
            match file_source(Some(entry)) {
                Some(src) => PartValue::File {
                    path: PathBuf::from(src),
                    filename: None,
                    content_type,
                },
                None => {
                    warnings.push(format!("{path}: file part '{name}' has no source, dropped"));
                    continue;
                }
            }
        } else {
            PartValue::Text(scalar_text(entry.get("value")))
        };
        parts.push(Part {
            name: name.to_string(),
            value,
            enabled: !is_disabled(entry),
        });
    }
    parts
}

/// Variables are inserted verbatim so they must already be valid JSON; anything else becomes `{}`.
fn graphql_body(raw: Option<&Value>, path: &str, warnings: &mut Vec<String>) -> Body {
    let query = scalar_text(raw.and_then(|g| g.get("query")));
    let variables = scalar_text(raw.and_then(|g| g.get("variables")));
    let variables = variables.trim();
    let variables = if variables.is_empty() {
        "{}"
    } else if serde_json::from_str::<Value>(variables).is_ok() {
        variables
    } else {
        warnings.push(format!(
            "{path}: GraphQL variables are not valid JSON, replaced with {{}}"
        ));
        "{}"
    };
    let query = serde_json::to_string(&query).unwrap_or_else(|_| "\"\"".to_string());
    Body::Raw {
        text: format!("{{\n  \"query\": {query},\n  \"variables\": {variables}\n}}"),
        content_type: "application/json".to_string(),
    }
}
