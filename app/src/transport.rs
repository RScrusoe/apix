//! The seam between the UI and the network. The real transport wraps `apix_http::Engine`;
//! tests substitute a fake so no UI test touches a socket.

use std::sync::Arc;

use apix_core::{Request, Response};
use apix_format::Document;
use apix_http::{Engine, SendError, SendOptions};

/// A finished exchange: the response with its body moved into prepared lines.
#[derive(Clone)]
pub struct Reply {
    pub response: Response,
    /// Whether the request used TLS; a reused connection cannot tell us from its timing alone.
    pub secure: bool,
    pub lines: Arc<Document>,
}

pub type Done = Box<dyn FnOnce(Result<Reply, SendError>) + Send>;
pub type Cancel = Box<dyn Fn() + Send>;

/// The user's network settings, passed to every send.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SendConfig {
    /// Caps the response body kept in memory.
    pub max_body_bytes: u64,
    pub timeout: Option<std::time::Duration>,
    pub follow_redirects: bool,
    /// Skip certificate checks (Preferences' "Verify TLS" switched off).
    pub insecure: bool,
}

impl Default for SendConfig {
    fn default() -> Self {
        Self {
            max_body_bytes: 256 * 1024 * 1024,
            timeout: Some(std::time::Duration::from_secs(60)),
            follow_redirects: true,
            insecure: false,
        }
    }
}

pub trait Transport: Send + Sync {
    /// Starts the request off the calling thread; `done` runs once from any thread.
    fn send(&self, request: Request, config: SendConfig, done: Done) -> Cancel;
}

#[derive(Default)]
pub struct HttpTransport {
    engine: Engine,
}

impl Transport for HttpTransport {
    fn send(&self, request: Request, config: SendConfig, done: Done) -> Cancel {
        let secure = request
            .url
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("https:");
        let options = SendOptions {
            max_body_bytes: config.max_body_bytes,
            timeout: config.timeout,
            follow_redirects: config.follow_redirects,
            insecure: config.insecure,
        };
        let in_flight = self.engine.send(request, options, move |result| {
            done(result.map(|response| prepare_reply(response, secure)));
        });
        Box::new(move || in_flight.cancel())
    }
}

/// Runs on the engine's worker so the UI thread never touches body bytes.
fn prepare_reply(mut response: Response, secure: bool) -> Reply {
    let body = std::mem::take(&mut response.body);
    let content_type = response.content_type().map(str::to_owned);
    let document = Document::prepare(content_type.as_deref(), &body);
    Reply {
        response,
        secure,
        lines: Arc::new(document),
    }
}
