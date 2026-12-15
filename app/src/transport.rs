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

pub trait Transport: Send + Sync {
    /// Starts the request off the calling thread; `done` runs once from any thread.
    /// `max_body_bytes` caps the response body kept in memory.
    fn send(&self, request: Request, max_body_bytes: u64, done: Done) -> Cancel;
}

#[derive(Default)]
pub struct HttpTransport {
    engine: Engine,
}

impl Transport for HttpTransport {
    fn send(&self, request: Request, max_body_bytes: u64, done: Done) -> Cancel {
        let secure = request
            .url
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("https:");
        let options = SendOptions {
            max_body_bytes,
            ..SendOptions::default()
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
