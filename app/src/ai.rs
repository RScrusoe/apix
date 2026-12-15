//! The AI chat panel: transcript, composer and the session it talks to.
//!
//! Pure state and transitions live here; `effects.rs` starts the CLI session and pumps its
//! events. The session hides behind [`ChatSession`] so tests never spawn `claude`.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use apix_ai::Event;
use rune::TextEdit;

/// One line in the transcript.
#[derive(Clone, Debug, PartialEq)]
pub struct AiMessage {
    pub role: Role,
    pub text: String,
    /// The tool call behind a [`Role::Tool`] line.
    pub tool: Option<AiTool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    Tool,
    Notice,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AiTool {
    pub id: String,
    pub name: String,
    /// One line of the call's arguments, for the card title.
    pub summary: String,
    pub result: Option<String>,
    pub is_error: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiStatus {
    Idle,
    Thinking,
}

/// What the last finished turn cost, shown in the status line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AiTurn {
    pub duration_ms: u64,
    pub cost_usd: f64,
    pub is_error: bool,
}

/// A live CLI session, behind a trait so tests never spawn `claude`.
pub trait ChatSession: Send {
    fn send(&mut self, text: &str) -> Result<(), String>;
    fn cancel(&mut self);
}

impl ChatSession for apix_ai::Session {
    fn send(&mut self, text: &str) -> Result<(), String> {
        apix_ai::Session::send(self, text).map_err(|error| error.to_string())
    }

    fn cancel(&mut self) {
        let _ = apix_ai::Session::cancel(self);
    }
}

/// Starts CLI sessions. The app spawns `claude`; tests return a fake session and their own
/// event channel, so no test ever needs a subscription or a network.
pub trait AiLauncher: Send + Sync {
    fn start(
        &self,
        command: &apix_ai::SessionCommand,
    ) -> Result<(Box<dyn ChatSession>, Receiver<Event>), String>;
}

/// The real launcher: the installed `claude` CLI.
pub struct CliLauncher;

impl AiLauncher for CliLauncher {
    fn start(
        &self,
        command: &apix_ai::SessionCommand,
    ) -> Result<(Box<dyn ChatSession>, Receiver<Event>), String> {
        let (session, events) =
            apix_ai::Session::start(command).map_err(|error| error.to_string())?;
        Ok((Box::new(session), events))
    }
}

pub struct AiState {
    pub open: bool,
    pub input: TextEdit,
    pub messages: Vec<AiMessage>,
    pub status: Option<AiStatus>,
    /// Width of the panel in points; dragged by its divider and remembered in preferences.
    pub width: f32,
    /// The model the running session reported.
    pub model: Option<String>,
    /// The model the user picked; applied when the next session starts.
    pub model_choice: Option<String>,
    pub model_menu: bool,
    /// The CLI session id, kept so a later turn can `--resume` after the process exits.
    pub session_id: Option<String>,
    pub last_turn: Option<AiTurn>,
    pub session: Option<Box<dyn ChatSession>>,
    /// Bumped whenever a session starts or is cancelled, so events from an old process are
    /// ignored instead of landing in the new conversation.
    pub generation: u64,
    /// Why the last turn failed; cleared when a new one starts.
    pub error: Option<String>,
}

impl Default for AiState {
    fn default() -> Self {
        Self {
            open: false,
            input: TextEdit::new(""),
            messages: Vec::new(),
            status: None,
            width: crate::theme::ai::PANEL_WIDTH,
            model: None,
            model_choice: None,
            model_menu: false,
            session_id: None,
            last_turn: None,
            session: None,
            generation: 0,
            error: None,
        }
    }
}

impl AiState {
    /// Keeps a dragged width inside what the window can show.
    pub fn clamp_width(width: f32) -> f32 {
        if width.is_finite() {
            width.clamp(
                crate::theme::ai::PANEL_MIN_WIDTH,
                crate::theme::ai::PANEL_MAX_WIDTH,
            )
        } else {
            crate::theme::ai::PANEL_WIDTH
        }
    }

    /// What the header chip says: the user's pick, else what the session reported.
    pub fn model_label(&self) -> String {
        let label = self
            .model_choice
            .as_deref()
            .or(self.model.as_deref())
            .unwrap_or("Default model");
        truncate(label, 22)
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.input.focused = true;
        }
    }

    pub fn is_thinking(&self) -> bool {
        self.status == Some(AiStatus::Thinking)
    }

    pub fn push_user(&mut self, text: &str) {
        self.messages.push(AiMessage {
            role: Role::User,
            text: text.to_string(),
            tool: None,
        });
    }

    pub fn notice(&mut self, text: impl Into<String>) {
        self.messages.push(AiMessage {
            role: Role::Notice,
            text: text.into(),
            tool: None,
        });
    }

