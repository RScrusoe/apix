//! Sending requests and running sequences: build, substitute variables, execute, extract.

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::sync::mpsc;
use std::time::Duration;

use apix_core::{Body, KeyValue, Method, PartValue, Request, Response};
use apix_http::{Engine, SendOptions};
use serde_json::Value;

use crate::{Config, ToolError, workspace};

/// How much of a single response body `send_request` returns.
const BODY_LIMIT: usize = 20_000;
/// How much of each step's body `run_sequence` returns.
const STEP_BODY_LIMIT: usize = 2_000;
/// A little more than the engine's own 60 s request timeout.
const WAIT: Duration = Duration::from_secs(70);

pub fn send(config: &Config, args: &Value) -> Result<String, ToolError> {
    let request = build_request(config, args)?;
    let response = execute(request)?;
    Ok(format_response(&response, BODY_LIMIT))
}

/// Like `send_request`, but anchored to a saved request: the session passes an id and small
/// overrides, so a future version can inject secrets without ever showing them to the model.
pub fn trigger(config: &Config, args: &Value) -> Result<String, ToolError> {
    if args.get("path").and_then(Value::as_str).is_none() {
        return Err(ToolError::Arguments(
            "trigger_request needs the path of a saved request".into(),
        ));
    }
    send(config, args)
}

pub fn sequence(config: &Config, args: &Value) -> Result<String, ToolError> {
    let steps = args
        .get("steps")
        .and_then(Value::as_array)
        .ok_or_else(|| ToolError::Arguments("steps must be an array".into()))?;
    if steps.is_empty() {
        return Err(ToolError::Arguments("steps is empty".into()));
    }
    let keep_going = args
        .get("continue_on_error")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut variables: BTreeMap<String, String> = BTreeMap::new();
    if let Some(initial) = args.get("variables").and_then(Value::as_object) {
        for (name, value) in initial {
            variables.insert(name.clone(), value_text(value));
        }
    }
    let mut out = String::new();
    for (index, step) in steps.iter().enumerate() {
        let mut request = build_request(config, step)?;
        substitute(&mut request, &variables);
        out.push_str(&format!(
            "## Step {}: {} {}\n",
            index + 1,
            request.method,
            request.url
        ));
        match execute(request) {
            Ok(response) => {
                out.push_str(&format_response(&response, STEP_BODY_LIMIT));
                out.push('\n');
                if let Some(save) = step.get("save").and_then(Value::as_object) {
                    for (name, path) in save {
                        let path = path.as_str().unwrap_or_default();
                        match extract(&response, path) {
                            Some(value) => {
                                out.push_str(&format!("saved {name} = {value}\n"));
                                variables.insert(name.clone(), value);
                            }
                            None => out.push_str(&format!(
                                "could not save {name}: no {path} in the response\n"
                            )),
                        }
                    }
                }
            }
            Err(error) => {
                out.push_str(&format!("failed: {error}\n"));
                if !keep_going {
                    break;
                }
            }
        }
    }
    Ok(out)
}

fn build_request(config: &Config, args: &Value) -> Result<Request, ToolError> {
    let mut request = match (
        args.get("path").and_then(Value::as_str),
        args.get("request"),
    ) {
        (Some(path), _) => workspace::find(config, path)?.request,
        (None, Some(inline)) => inline_request(inline)?,
        (None, None) => {
            return Err(ToolError::Arguments(
                "give a saved path or an inline request".into(),
            ));
        }
    };
    if let Some(overrides) = args.get("overrides") {
        apply_overrides(&mut request, overrides)?;
    }
    Ok(request)
}

fn inline_request(value: &Value) -> Result<Request, ToolError> {
    let url = value
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::Arguments("an inline request needs a url".into()))?;
    let mut request = Request::get(url);
    if let Some(method) = value.get("method").and_then(Value::as_str) {
        request.method = Method::parse(method);
    }
    if let Some(headers) = value.get("headers") {
        request.headers = headers_from(headers)?;
    }
    if let Some(body) = value.get("body").and_then(Value::as_str) {
        let content_type = value
            .get("content_type")
            .and_then(Value::as_str)
            .unwrap_or("application/json");
        request.body = Body::Raw {
            text: body.to_string(),
            content_type: content_type.to_string(),
        };
    }
    Ok(request)
}

fn apply_overrides(request: &mut Request, overrides: &Value) -> Result<(), ToolError> {
    if let Some(url) = overrides.get("url").and_then(Value::as_str) {
        request.url = url.to_string();
    }
    if let Some(method) = overrides.get("method").and_then(Value::as_str) {
        request.method = Method::parse(method);
    }
    if let Some(headers) = overrides.get("headers") {
        request.headers = headers_from(headers)?;
    }
    if let Some(body) = overrides.get("body").and_then(Value::as_str) {
        let content_type = match &request.body {
            Body::Raw { content_type, .. } => content_type.clone(),
            _ => "application/json".to_string(),
        };
        request.body = Body::Raw {
            text: body.to_string(),
            content_type,
        };
    }
    Ok(())
}

