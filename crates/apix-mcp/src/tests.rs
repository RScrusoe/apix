//! Tests for the JSON-RPC surface and every tool a session can call.

use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use apix_core::{Method, Request};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{Config, serve};

const LOGIN_BODY: &str = r#"{"token":"s3cr3t"}"#;
const OK_BODY: &str = r#"{"ok":true}"#;

fn workspace() -> (TempDir, Config) {
    let root = tempfile::tempdir().expect("temp dir");
    let config = Config {
        workspace: root.path().to_path_buf(),
    };
    (root, config)
}

fn save(root: &TempDir, rel: &str, request: Request) {
    apix_store::save_request(root.path(), Path::new(rel), &request).expect("save request");
}

fn named(name: &str, method: Method, url: &str) -> Request {
    Request {
        name: name.to_string(),
        method,
        url: url.to_string(),
        ..Request::default()
    }
}

fn sample_workspace() -> (TempDir, Config) {
    let (root, config) = workspace();
    save(
        &root,
        "Scratch/ping.toml",
        named("Ping", Method::Get, "https://api.test/ping"),
    );
    save(
        &root,
        "Scratch/create-user.toml",
        named("Create User", Method::Post, "https://api.test/users"),
    );
    save(
        &root,
        "Other/ping.toml",
        named("Health Ping", Method::Get, "https://other.test/ping"),
    );
    (root, config)
}

fn rpc(lines: &[String], config: &Config) -> Vec<Value> {
    let input = lines.join("\n");
    let mut output = Vec::new();
    serve(Cursor::new(input.into_bytes()), &mut output, config).expect("serve");
    String::from_utf8(output)
        .expect("utf8 output")
        .lines()
        .map(|line| serde_json::from_str(line).expect("json response"))
        .collect()
}

fn rpc_once(method: &str, params: Value, config: &Config) -> Value {
    let line = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    rpc(&[line.to_string()], config)
        .into_iter()
        .next()
        .expect("one response")
}

fn tool(name: &str, args: Value, config: &Config) -> Value {
    rpc_once(
        "tools/call",
        json!({ "name": name, "arguments": args }),
        config,
    )
}

