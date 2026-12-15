use std::sync::{Arc, OnceLock};
use std::time::Instant;

use apix_core::{Request, Response, Size};
use tokio::runtime::Runtime;
use tokio::sync::watch;
use url::Url;

use crate::decode::{decode_body, parse_content_encodings};
use crate::exchange::{HopRequest, HopResponse, Shared, exchange, validate_headers};
use crate::redirect::{MAX_REDIRECTS, adjust_headers, plan_redirect};
use crate::timing::TimingAccumulator;
use crate::{SendError, SendOptions};

const WORKER_THREADS: usize = 2;

/// Owns the connection pool and a lazily started runtime; one per app.
pub struct Engine {
    shared: Arc<Shared>,
    runtime: OnceLock<Runtime>,
}

impl Engine {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared::default()),
            runtime: OnceLock::new(),
        }
    }

    /// Starts a request off the calling thread. `done` runs exactly once, on a worker thread,
    /// unless the request was cancelled first (then it runs with `SendError::Cancelled`).
    pub fn send(
        &self,
        request: Request,
        options: SendOptions,
        done: impl FnOnce(Result<Response, SendError>) + Send + 'static,
    ) -> InFlight {
        let (cancel_signal, mut cancelled) = watch::channel(false);
        let shared = self.shared.clone();
        self.runtime().spawn(async move {
            let work = tokio::spawn(run_with_deadline(shared, request, options));
            let abort = work.abort_handle();
            let outcome = tokio::select! {
                biased;
                _ = cancellation_requested(&mut cancelled) => {
                    abort.abort();
                    Err(SendError::Cancelled)
                }
                joined = work => match joined {
                    Ok(result) => result,
                    Err(error) if error.is_cancelled() => Err(SendError::Cancelled),
                    Err(_) => Err(SendError::Other("internal error: request task panicked".into())),
                },
            };
            done(outcome);
        });
        InFlight { cancel_signal }
    }

    fn runtime(&self) -> &Runtime {
        self.runtime.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(WORKER_THREADS)
                .thread_name("apix-http")
                .enable_all()
                .build()
                .expect("failed to start the apix-http runtime")
        })
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // A plain drop would block, and panics when the last handle dies on a worker thread.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// Handle to a running request; dropping it does not cancel.
pub struct InFlight {
    cancel_signal: watch::Sender<bool>,
}

impl InFlight {
    pub fn cancel(&self) {
        self.cancel_signal.send_replace(true);
    }
}

/// Dropping the `InFlight` handle must not cancel, so a closed channel means "never".
async fn cancellation_requested(signal: &mut watch::Receiver<bool>) {
    if signal.wait_for(|requested| *requested).await.is_err() {
        std::future::pending::<()>().await;
    }
}

async fn run_with_deadline(
    shared: Arc<Shared>,
    request: Request,
    options: SendOptions,
) -> Result<Response, SendError> {
    let work = run(&shared, request, &options);
    match options.timeout {
        Some(limit) => tokio::time::timeout(limit, work)
            .await
            .unwrap_or(Err(SendError::Timeout)),
        None => work.await,
    }
}

async fn run(
    shared: &Arc<Shared>,
    request: Request,
    options: &SendOptions,
) -> Result<Response, SendError> {
    let started = Instant::now();
    let mut url = parse_url(&request.effective_url())?;
    let mut method = request.method.clone();
    let mut headers = request.effective_headers();
    validate_headers(&headers)?;
    let mut timings = TimingAccumulator::default();
    let mut redirects_followed = 0;
    let mut digest_attempted = false;
    loop {
        let http_method = hyper::Method::from_bytes(method.as_str().as_bytes())
            .map_err(|_| SendError::Other(format!("invalid HTTP method {:?}", method.as_str())))?;
        let body = if method == request.method {
            &request.body
        } else {
            &apix_core::Body::None
        };
        let hop = exchange(
            shared,
            &HopRequest {
                method: &http_method,
                url: &url,
                headers: &headers,
                body,
                insecure: options.insecure,
                max_wire_bytes: options.max_body_bytes,
            },
        )
        .await?;
        timings.add(hop.timing);
        if hop.status == 401
            && !digest_attempted
            && !headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("authorization"))
            && let Some(challenge) = digest_challenge(&hop.headers)
            && let Some(authorization) =
                request
                    .auth
                    .digest_authorization(challenge, method.as_str(), &request_target(&url))
        {
            digest_attempted = true;
            headers.push(("Authorization".into(), authorization));
            continue;
        }
        let location = header_value(&hop.headers, "location");
        let redirect = match options.follow_redirects {
            true => plan_redirect(hop.status, &method, &url, location)?,
            false => None,
        };
        let Some(redirect) = redirect else {
            return Ok(finish(hop, options, timings, started));
        };
        redirects_followed += 1;
        if redirects_followed > MAX_REDIRECTS {
            return Err(SendError::Other(format!(
                "stopped after {MAX_REDIRECTS} redirects"
            )));
        }
        adjust_headers(&mut headers, &redirect);
        method = redirect.method;
        url = redirect.url;
    }
}

fn parse_url(raw: &str) -> Result<Url, SendError> {
    Url::parse(raw.trim()).map_err(|error| SendError::InvalidUrl(format!("{raw:?}: {error}")))
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn digest_challenge(headers: &[(String, String)]) -> Option<&str> {
    headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("www-authenticate"))
        .map(|(_, value)| value.as_str())
        .find(|value| {
            value
                .trim_start()
                .get(..6)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("digest"))
        })
}

fn request_target(url: &Url) -> String {
    match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_string(),
    }
}

fn finish(
    hop: HopResponse,
    options: &SendOptions,
    timings: TimingAccumulator,
    started: Instant,
) -> Response {
    let wire_length = hop.wire_body.len() as u64;
    let encodings = header_value(&hop.headers, "content-encoding")
        .and_then(parse_content_encodings)
        .unwrap_or_default();
    let (body, body_truncated) = if encodings.is_empty() {
        (hop.wire_body, hop.wire_truncated)
    } else {
        match decode_body(
            &encodings,
            hop.wire_body.clone(),
            options.max_body_bytes,
            hop.wire_truncated,
        ) {
            Ok(decoded) => (decoded.bytes, decoded.truncated || hop.wire_truncated),
            // Showing the raw bytes beats hiding a body the server mislabelled.
            Err(_) => (hop.wire_body, hop.wire_truncated),
        }
    };
    Response {
        status: hop.status,
        reason: hop.reason,
        http_version: hop.http_version.to_string(),
        headers: hop.headers,
        size: Size {
            headers: hop.head_bytes,
            body_wire: wire_length,
            body_decoded: body.len() as u64,
        },
        body,
        body_truncated,
        timing: timings.finish(started.elapsed()),
    }
}