/// Headers as `{ "Name": "value" }` or `[{ name, value, enabled? }]`.
fn headers_from(value: &Value) -> Result<Vec<KeyValue>, ToolError> {
    match value {
        Value::Object(map) => Ok(map
            .iter()
            .map(|(name, value)| KeyValue::new(name.clone(), value_text(value)))
            .collect()),
        Value::Array(items) => items
            .iter()
            .map(|item| {
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| ToolError::Arguments("a header needs a name".into()))?;
                let value = item
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                Ok(KeyValue {
                    name: name.to_string(),
                    value: value.to_string(),
                    enabled,
                })
            })
            .collect(),
        _ => Err(ToolError::Arguments(
            "headers must be an object or an array".into(),
        )),
    }
}

/// One engine for the whole server process: each one owns a tokio runtime, so building one per
/// tool call would leak two threads every time.
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(Engine::new)
}

pub fn execute(request: Request) -> Result<Response, ToolError> {
    let (tx, rx) = mpsc::channel();
    engine().send(request, SendOptions::default(), move |outcome| {
        let _ = tx.send(outcome);
    });
    match rx.recv_timeout(WAIT) {
        Ok(Ok(response)) => Ok(response),
        Ok(Err(error)) => Err(ToolError::Http(error.to_string())),
        Err(_) => Err(ToolError::Http("the request did not finish".into())),
    }
}

pub fn format_response(response: &Response, limit: usize) -> String {
    let mut out = format!(
        "HTTP {} {}  ({} ms)\n",
        response.status,
        response.reason,
        response.timing.total.as_millis()
    );
    for (name, value) in &response.headers {
        out.push_str(&format!("{name}: {value}\n"));
    }
    out.push('\n');
    let body = String::from_utf8_lossy(&response.body);
    if body.len() > limit {
        out.push_str(truncate(&body, limit));
        out.push_str(&format!(
            "\n… truncated at {limit} bytes ({} bytes total)",
            response.body.len()
        ));
    } else {
        out.push_str(&body);
    }
    out
}

fn truncate(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn substitute(request: &mut Request, variables: &BTreeMap<String, String>) {
    request.url = substitute_text(&request.url, variables);
    for header in &mut request.headers {
        header.value = substitute_text(&header.value, variables);
    }
    match &mut request.body {
        Body::Raw { text, .. } => *text = substitute_text(text, variables),
        Body::Form(fields) => {
            for field in fields {
                field.value = substitute_text(&field.value, variables);
            }
        }
        Body::Multipart(parts) => {
            for part in parts {
                if let PartValue::Text(text) = &mut part.value {
                    *text = substitute_text(text, variables);
                }
            }
        }
        Body::None | Body::Binary { .. } => {}
    }
}

fn substitute_text(text: &str, variables: &BTreeMap<String, String>) -> String {
    let mut out = text.to_string();
    for (name, value) in variables {
        out = out.replace(&format!("{{{{{name}}}}}"), value);
    }
    out
}

/// `status`, `body`, `header.<name>` or `json.<dotted path>` (numeric parts index arrays).
fn extract(response: &Response, path: &str) -> Option<String> {
    match path {
        "status" => Some(response.status.to_string()),
        "body" => Some(String::from_utf8_lossy(&response.body).into_owned()),
        _ => {
            if let Some(name) = path.strip_prefix("header.") {
                return response.header(name).map(str::to_string);
            }
            let pointer = path.strip_prefix("json.")?;
            let body: Value = serde_json::from_slice(&response.body).ok()?;
            let mut node = &body;
            for part in pointer.split('.').filter(|p| !p.is_empty()) {
                node = match node {
                    Value::Array(items) => items.get(part.parse::<usize>().ok()?)?,
                    Value::Object(map) => map.get(part)?,
                    _ => return None,
                };
            }
            Some(match node {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_reads_status_body_headers_and_json_paths() {
        let response = Response {
            status: 201,
            headers: vec![("x-token".into(), "abc".into())],
            body: br#"{"user":{"id":7,"tags":["a"]}}"#.to_vec(),
            ..Response::default()
        };
        assert_eq!(extract(&response, "status").as_deref(), Some("201"));
        assert_eq!(extract(&response, "header.x-token").as_deref(), Some("abc"));
        assert_eq!(extract(&response, "json.user.id").as_deref(), Some("7"));
        assert_eq!(extract(&response, "json.user.tags.0").as_deref(), Some("a"));
        assert_eq!(extract(&response, "json.user.missing"), None);
    }

    #[test]
    fn substitute_replaces_every_named_variable() {
        let mut variables = BTreeMap::new();
        variables.insert("token".to_string(), "abc".to_string());
        variables.insert("id".to_string(), "7".to_string());
        assert_eq!(
            substitute_text("https://x/{{id}}?t={{token}}&t2={{token}}", &variables),
            "https://x/7?t=abc&t2=abc"
        );
        assert_eq!(substitute_text("{{missing}}", &variables), "{{missing}}");
    }

    #[test]
    fn truncate_never_splits_a_character() {
        assert_eq!(truncate("héllo", 2), "h");
        assert_eq!(truncate("short", 100), "short");
    }
}
