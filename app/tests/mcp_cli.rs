//! The real binary: `apix mcp` speaks MCP over stdio before any window exists.
//!
//! Unit tests cover the mode mapping; this one proves the subcommand is dispatched before Rune
//! starts, by driving the actual executable the way an AI session would.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};

use serde_json::Value;

fn spawn_mcp(
    workspace: Option<&std::path::Path>,
) -> (Child, ChildStdin, BufReader<std::process::ChildStdout>) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_apix"));
    command
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(workspace) = workspace {
        command.env("APIX_WORKSPACE", workspace);
    } else {
        command.env_remove("APIX_WORKSPACE");
    }
    let mut child = command.spawn().expect("run apix mcp");
    let stdin = child.stdin.take().expect("stdin");
    let stdout = BufReader::new(child.stdout.take().expect("stdout"));
    (child, stdin, stdout)
}

fn ask(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<std::process::ChildStdout>,
    message: Value,
) -> Value {
    writeln!(stdin, "{message}").expect("write request");
    stdin.flush().expect("flush request");
    let mut line = String::new();
    stdout.read_line(&mut line).expect("read response");
    serde_json::from_str(&line).expect("a JSON-RPC response")
}

#[test]
fn mcp_subcommand_answers_a_handshake_and_lists_tools() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let (mut child, mut stdin, mut stdout) = spawn_mcp(Some(workspace.path()));

    let init = ask(
        &mut stdin,
        &mut stdout,
        serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18" }
        }),
    );
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["serverInfo"]["name"], "apix");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");

    let tools = ask(
        &mut stdin,
        &mut stdout,
        serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    );
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(
        names,
        [
            "search_requests",
            "get_request",
            "send_request",
            "trigger_request",
            "run_sequence"
        ]
    );

    drop(stdin);
    assert!(child.wait().expect("wait").success());
}

#[test]
fn mcp_without_a_workspace_exits_with_a_message() {
    let (mut child, stdin, _stdout) = spawn_mcp(None);
    drop(stdin);
    let status = child.wait().expect("wait");
    assert_eq!(status.code(), Some(2));
}

#[test]
fn help_prints_the_modes_and_exits_cleanly() {
    let output = Command::new(env!("CARGO_BIN_EXE_apix"))
        .arg("--help")
        .output()
        .expect("run apix --help");
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("apix mcp"), "{text}");
}