fn text(response: &Value) -> String {
    response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn is_error(response: &Value) -> bool {
    response["result"]["isError"].as_bool().unwrap_or(false)
}

#[derive(Clone, Debug)]
struct SeenRequest {
    request_line: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl SeenRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

struct LocalServer {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<SeenRequest>>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl LocalServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local server");
        let addr = listener.local_addr().expect("local address");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let seen_in_thread = Arc::clone(&seen);
        let stop_in_thread = Arc::clone(&stop);
        let worker = thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_in_thread.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                let mut writer = stream;
                while !stop_in_thread.load(Ordering::Relaxed) {
                    let Some(request) = read_wire_request(&mut reader) else {
                        break;
                    };
                    let (body, extra) = if request.request_line.contains("/login") {
                        (LOGIN_BODY, vec![("X-Token", "s3cr3t")])
                    } else {
                        (OK_BODY, vec![])
                    };
                    write_wire_response(&mut writer, body, &extra);
                    seen_in_thread
                        .lock()
                        .expect("lock seen requests")
                        .push(request);
                }
            }
        });
        Self {
            addr,
            seen,
            stop,
            worker: Some(worker),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}/{}", self.addr, path.trim_start_matches('/'))
    }

    fn seen(&self) -> Vec<SeenRequest> {
        self.seen.lock().expect("lock seen requests").clone()
    }
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn read_wire_request(reader: &mut BufReader<TcpStream>) -> Option<SeenRequest> {
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).ok()? == 0 {
        return None;
    }
    let mut headers = Vec::new();
    let mut content_length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        let Some((name, value)) = line.trim_end_matches(['\r', '\n']).split_once(':') else {
            continue;
        };
        let name = name.trim().to_string();
        let value = value.trim().to_string();
        if name.eq_ignore_ascii_case("content-length") {
            content_length = value.parse().unwrap_or(0);
        }
        headers.push((name, value));
    }
    let mut body = vec![0; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body).ok()?;
    }
    Some(SeenRequest {
        request_line: request_line.trim_end().to_string(),
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn write_wire_response(stream: &mut TcpStream, body: &str, extra: &[(&str, &str)]) {
    let mut head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n",
        body.len()
    );
    for (name, value) in extra {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

#[test]
fn initialize_echoes_protocol_version_and_advertises_tools() {
    let (_root, config) = workspace();
    let response = rpc_once(
        "initialize",
        json!({ "protocolVersion": "2024-11-05" }),
        &config,
    );
    let result = &response["result"];
    assert_eq!(result["protocolVersion"], "2024-11-05");
    assert!(result["capabilities"]["tools"].is_object());
    assert_eq!(result["serverInfo"]["name"], "apix");
    assert!(
        !result["serverInfo"]["version"]
            .as_str()
            .unwrap_or_default()
            .is_empty()
    );
    assert!(response.get("error").is_none());
}

#[test]
fn initialize_without_protocol_version_uses_the_default() {
    let (_root, config) = workspace();
    let response = rpc_once("initialize", json!({}), &config);
    assert_eq!(response["result"]["protocolVersion"], "2025-06-18");
}

#[test]
fn notifications_get_no_response_line() {
    let (_root, config) = workspace();
    let responses = rpc(
        &[
            json!({ "jsonrpc": "2.0", "method": "ping" }).to_string(),
            json!({ "jsonrpc": "2.0", "id": 7, "method": "ping" }).to_string(),
        ],
        &config,
    );
    assert_eq!(responses.len(), 1);
    assert_eq!(responses[0]["id"], 7);
    assert_eq!(responses[0]["result"], json!({}));
}

#[test]
fn a_malformed_line_gets_a_parse_error_and_blank_lines_are_ignored() {
    let (_root, config) = workspace();
    let responses = rpc(
        &[
            "not json".to_string(),
            String::new(),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" }).to_string(),
        ],
        &config,
    );
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["id"], Value::Null);
    assert_eq!(responses[0]["error"]["code"], -32700);
    assert_eq!(responses[1]["id"], 3);
    assert_eq!(responses[1]["result"], json!({}));
}

#[test]
fn initialize_with_an_unsupported_protocol_version_answers_with_the_default() {
    let (_root, config) = workspace();
    let response = rpc_once(
        "initialize",
        json!({ "protocolVersion": "1999-01-01" }),
        &config,
    );
    assert_eq!(response["result"]["protocolVersion"], "2025-06-18");
}

#[test]
fn tools_list_has_five_documented_tools() {
    let (_root, config) = workspace();
    let response = rpc_once("tools/list", json!({}), &config);
    let tools = response["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 5);
    assert_eq!(
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap_or_default())
            .collect::<Vec<_>>(),
        [
            "search_requests",
            "get_request",
            "send_request",
            "trigger_request",
            "run_sequence"
        ]
    );
    for entry in tools {
        assert!(!entry["description"].as_str().unwrap_or_default().is_empty());
        assert!(entry["inputSchema"].is_object());
        assert_eq!(entry["inputSchema"]["type"], "object");
    }
}

#[test]
fn unknown_tool_is_a_tool_error_not_a_protocol_error() {
    let (_root, config) = workspace();
    let response = tool("no_such_tool", json!({}), &config);
    assert!(is_error(&response));
    assert!(text(&response).contains("unknown tool: no_such_tool"));
    assert!(response.get("error").is_none());
}

#[test]
fn search_requests_finds_matches_by_name_and_url() {
    let (_root, config) = sample_workspace();
    let response = tool("search_requests", json!({ "query": "ping" }), &config);
    assert!(!is_error(&response));
    let output = text(&response);
    assert!(output.contains("Ping"));
    assert!(output.contains("path: Scratch/ping.toml"));
    assert!(output.contains("path: Other/ping.toml"));
}

#[test]
fn search_requests_filters_by_method() {
    let (_root, config) = sample_workspace();
    let response = tool(
        "search_requests",
        json!({ "query": "", "method": "post" }),
        &config,
    );
    let output = text(&response);
    assert!(output.contains("Create User"));
    assert!(!output.contains("ping.toml"));
}

#[test]
fn search_requests_honors_the_limit() {
    let (_root, config) = sample_workspace();
    let response = tool(
        "search_requests",
        json!({ "query": "ping", "limit": 1 }),
        &config,
    );
    let output = text(&response);
    assert_eq!(output.matches("path:").count(), 1);
    assert!(output.contains("more; narrow the query or raise limit"));
}

#[test]
fn search_requests_lists_everything_for_an_empty_query() {
    let (_root, config) = sample_workspace();
    let response = tool("search_requests", json!({ "query": "" }), &config);
    let output = text(&response);
    assert!(output.contains("Ping"));
    assert!(output.contains("Create User"));
    assert!(output.contains("Health Ping"));
}

#[test]
fn search_requests_reports_an_empty_workspace() {
    let (_root, config) = workspace();
    let response = tool("search_requests", json!({ "query": "ping" }), &config);
    assert_eq!(text(&response), "The workspace has no saved requests.");
}

#[test]
fn get_request_reads_by_full_path() {
    let (_root, config) = sample_workspace();
    let response = tool(
        "get_request",
        json!({ "path": "Scratch/ping.toml" }),
        &config,
    );
    assert!(!is_error(&response));
    let value: Value = serde_json::from_str(&text(&response)).expect("request json");
    assert_eq!(value["path"], "Scratch/ping.toml");
    assert_eq!(value["collection"], "Scratch");
    assert_eq!(value["method"], "GET");
    assert_eq!(value["url"], "https://api.test/ping");
}

#[test]
fn get_request_reads_by_unique_suffix() {
    let (_root, config) = sample_workspace();
    let response = tool(
        "get_request",
        json!({ "path": "create-user.toml" }),
        &config,
    );
    assert!(!is_error(&response));
    assert!(text(&response).contains("\"path\": \"Scratch/create-user.toml\""));
}

#[test]
fn get_request_does_not_match_a_suffix_inside_a_file_name() {
    let (root, config) = workspace();
    save(
        &root,
        "Scratch/xping.toml",
        named("x ping", Method::Get, "https://api.test/x"),
    );
    let response = tool("get_request", json!({ "path": "ping.toml" }), &config);
    assert!(is_error(&response));
    assert!(text(&response).contains("no request"));
}

#[test]
fn get_request_reports_an_ambiguous_suffix() {
    let (_root, config) = sample_workspace();
    let response = tool("get_request", json!({ "path": "ping.toml" }), &config);
    assert!(is_error(&response));
    let output = text(&response);
    assert!(output.contains("matches 2 requests"));
    assert!(output.contains("use the full path"));
}

#[test]
fn get_request_rejects_paths_outside_the_workspace() {
    let (_root, config) = sample_workspace();
    for path in ["../../etc/passwd", "/etc/passwd"] {
        let response = tool("get_request", json!({ "path": path }), &config);
        assert!(is_error(&response), "{path} should not resolve");
        let output = text(&response);
        assert!(output.contains("no request at"), "{output}");
        assert!(!output.contains("root:"), "{output}");
    }
}

#[test]
fn get_request_requires_a_path() {
    let (_root, config) = sample_workspace();
    let response = tool("get_request", json!({}), &config);
    assert!(is_error(&response));
    assert!(text(&response).contains("path is required"));
}

#[test]
fn send_request_sends_a_saved_request() {
    let server = LocalServer::start();
    let (root, config) = workspace();
    save(
        &root,
        "Scratch/local.toml",
        named("Local", Method::Get, &server.url("saved")),
    );
    let response = tool(
        "send_request",
        json!({ "path": "Scratch/local.toml" }),
        &config,
    );
    assert!(!is_error(&response), "{}", text(&response));
    let output = text(&response);
    assert!(output.contains("HTTP 200 OK"));
    assert!(output.contains(OK_BODY));
    assert!(
        server
            .seen()
            .iter()
            .any(|request| request.request_line.contains("/saved HTTP/1.1"))
    );
}

#[test]
fn send_request_sends_an_inline_request() {
    let server = LocalServer::start();
    let (_root, config) = workspace();
    let response = tool(
        "send_request",
        json!({
            "request": {
                "method": "POST",
                "url": server.url("inline"),
                "headers": { "X-Inline": "yes" },
                "body": "{\"a\":1}"
            }
        }),
        &config,
    );
    assert!(!is_error(&response), "{}", text(&response));
    let output = text(&response);
    assert!(output.contains("HTTP 200 OK"));
    assert!(output.contains(OK_BODY));
    let seen = server.seen();
    let sent = seen
        .iter()
        .find(|request| request.request_line.contains("/inline"))
        .expect("inline request reached the server");
    assert_eq!(sent.header("x-inline"), Some("yes"));
    assert_eq!(sent.body, r#"{"a":1}"#);
}

#[test]
fn send_request_applies_overrides() {
    let server = LocalServer::start();
    let (root, config) = workspace();
    save(
        &root,
        "Scratch/local.toml",
        named("Local", Method::Get, &server.url("original")),
    );
    let response = tool(
        "send_request",
        json!({
            "path": "Scratch/local.toml",
            "overrides": {
                "method": "PUT",
                "url": server.url("overridden"),
                "headers": { "X-Override": "applied" }
            }
        }),
        &config,
    );
    assert!(!is_error(&response), "{}", text(&response));
    let seen = server.seen();
    let sent = seen
        .iter()
        .find(|request| request.request_line.contains("/overridden"))
        .expect("overridden request reached the server");
    assert!(sent.request_line.starts_with("PUT "));
    assert_eq!(sent.header("x-override"), Some("applied"));
    assert!(
        !seen
            .iter()
            .any(|request| request.request_line.contains("/original"))
    );
}

#[test]
fn trigger_request_sends_a_saved_request_with_overrides() {
    let server = LocalServer::start();
    let (root, config) = workspace();
    save(
        &root,
        "Scratch/local.toml",
        named("Local", Method::Get, &server.url("original")),
    );
    let response = tool(
        "trigger_request",
        json!({
            "path": "Scratch/local.toml",
            "overrides": { "url": server.url("triggered") }
        }),
        &config,
    );
    assert!(!is_error(&response), "{}", text(&response));
    assert!(
        server
            .seen()
            .iter()
            .any(|request| request.request_line.contains("/triggered"))
    );
}

#[test]
fn trigger_request_needs_a_saved_path() {
    let (_root, config) = workspace();
    let response = tool(
        "trigger_request",
        json!({ "request": { "url": "https://api.test/x" } }),
        &config,
    );
    assert!(is_error(&response));
    assert!(text(&response).contains("needs the path of a saved request"));
}

#[test]
fn search_requests_hides_secret_query_values() {
    let (root, config) = workspace();
    save(
        &root,
        "Scratch/login.toml",
        named(
            "Login",
            Method::Get,
            "https://api.test/login?api_key=SECRET123&page=2",
        ),
    );
    let response = tool("search_requests", json!({ "query": "login" }), &config);
    let output = text(&response);
    assert!(output.contains("api_key=***"), "{output}");
    assert!(output.contains("page=2"), "{output}");
    assert!(!output.contains("SECRET123"), "{output}");
}

#[test]
fn run_sequence_substitutes_saved_values() {
    let server = LocalServer::start();
    let (_root, config) = workspace();
    let response = tool(
        "run_sequence",
        json!({
            "steps": [
                {
                    "request": { "url": server.url("login") },
                    "save": {
                        "token": "json.token",
                        "code": "status",
                        "content_type": "header.content-type"
                    }
                },
                {
                    "request": {
                        "url": server.url("echo?token={{token}}"),
                        "headers": { "X-Token": "{{token}}" }
                    }
                }
            ]
        }),
        &config,
    );
    assert!(!is_error(&response), "{}", text(&response));
    let output = text(&response);
    assert!(output.contains("## Step 1:"));
    assert!(output.contains("## Step 2:"));
    assert!(output.contains("saved token = s3cr3t"));
    assert!(output.contains("saved code = 200"));
    assert!(output.contains("saved content_type = application/json"));
    assert!(output.contains(OK_BODY));
    let seen = server.seen();
    let sent = seen
        .iter()
        .find(|request| request.request_line.contains("/echo"))
        .expect("second step reached the server");
    assert!(sent.request_line.contains("token=s3cr3t"));
    assert_eq!(sent.header("x-token"), Some("s3cr3t"));
}

#[test]
fn run_sequence_continues_after_a_failure_when_asked() {
    let server = LocalServer::start();
    let (_root, config) = workspace();
    let args = json!({
        "steps": [
            { "request": { "url": "not a url" } },
            { "request": { "url": server.url("after-failure") } }
        ]
    });
    let stopped = tool("run_sequence", args.clone(), &config);
    let stopped_output = text(&stopped);
    assert!(!is_error(&stopped));
    assert!(stopped_output.contains("## Step 1:"));
    assert!(!stopped_output.contains("## Step 2:"));
    assert!(stopped_output.contains("failed:"));

    let args = json!({
        "continue_on_error": true,
        "steps": args["steps"].clone()
    });
    let continued = tool("run_sequence", args, &config);
    let continued_output = text(&continued);
    assert!(!is_error(&continued));
    assert!(continued_output.contains("## Step 1:"));
    assert!(continued_output.contains("## Step 2:"));
    assert!(continued_output.contains(OK_BODY));
    assert!(
        server
            .seen()
            .iter()
            .any(|request| request.request_line.contains("/after-failure"))
    );
}

#[test]
fn run_sequence_uses_initial_variables() {
    let server = LocalServer::start();
    let (_root, config) = workspace();
    let response = tool(
        "run_sequence",
        json!({
            "variables": { "who": "session" },
            "steps": [
                { "request": { "url": server.url("hello?who={{who}}") } }
            ]
        }),
        &config,
    );
    assert!(!is_error(&response), "{}", text(&response));
    assert!(
        server
            .seen()
            .iter()
            .any(|request| request.request_line.contains("who=session"))
    );
}

#[test]
fn send_request_needs_a_path_or_an_inline_request() {
    let (_root, config) = workspace();
    let response = tool("send_request", json!({}), &config);
    assert!(is_error(&response));
    assert!(text(&response).contains("give a saved path or an inline request"));
}

#[test]
fn run_sequence_needs_at_least_one_step() {
    let (_root, config) = workspace();
    let response = tool("run_sequence", json!({ "steps": [] }), &config);
    assert!(is_error(&response));
    assert!(text(&response).contains("steps is empty"));
}
