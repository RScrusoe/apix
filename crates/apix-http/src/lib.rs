//! Instrumented HTTP engine. API contract is fixed; bodies are stubs until implemented.

use std::time::Duration;

use apix_core::{Request, Response};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendOptions {
    pub timeout: Option<Duration>,
    pub follow_redirects: bool,
    pub max_body_bytes: u64,
    pub insecure: bool,
}

impl Default for SendOptions {
    fn default() -> Self {
        Self {
            timeout: Some(Duration::from_secs(60)),
            follow_redirects: true,
            max_body_bytes: 256 * 1024 * 1024,
            insecure: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("DNS lookup failed: {0}")]
    Dns(String),
    #[error("connection failed: {0}")]
    Connect(String),
    #[error("TLS handshake failed: {0}")]
    Tls(String),
    #[error("timed out")]
    Timeout,
    #[error("cancelled")]
    Cancelled,
    #[error("could not read {path}: {message}")]
    File { path: String, message: String },
    #[error("{0}")]
    Other(String),
}

/// Owns the connection pool and a lazily started runtime; one per app.
pub struct Engine {}

impl Engine {
    pub fn new() -> Self {
        Self {}
    }

    /// Starts a request off the calling thread. `done` runs exactly once, on a worker thread,
    /// unless the request was cancelled first (then it runs with `SendError::Cancelled`).
    pub fn send(
        &self,
        request: Request,
        options: SendOptions,
        done: impl FnOnce(Result<Response, SendError>) + Send + 'static,
    ) -> InFlight {
        let _ = (request, options, done);
        todo!("apix-http send")
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

/// Handle to a running request; dropping it does not cancel.
pub struct InFlight {}

impl InFlight {
    pub fn cancel(&self) {}
}