    fn push_assistant(&mut self, text: &str) {
        if let Some(last) = self.messages.last_mut()
            && last.role == Role::Assistant
        {
            last.text.push_str(text);
            return;
        }
        self.messages.push(AiMessage {
            role: Role::Assistant,
            text: text.to_string(),
            tool: None,
        });
    }

    fn tool_mut(&mut self, id: &str) -> Option<&mut AiTool> {
        self.messages
            .iter_mut()
            .rev()
            .filter_map(|message| message.tool.as_mut())
            .find(|tool| tool.id == id)
    }

    pub fn apply_event(&mut self, event: Event) {
        match event {
            Event::SystemInit { session_id, model } => {
                self.session_id = Some(session_id);
                if model.is_some() {
                    self.model = model;
                }
            }
            Event::AssistantText { text } => self.push_assistant(&text),
            Event::ToolUse { id, name, input } => {
                let summary = summarize(&input);
                self.messages.push(AiMessage {
                    role: Role::Tool,
                    text: String::new(),
                    tool: Some(AiTool {
                        id,
                        name,
                        summary,
                        result: None,
                        is_error: false,
                    }),
                });
            }
            Event::ToolResult {
                tool_use_id,
                is_error,
                text,
            } => {
                if let Some(tool) = self.tool_mut(&tool_use_id) {
                    tool.result = Some(text);
                    tool.is_error = is_error;
                }
            }
            Event::Result {
                is_error,
                duration_ms,
                cost_usd,
                message,
            } => {
                self.status = Some(AiStatus::Idle);
                self.last_turn = Some(AiTurn {
                    duration_ms,
                    cost_usd,
                    is_error,
                });
                if is_error {
                    let text =
                        message.unwrap_or_else(|| "The last turn ended with an error.".into());
                    self.error = Some(text.clone());
                    self.notice(text);
                }
            }
            Event::Unknown => {}
        }
    }

    /// The CLI process is gone: forget it and stop the spinner.
    pub fn session_ended(&mut self) {
        self.session = None;
        if self.is_thinking() {
            self.status = Some(AiStatus::Idle);
            self.notice("The session ended before the turn finished.");
        }
    }
}

/// A short one-line summary of a tool call's arguments for the card title.
fn summarize(input: &serde_json::Value) -> String {
    for key in ["query", "path", "url", "name"] {
        if let Some(value) = input.get(key).and_then(serde_json::Value::as_str) {
            return truncate(value, 80);
        }
    }
    let text = input.to_string();
    if text == "{}" || text == "null" {
        String::new()
    } else {
        truncate(&text, 80)
    }
}

fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

/// `APIX_CLAUDE` wins, then the first `claude` on `PATH`.
pub fn claude_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("APIX_CLAUDE") {
        return Some(PathBuf::from(path));
    }
    let path = std::env::var_os("PATH")?;
    find_on_path("claude", &path)
}

fn find_on_path(name: &str, path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// Appended to the CLI's own prompt: what apix is and when to reach for its tools.
pub const SYSTEM_PROMPT: &str = "\
You are the AI assistant inside apix, a native API client for macOS written in Rust.
You can read and run the user's saved requests through the `apix` MCP server. Its tools are:
- search_requests: find saved requests by name, URL, method or folder
- get_request: read one saved request in full
- send_request: send one request, saved or inline, with optional overrides
- run_sequence: send several requests in order, passing values between them
- trigger_request: send a saved request with overrides, without exposing its secrets
When the user asks about their APIs, requests, endpoints or environments, or wants something sent or chained, use these tools first instead of guessing.
Never invent request contents: read them with get_request. Prefer trigger_request when you only need a saved request plus small overrides.";

/// The session command for the current workspace, resuming the previous session when known.
pub fn session_command(s: &crate::state::State) -> Result<apix_ai::SessionCommand, String> {
    let claude = claude_binary()
        .ok_or("Claude Code was not found. Install the `claude` CLI or set APIX_CLAUDE.")?;
    let workspace = s
        .paths
        .as_ref()
        .map(|paths| paths.workspace().to_path_buf())
        .ok_or("No workspace is open, so the AI cannot read your requests.")?;
    let apix_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("apix"));
    let command =
        apix_ai::SessionCommand::new(claude, apix_exe, workspace).with_system_prompt(SYSTEM_PROMPT);
    let command = match &s.ai.model_choice {
        Some(model) => command.with_model(model.clone()),
        None => command,
    };
    Ok(match &s.ai.session_id {
        Some(session_id) => command.with_resume(session_id),
        None => command,
    })
}

#[cfg(test)]
mod tests {
    use apix_ai::Event;
    use serde_json::json;

    use super::*;

