//! JSONL in and out: one user message per `send`, one parsed event per output line.

use serde::Deserialize;
use serde_json::{Value, json};

/// Events from the CLI, in the shape produced by `--output-format stream-json`.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    SystemInit {
        session_id: String,
        /// The model the session is actually running, when the CLI says.
        model: Option<String>,
    },
    AssistantText {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        is_error: bool,
        text: String,
    },
    Result {
        is_error: bool,
        duration_ms: u64,
        cost_usd: f64,
        /// Why the turn failed, when the CLI said so.
        message: Option<String>,
    },
    Unknown,
}

/// One line for `--input-format stream-json`. Embedded newlines stay escaped inside the JSON.
pub fn encode_user_message(text: &str) -> String {
    json!({
        "type": "user",
        "message": {
            "role": "user",
            "content": [{ "type": "text", "text": text }]
        }
    })
    .to_string()
}

/// Parses one output line. Returns `None` only when the line is not a JSON object at all.
pub fn parse_line(line: &str) -> Option<Event> {
    parse_events(line).into_iter().next()
}

/// All events carried by one line. A message can hold several content blocks.
pub(crate) fn parse_events(line: &str) -> Vec<Event> {
    let Ok(record) = serde_json::from_str::<Record>(line) else {
        return Vec::new();
    };
    match record.kind.as_str() {
        "system" => record
            .session_id
            .map(|session_id| Event::SystemInit {
                session_id,
                model: record.model,
            })
            .into_iter()
            .collect(),
        "result" => {
            let message = if record.is_error {
                record.result.or(record.subtype)
            } else {
                None
            };
            vec![Event::Result {
                is_error: record.is_error,
                duration_ms: record.duration_ms,
                cost_usd: if record.total_cost_usd != 0.0 {
                    record.total_cost_usd
                } else {
                    record.cost_usd
                },
                message,
            }]
        }
        "assistant" | "user" => {
            let Some(message) = record.message else {
                return vec![Event::Unknown];
            };
            let from_user = record.kind == "user";
            let events: Vec<_> = message
                .content
                .into_iter()
                .filter_map(|block| block_event(block, from_user))
                .collect();
            if events.is_empty() {
                vec![Event::Unknown]
            } else {
                events
            }
        }
        _ => vec![Event::Unknown],
    }
}

fn block_event(block: Block, from_user: bool) -> Option<Event> {
    match (from_user, block.kind.as_str()) {
        (false, "text") => block.text.map(|text| Event::AssistantText { text }),
        (false, "tool_use") => Some(Event::ToolUse {
            id: block.id.unwrap_or_default(),
            name: block.name.unwrap_or_default(),
            input: block.input.unwrap_or(Value::Null),
        }),
        (true, "tool_result") => Some(Event::ToolResult {
            tool_use_id: block.tool_use_id.unwrap_or_default(),
            is_error: block.is_error,
            text: result_text(block.content),
        }),
        _ => None,
    }
}

fn result_text(content: Option<BlockContent>) -> String {
    match content {
        Some(BlockContent::Text(text)) => text,
        Some(BlockContent::Blocks(blocks)) => blocks
            .into_iter()
            .filter_map(|block| block.text)
            .collect::<Vec<_>>()
            .join("\n"),
        None => String::new(),
    }
}

#[derive(Deserialize)]
struct Record {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    model: Option<String>,
    message: Option<Message>,
    #[serde(default)]
    is_error: bool,
    #[serde(default)]
    duration_ms: u64,
    #[serde(default)]
    total_cost_usd: f64,
    #[serde(default)]
    cost_usd: f64,
    #[serde(default)]
    subtype: Option<String>,
    #[serde(default)]
    result: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    content: Vec<Block>,
}

