//! Spawns `claude`, pumps its JSONL output on a reader thread and owns its lifetime.
//!
//! [`Session::start`] hands back the event stream separately, so the app can keep the process
//! (to send and cancel) on the UI thread while a worker owns the events.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};

use crate::config::SessionCommand;
use crate::message::{Event, encode_user_message, parse_events};

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("could not start claude: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("claude stdout is not piped")]
    MissingStdout,
    #[error("claude stdin is not piped")]
    MissingStdin,
    #[error("could not start the output reader: {0}")]
    Reader(#[source] std::io::Error),
    #[error("could not send a message to claude: {0}")]
    Write(#[source] std::io::Error),
    #[error("could not stop claude: {0}")]
    Kill(#[source] std::io::Error),
}

/// A running CLI session: the process and its stdin. Events arrive on the receiver returned by
/// [`Session::start`]; nothing here polls or ticks.
pub struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Session {
    pub fn start(command: &SessionCommand) -> Result<(Self, Receiver<Event>), SessionError> {
        let mut child = Command::new(&command.claude)
            .args(command.args())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(SessionError::Spawn)?;
        // The child is already running: never leave it behind when the pipes are not what we
        // asked for or the reader cannot start.
        let stdin = match child.stdin.take() {
            Some(stdin) => stdin,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SessionError::MissingStdin);
            }
        };
        let stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SessionError::MissingStdout);
            }
        };
        let (sender, events) = mpsc::channel();
        if let Err(error) = std::thread::Builder::new()
            .name("apix-ai-output".to_string())
            .spawn(move || read_events(stdout, sender))
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(SessionError::Reader(error));
        }
        let session = Self {
            child,
            stdin: Some(stdin),
        };
        Ok((session, events))
    }

    /// Writes one JSONL user message and flushes so the CLI can act on it immediately.
    pub fn send(&mut self, text: &str) -> Result<(), SessionError> {
        let stdin = self.stdin.as_mut().ok_or(SessionError::MissingStdin)?;
        writeln!(stdin, "{}", encode_user_message(text)).map_err(SessionError::Write)?;
        stdin.flush().map_err(SessionError::Write)?;
        Ok(())
    }

    /// Kills the CLI and reaps it. Safe to call more than once.
    pub fn cancel(&mut self) -> Result<(), SessionError> {
        match self.child.kill() {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::InvalidInput => {}
            Err(error) => return Err(SessionError::Kill(error)),
        }
        let _ = self.child.wait();
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stdin = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
        // The reader thread is left to exit on its own when the pipe closes: joining it here
        // could block the UI thread forever if a grandchild still holds the pipe open.
    }
}

fn read_events(stdout: ChildStdout, sender: mpsc::Sender<Event>) {
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else {
            return;
        };
        if line.trim().is_empty() {
            continue;
        }
        for event in parse_events(&line) {
            if matches!(event, Event::Unknown) {
                continue;
            }
            if sender.send(event).is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn start_reports_a_missing_claude_binary() {
        let missing = Path::new("/nonexistent/apix-ai/claude");
        let command = SessionCommand::new(missing, "/bin/apix", "/work/ws");
        match Session::start(&command) {
            Ok(_) => panic!("claude is not installed here"),
            Err(error) => assert!(matches!(error, SessionError::Spawn(_))),
        }
    }
}
