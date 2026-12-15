//! Drives a Claude Code session over the user's existing subscription.
//!
//! The crate spawns the installed `claude` CLI in print/stream-json mode and wires it to the
//! local apix MCP server. It is pure Rust: the app layer owns the thread that pumps [`Event`]s.

mod config;
mod message;
mod session;

pub use config::{McpServerConfig, SessionCommand, server_config};
pub use message::{Event, encode_user_message, parse_line};
pub use session::{Session, SessionError};