#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    input: Option<Value>,
    #[serde(default)]
    tool_use_id: Option<String>,
    #[serde(default)]
    content: Option<BlockContent>,
    #[serde(default)]
    is_error: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum BlockContent {
    Text(String),
    Blocks(Vec<Block>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_user_message_is_one_jsonl_line_with_a_text_block() {
        let line = encode_user_message("first line\nsecond line");
        assert!(!line.contains('\n'));
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["type"], "user");
        assert_eq!(value["message"]["role"], "user");
        assert_eq!(value["message"]["content"][0]["type"], "text");
        assert_eq!(
            value["message"]["content"][0]["text"],
            "first line\nsecond line"
        );
    }

    #[test]
    fn parse_line_reads_system_init_and_its_model() {
        let event = parse_line(
            r#"{"type":"system","subtype":"init","session_id":"abc","model":"claude-sonnet"}"#,
        );
        assert_eq!(
            event,
            Some(Event::SystemInit {
                session_id: "abc".into(),
                model: Some("claude-sonnet".into()),
            })
        );
        assert_eq!(
            parse_line(r#"{"type":"system","subtype":"init","session_id":"abc"}"#),
            Some(Event::SystemInit {
                session_id: "abc".into(),
                model: None,
            })
        );
    }

    #[test]
    fn parse_line_reads_assistant_text() {
        let event = parse_line(
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"hello"}]}}"#,
        );
        assert_eq!(
            event,
            Some(Event::AssistantText {
                text: "hello".into()
            })
        );
    }

    #[test]
    fn parse_line_reads_tool_use_with_its_input() {
        let event = parse_line(
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"get_request","input":{"path":"a.toml"}}]}}"#,
        );
        assert_eq!(
            event,
            Some(Event::ToolUse {
                id: "t1".into(),
                name: "get_request".into(),
                input: json!({ "path": "a.toml" }),
            })
        );
    }

    #[test]
    fn parse_line_reads_tool_result_from_a_user_message() {
        let event = parse_line(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":"no such request"}]}}"#,
        );
        assert_eq!(
            event,
            Some(Event::ToolResult {
                tool_use_id: "t1".into(),
                is_error: true,
                text: "no such request".into(),
            })
        );
    }

    #[test]
    fn parse_line_joins_text_blocks_in_a_tool_result() {
        let events = parse_events(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t2","content":[{"type":"text","text":"one"},{"type":"text","text":"two"}]}]}}"#,
        );
        assert_eq!(
            events,
            vec![Event::ToolResult {
                tool_use_id: "t2".into(),
                is_error: false,
                text: "one\ntwo".into(),
            }]
        );
    }

    #[test]
    fn parse_line_reads_result_totals() {
        let event = parse_line(
            r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":42,"total_cost_usd":0.0123}"#,
        );
        assert_eq!(
            event,
            Some(Event::Result {
                is_error: false,
                duration_ms: 42,
                cost_usd: 0.0123,
                message: None,
            })
        );
    }

    #[test]
    fn an_error_result_carries_its_message() {
        let event = parse_line(
            r#"{"type":"result","subtype":"error_max_turns","is_error":true,"duration_ms":5,"result":"too many turns"}"#,
        );
        assert_eq!(
            event,
            Some(Event::Result {
                is_error: true,
                duration_ms: 5,
                cost_usd: 0.0,
                message: Some("too many turns".into()),
            })
        );
    }

    #[test]
    fn parse_events_returns_every_block_in_one_message() {
        let events = parse_events(
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"a"},{"type":"tool_use","id":"t3","name":"send_request","input":{}}]}}"#,
        );
        assert_eq!(
            events,
            vec![
                Event::AssistantText { text: "a".into() },
                Event::ToolUse {
                    id: "t3".into(),
                    name: "send_request".into(),
                    input: json!({}),
                },
            ]
        );
    }

    #[test]
    fn parse_line_returns_none_for_malformed_json() {
        assert_eq!(parse_line("not json"), None);
        assert_eq!(parse_line("[]"), None);
    }

    #[test]
    fn parse_line_returns_unknown_for_an_unrecognized_type() {
        assert_eq!(
            parse_line(r#"{"type":"stream_event","event":{}}"#),
            Some(Event::Unknown)
        );
    }
}
