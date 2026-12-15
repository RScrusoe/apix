//! The tool surface a session sees: names, descriptions, JSON schemas and dispatch.

use serde_json::{Value, json};

use crate::{Config, ToolError, run, workspace};

/// Every tool, in the order the session lists them.
pub fn catalog() -> Vec<Value> {
    vec![
        json!({
            "name": "search_requests",
            "description": "Search the saved requests in the apix workspace by name, URL, method or folder. Returns each match with its path, which the other tools take.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Words to match; empty lists everything." },
                    "method": { "type": "string", "description": "Only requests with this HTTP method, e.g. GET." },
                    "limit": { "type": "integer", "minimum": 1, "description": "Maximum matches (default 20)." }
                }
            }
        }),
        json!({
            "name": "get_request",
            "description": "Show one saved request in full: method, URL, headers, auth and body.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Request path from search_requests, e.g. Scratch/ping.toml." }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "send_request",
            "description": "Send one HTTP request and return the status, headers and body. Takes a saved request path or an inline request, plus optional overrides.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Saved request path." },
                    "request": {
                        "type": "object",
                        "description": "Inline request instead of a path.",
                        "properties": {
                            "method": { "type": "string" },
                            "url": { "type": "string" },
                            "headers": { "type": "object", "additionalProperties": { "type": "string" } },
                            "body": { "type": "string" },
                            "content_type": { "type": "string" }
                        },
                        "required": ["url"]
                    },
                    "overrides": {
                        "type": "object",
                        "description": "Change the request before sending: url, method, headers, body.",
                        "properties": {
                            "url": { "type": "string" },
                            "method": { "type": "string" },
                            "headers": { "type": "object", "additionalProperties": { "type": "string" } },
                            "body": { "type": "string" }
                        }
                    }
                }
            }
        }),
        json!({
            "name": "trigger_request",
            "description": "Send one saved request by its path with small overrides (URL, method, headers, body). Prefer this over send_request when you do not need the request's secrets: they stay in the workspace and are never shown to you.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Saved request path from search_requests." },
                    "overrides": {
                        "type": "object",
                        "description": "Change the request before sending: url, method, headers, body.",
                        "properties": {
                            "url": { "type": "string" },
                            "method": { "type": "string" },
                            "headers": { "type": "object", "additionalProperties": { "type": "string" } },
                            "body": { "type": "string" }
                        }
                    }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "run_sequence",
            "description": "Send several requests one after another, in order. Each step can save values from its response (e.g. a token) and later steps use them as {{name}} in the URL, headers or body. Stops at the first failure unless continue_on_error is true.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "variables": { "type": "object", "additionalProperties": { "type": "string" }, "description": "Values available to every step as {{name}}." },
                    "continue_on_error": { "type": "boolean", "description": "Keep going after a failed step (default false)." },
                    "steps": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string", "description": "Saved request path." },
                                "request": { "type": "object", "description": "Inline request instead of a path." },
                                "overrides": { "type": "object", "description": "Change the request before sending." },
                                "save": {
                                    "type": "object",
                                    "additionalProperties": { "type": "string" },
                                    "description": "Variable name to response value: json.<dotted path>, status, body or header.<name>."
                                }
                            }
                        }
                    }
                },
                "required": ["steps"]
            }
        }),
    ]
}

/// Runs one `tools/call`. Tool failures are a normal result (`isError`), never a protocol
/// error, so the session can read the message and try something else.
pub fn call(params: &Value, config: &Config) -> Value {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let outcome = match name {
        "search_requests" => workspace::search(config, &args),
        "get_request" => workspace::get(config, &args),
        "send_request" => run::send(config, &args),
        "trigger_request" => run::trigger(config, &args),
        "run_sequence" => run::sequence(config, &args),
        other => Err(ToolError::Unknown(other.to_string())),
    };
    match outcome {
        Ok(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": false }),
        Err(error) => {
            json!({ "content": [{ "type": "text", "text": error.to_string() }], "isError": true })
        }
    }
}