    #[test]
    fn width_is_clamped_and_nan_falls_back() {
        assert_eq!(
            AiState::clamp_width(100.0),
            crate::theme::ai::PANEL_MIN_WIDTH
        );
        assert_eq!(
            AiState::clamp_width(9_999.0),
            crate::theme::ai::PANEL_MAX_WIDTH
        );
        assert_eq!(AiState::clamp_width(400.0), 400.0);
        assert_eq!(
            AiState::clamp_width(f32::NAN),
            crate::theme::ai::PANEL_WIDTH
        );
    }

    #[test]
    fn model_label_prefers_the_users_choice() {
        let mut ai = AiState::default();
        assert_eq!(ai.model_label(), "Default model");
        ai.model = Some("claude-sonnet".into());
        assert_eq!(ai.model_label(), "claude-sonnet");
        ai.model_choice = Some("opus".into());
        assert_eq!(ai.model_label(), "opus");
    }

    #[test]
    fn toggle_opens_and_focuses_the_composer() {
        let mut ai = AiState::default();
        ai.toggle();
        assert!(ai.open);
        assert!(ai.input.focused);
        ai.toggle();
        assert!(!ai.open);
    }

    #[test]
    fn assistant_chunks_merge_into_one_message() {
        let mut ai = AiState::default();
        ai.apply_event(Event::AssistantText { text: "Hel".into() });
        ai.apply_event(Event::AssistantText { text: "lo".into() });
        assert_eq!(ai.messages.len(), 1);
        assert_eq!(ai.messages[0].role, Role::Assistant);
        assert_eq!(ai.messages[0].text, "Hello");
    }

    #[test]
    fn a_tool_result_attaches_to_its_tool_card() {
        let mut ai = AiState::default();
        ai.apply_event(Event::ToolUse {
            id: "t1".into(),
            name: "search_requests".into(),
            input: json!({ "query": "users" }),
        });
        ai.apply_event(Event::ToolResult {
            tool_use_id: "t1".into(),
            is_error: true,
            text: "boom".into(),
        });
        let tool = ai.messages[0].tool.as_ref().expect("a tool card");
        assert_eq!(tool.name, "search_requests");
        assert_eq!(tool.summary, "users");
        assert_eq!(tool.result.as_deref(), Some("boom"));
        assert!(tool.is_error);
    }

    #[test]
    fn a_result_event_ends_the_turn_and_records_the_cost() {
        let mut ai = AiState {
            status: Some(AiStatus::Thinking),
            ..AiState::default()
        };
        ai.apply_event(Event::Result {
            is_error: false,
            duration_ms: 900,
            cost_usd: 0.02,
            message: None,
        });
        assert_eq!(ai.status, Some(AiStatus::Idle));
        assert_eq!(
            ai.last_turn,
            Some(AiTurn {
                duration_ms: 900,
                cost_usd: 0.02,
                is_error: false
            })
        );
        assert!(ai.error.is_none());
    }

    #[test]
    fn an_error_result_leaves_a_visible_notice() {
        let mut ai = AiState {
            status: Some(AiStatus::Thinking),
            ..AiState::default()
        };
        ai.apply_event(Event::Result {
            is_error: true,
            duration_ms: 10,
            cost_usd: 0.0,
            message: Some("too many turns".into()),
        });
        assert_eq!(ai.error.as_deref(), Some("too many turns"));
        assert_eq!(ai.messages.last().map(|m| m.role), Some(Role::Notice));
        assert!(ai.messages.last().unwrap().text.contains("too many turns"));
    }

    #[test]
    fn a_session_that_dies_mid_turn_stops_the_spinner_with_a_notice() {
        let mut ai = AiState {
            status: Some(AiStatus::Thinking),
            ..AiState::default()
        };
        ai.session_ended();
        assert!(!ai.is_thinking());
        assert_eq!(ai.messages.last().map(|m| m.role), Some(Role::Notice));
    }

    #[test]
    fn find_on_path_returns_the_first_existing_candidate() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        std::fs::write(second.path().join("claude"), "#!/bin/sh\n").unwrap();
        let path = std::env::join_paths([first.path(), second.path()]).unwrap();
        assert_eq!(
            find_on_path("claude", &path),
            Some(second.path().join("claude"))
        );
        let empty = std::env::join_paths([first.path()]).unwrap();
        assert_eq!(find_on_path("claude", &empty), None);
    }

    #[test]
    fn summarize_prefers_a_readable_argument_and_truncates() {
        assert_eq!(
            summarize(&json!({ "path": "Scratch/ping.toml" })),
            "Scratch/ping.toml"
        );
        assert_eq!(summarize(&json!({})), "");
        let long = "x".repeat(200);
        assert_eq!(summarize(&json!({ "query": long })).chars().count(), 81);
    }
}
