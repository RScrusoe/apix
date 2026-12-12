//! Instrumented HTTP engine: hyper + rustls with per-phase timing, manual redirects and decoding.

mod body;
mod connector;
mod decode;
mod engine;
mod exchange;
mod pool;
mod redirect;
mod timing;

use std::time::Duration;

pub use engine::{Engine, InFlight};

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
