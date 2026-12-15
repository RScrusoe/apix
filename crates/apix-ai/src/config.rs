//! The `claude --mcp-config` payload and the command line that launches a session.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// The MCP server the session connects to: the apix binary running `apix mcp`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServerConfig {
    pub apix_exe: PathBuf,
    pub workspace: PathBuf,
}

impl McpServerConfig {
    pub fn new(apix_exe: impl Into<PathBuf>, workspace: impl Into<PathBuf>) -> Self {
        Self {
            apix_exe: apix_exe.into(),
            workspace: workspace.into(),
        }
    }

    pub fn to_value(&self) -> Value {
        json!({
            "mcpServers": {
                "apix": {
                    "command": self.apix_exe.to_string_lossy().into_owned(),
                    "args": ["mcp"],
                    "env": { "APIX_WORKSPACE": self.workspace.to_string_lossy().into_owned() },
                }
            }
        })
    }
}

/// The JSON the CLI receives after `--mcp-config`.
pub fn server_config(apix_exe: &Path, workspace: &Path) -> Value {
    McpServerConfig::new(apix_exe, workspace).to_value()
}

/// Everything needed to spawn one session. Use the `with_*` methods to add optional flags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionCommand {
    pub claude: PathBuf,
    pub apix_exe: PathBuf,
    pub workspace: PathBuf,
    pub model: Option<String>,
    pub resume: Option<String>,
    pub permission_mode: Option<String>,
    /// Extra instructions appended to the CLI's own system prompt.
    pub system_prompt: Option<String>,
}

impl SessionCommand {
    pub fn new(
        claude: impl Into<PathBuf>,
        apix_exe: impl Into<PathBuf>,
        workspace: impl Into<PathBuf>,
    ) -> Self {
        Self {
            claude: claude.into(),
            apix_exe: apix_exe.into(),
            workspace: workspace.into(),
            model: None,
            resume: None,
            permission_mode: None,
            system_prompt: None,
        }
    }

    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    pub fn with_resume(mut self, session_id: impl Into<String>) -> Self {
        self.resume = Some(session_id.into());
        self
    }

    pub fn with_permission_mode(mut self, mode: impl Into<String>) -> Self {
        self.permission_mode = Some(mode.into());
        self
    }

    pub fn with_system_prompt(mut self, prompt: impl Into<String>) -> Self {
        self.system_prompt = Some(prompt.into());
        self
    }

    pub fn args(&self) -> Vec<String> {
        let config = server_config(&self.apix_exe, &self.workspace).to_string();
        let mut args = vec![
            "--print".to_string(),
            // stream-json output in print mode expects the verbose event stream.
            "--verbose".to_string(),
            "--input-format".to_string(),
            "stream-json".to_string(),
            "--output-format".to_string(),
            "stream-json".to_string(),
            "--include-partial-messages".to_string(),
            "--mcp-config".to_string(),
            config,
            "--strict-mcp-config".to_string(),
            "--allowedTools".to_string(),
            "mcp__apix__search_requests".to_string(),
            "mcp__apix__get_request".to_string(),
            "mcp__apix__send_request".to_string(),
            "mcp__apix__trigger_request".to_string(),
            "mcp__apix__run_sequence".to_string(),
        ];
        if let Some(model) = &self.model {
            args.push("--model".to_string());
            args.push(model.clone());
        }
        if let Some(session_id) = &self.resume {
            args.push("--resume".to_string());
            args.push(session_id.clone());
        }
        if let Some(mode) = &self.permission_mode {
            args.push("--permission-mode".to_string());
            args.push(mode.clone());
        }
        if let Some(prompt) = &self.system_prompt {
            args.push("--append-system-prompt".to_string());
            args.push(prompt.clone());
        }
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
        let position = args.iter().position(|arg| arg == flag)?;
        args.get(position + 1).map(String::as_str)
    }

    #[test]
    fn server_config_points_at_the_apix_binary_and_workspace() {
        let value = server_config(Path::new("/bin/apix"), Path::new("/work/ws"));
        let server = &value["mcpServers"]["apix"];
        assert_eq!(server["command"], "/bin/apix");
        assert_eq!(server["args"], json!(["mcp"]));
        assert_eq!(server["env"]["APIX_WORKSPACE"], "/work/ws");
    }

    #[test]
    fn args_contain_every_required_flag_and_tool() {
        let command = SessionCommand::new("/bin/claude", "/bin/apix", "/work/ws");
        let args = command.args();
        for flag in [
            "--print",
            "--verbose",
            "--input-format",
            "--output-format",
            "--include-partial-messages",
            "--mcp-config",
            "--strict-mcp-config",
            "--allowedTools",
        ] {
            assert!(args.iter().any(|arg| arg == flag), "missing {flag}");
        }
        assert_eq!(flag_value(&args, "--input-format"), Some("stream-json"));
        assert_eq!(flag_value(&args, "--output-format"), Some("stream-json"));
        for tool in [
            "mcp__apix__search_requests",
            "mcp__apix__get_request",
            "mcp__apix__send_request",
            "mcp__apix__trigger_request",
            "mcp__apix__run_sequence",
        ] {
            assert!(args.iter().any(|arg| arg == tool), "missing {tool}");
        }
        let config: Value =
            serde_json::from_str(flag_value(&args, "--mcp-config").unwrap()).unwrap();
        assert_eq!(
            config,
            server_config(Path::new("/bin/apix"), Path::new("/work/ws"))
        );
    }

    #[test]
    fn optional_flags_appear_only_when_set() {
        let base = SessionCommand::new("/bin/claude", "/bin/apix", "/work/ws").args();
        for flag in [
            "--model",
            "--resume",
            "--permission-mode",
            "--append-system-prompt",
        ] {
            assert!(!base.iter().any(|arg| arg == flag), "{flag} set by default");
        }

        let full = SessionCommand::new("/bin/claude", "/bin/apix", "/work/ws")
            .with_model("claude-opus-4-1")
            .with_resume("session-42")
            .with_permission_mode("plan")
            .with_system_prompt("be brief")
            .args();
        assert_eq!(flag_value(&full, "--model"), Some("claude-opus-4-1"));
        assert_eq!(flag_value(&full, "--resume"), Some("session-42"));
        assert_eq!(flag_value(&full, "--permission-mode"), Some("plan"));
        assert_eq!(
            flag_value(&full, "--append-system-prompt"),
            Some("be brief")
        );
    }
}
