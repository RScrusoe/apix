//! MCP (Model Context Protocol) server exposing an apix workspace to an AI session.
//!
//! It speaks newline-delimited JSON-RPC over stdio: the session launches `apix mcp` with the
//! workspace path in `APIX_WORKSPACE`, then lists and calls the tools in [`tools`]. The tools
//! only read the workspace over [`apix_store`] and send over [`apix_http`], so the whole crate
//! is testable without a UI.

mod run;
mod tools;
mod workspace;

use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde_json::{Value, json};

/// What the server needs to answer tool calls: where the collections live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub workspace: PathBuf,
}

impl Config {
    /// Reads `APIX_WORKSPACE`, the environment variable the apix app sets when it launches a
    /// session, so the CLI never has to pass a path by hand.
    pub fn from_env() -> Result<Self, String> {
        let workspace = std::env::var_os("APIX_WORKSPACE")
            .map(PathBuf::from)
            .ok_or_else(|| "APIX_WORKSPACE is not set".to_string())?;
        Ok(Self { workspace })
    }
}

/// The protocol revision this server implements.
const DEFAULT_PROTOCOL: &str = "2025-06-18";
/// Revisions this server can speak; anything else is answered with the default one.
const SUPPORTED_PROTOCOLS: &[&str] = &[DEFAULT_PROTOCOL, "2025-03-26", "2024-11-05"];

/// Answers messages until the input closes. One JSON object per line, one response per
/// request; notifications (messages without an `id`) get no response.
pub fn serve(
    mut input: impl BufRead,
    mut output: impl Write,
    config: &Config,
) -> std::io::Result<()> {
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Ok(());
        }
        if line.trim().is_empty() {
            continue;
        }
        let message = match serde_json::from_str::<Value>(&line) {
            Ok(message) => message,
            // JSON-RPC answers an unparseable line instead of dropping it, or the client
            // waits forever for its response.
            Err(_) => {
                let response = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": "parse error" },
                });
                writeln!(output, "{response}")?;
                output.flush()?;
                continue;
            }
        };
        if let Some(response) = handle(&message, config) {
            writeln!(output, "{response}")?;
            output.flush()?;
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("unknown tool: {0}")]
    Unknown(String),
    #[error("invalid arguments: {0}")]
    Arguments(String),
    #[error("workspace error: {0}")]
    Store(#[from] apix_store::StoreError),
    #[error("request failed: {0}")]
    Http(String),
    #[error("no request at {0}")]
    NoRequest(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

fn handle(message: &Value, config: &Config) -> Option<Value> {
    let id = message.get("id")?.clone();
    let method = message.get("method")?.as_str()?;
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let outcome = match method {
        "initialize" => Ok(initialize(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools::catalog() })),
        "tools/call" => Ok(tools::call(&params, config)),
        other => Err(RpcError {
            code: -32601,
            message: format!("method not found: {other}"),
        }),
    };
    Some(match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(error) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": error.code, "message": error.message },
        }),
    })
}

struct RpcError {
    code: i64,
    message: String,
}

fn initialize(params: &Value) -> Value {
    let protocol = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .filter(|version| SUPPORTED_PROTOCOLS.contains(version))
        .unwrap_or(DEFAULT_PROTOCOL);
    json!({
        "protocolVersion": protocol,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "apix", "version": env!("CARGO_PKG_VERSION") },
    })
}

#[cfg(test)]
mod tests;
