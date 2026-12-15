use std::time::Instant;

use apix_core::Body;
use bytes::Bytes;
use http_body::Body as _;
use http_body_util::BodyExt;
use hyper::body::Incoming;
use hyper::client::conn::{http1, http2};
use hyper::header::{HeaderName, HeaderValue};
use hyper::{HeaderMap, Version};
use hyper_util::rt::{TokioExecutor, TokioIo};
use url::Url;

use crate::SendError;
use crate::body::{SegmentBody, WireBody, prepare_body};
use crate::connector::{Connected, Connector, Target};
use crate::pool::{Pool, PoolKey, Sender};
use crate::timing::{ConnectionPhases, HopTiming};

const USER_AGENT: &str = concat!("apix/", env!("CARGO_PKG_VERSION"));
const ACCEPT_ENCODING: &str = "gzip, deflate, br, zstd";

#[derive(Default)]
pub(crate) struct Shared {
    pub pool: Pool,
    pub connector: Connector,
}

pub(crate) struct HopRequest<'a> {
    pub method: &'a hyper::Method,
    pub url: &'a Url,
    pub headers: &'a [(String, String)],
    pub body: &'a Body,
    pub insecure: bool,
    pub max_wire_bytes: u64,
}

pub(crate) struct HopResponse {
    pub status: u16,
    pub reason: String,
    pub http_version: &'static str,
    pub headers: Vec<(String, String)>,
    pub head_bytes: u64,
    pub wire_body: Vec<u8>,
    pub wire_truncated: bool,
    pub timing: HopTiming,
}

pub(crate) fn target_of(url: &Url) -> Result<Target, SendError> {
    let https = match url.scheme() {
        "http" => false,
        "https" => true,
        other => {
            return Err(SendError::InvalidUrl(format!(
                "unsupported scheme {other:?}"
            )));
        }
    };
    let host = match url.host() {
        Some(url::Host::Domain(domain)) => domain.to_string(),
        Some(url::Host::Ipv4(ip)) => ip.to_string(),
        Some(url::Host::Ipv6(ip)) => ip.to_string(),
        None => return Err(SendError::InvalidUrl(format!("missing host in {url}"))),
    };
    let port = url
        .port_or_known_default()
        .unwrap_or(if https { 443 } else { 80 });
    Ok(Target { https, host, port })
}

/// One request/response over a pooled or fresh connection. A pooled connection that turns out
/// to be dead is retried once on a fresh one, because the server may have closed it while idle.
pub(crate) async fn exchange(
    shared: &std::sync::Arc<Shared>,
    request: &HopRequest<'_>,
) -> Result<HopResponse, SendError> {
    let target = target_of(request.url)?;
    let key = PoolKey {
        target: target.clone(),
        insecure: request.insecure,
    };
    let mut allow_pooled = true;
    loop {
        let prepared = prepare_body(request.body).await?;
        let pooled = if allow_pooled {
            shared.pool.checkout(&key).await
        } else {
            None
        };
        let reused = pooled.is_some();
        let (mut sender, phases) = match pooled {
            Some(sender) => (sender, ConnectionPhases::default()),
            None => open_connection(shared, &target, &key, request.insecure).await?,
        };
        let http_request = build_request(
            request,
            &sender,
            prepared.body,
            prepared.forced_content_type,
        )?;
        let sent_at = Instant::now();
        let response = match &mut sender {
            Sender::Http1(sender) => sender.send_request(http_request).await,
            Sender::Http2(sender) => sender.send_request(http_request).await,
        };
        let response = match response {
            Ok(response) => response,
            Err(_) if reused => {
                allow_pooled = false;
                continue;
            }
            Err(error) => return Err(SendError::Other(describe(&error))),
        };
        let ttfb = sent_at.elapsed();
        return read_response(shared, key, sender, response, request, phases, ttfb).await;
    }
}

async fn open_connection(
    shared: &std::sync::Arc<Shared>,
    target: &Target,
    key: &PoolKey,
    insecure: bool,
) -> Result<(Sender, ConnectionPhases), SendError> {
    let Connected {
        io,
        negotiated_h2,
        phases,
    } = shared.connector.connect(target, insecure).await?;
    let io = TokioIo::new(io);
    let sender = if negotiated_h2 {
        let (sender, connection) = http2::Builder::new(TokioExecutor::new())
            .handshake(io)
            .await
            .map_err(|error| SendError::Connect(describe(&error)))?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        shared
            .pool
            .checkin(key.clone(), Sender::Http2(sender.clone()));
        Sender::Http2(sender)
    } else {
        let (sender, connection) = http1::Builder::new()
            .preserve_header_case(true)
            .handshake(io)
            .await
            .map_err(|error| SendError::Connect(describe(&error)))?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        Sender::Http1(sender)
    };
    let mut sender = sender;
    sender.ready().await;
    Ok((sender, phases))
}

fn build_request(
    request: &HopRequest<'_>,
    sender: &Sender,
    body: SegmentBody,
    forced_content_type: Option<String>,
) -> Result<hyper::Request<SegmentBody>, SendError> {
    let is_h2 = matches!(sender, Sender::Http2(_));
    let uri = if is_h2 {
        request.url[..url::Position::AfterQuery].to_string()
    } else {
        request.url[url::Position::BeforePath..url::Position::AfterQuery].to_string()
    };
    let mut builder = hyper::Request::builder()
        .method(request.method.clone())
        .uri(uri);
    let headers = builder.headers_mut().expect("builder has no error yet");
    let mut user_headers: Vec<(String, String)> = request.headers.to_vec();
    if let Some(content_type) = forced_content_type {
        user_headers.retain(|(name, _)| !name.eq_ignore_ascii_case("content-type"));
        user_headers.push(("Content-Type".into(), content_type));
    }
    for (name, value) in &user_headers {
        append_header(headers, name, value)?;
    }
    if !is_h2 && !headers.contains_key(hyper::header::HOST) {
        append_header(headers, "Host", &host_header(request.url))?;
    }
    for (name, value) in [
        ("User-Agent", USER_AGENT),
        ("Accept", "*/*"),
        ("Accept-Encoding", ACCEPT_ENCODING),
    ] {
        if !headers.contains_key(name) {
            append_header(headers, name, value)?;
        }
    }
    let expects_length = matches!(request.method.as_str(), "POST" | "PUT" | "PATCH");
    if expects_length
        && body.is_end_stream()
        && !headers.contains_key(hyper::header::CONTENT_LENGTH)
    {
        headers.insert(hyper::header::CONTENT_LENGTH, HeaderValue::from_static("0"));
    }
    builder
        .body(body)
        .map_err(|error| SendError::InvalidUrl(error.to_string()))
}

/// Lets bad headers fail before any network I/O.
pub(crate) fn validate_headers(headers: &[(String, String)]) -> Result<(), SendError> {
    let mut scratch = HeaderMap::new();
    headers
        .iter()
        .try_for_each(|(name, value)| append_header(&mut scratch, name, value))
}

fn append_header(headers: &mut HeaderMap, name: &str, value: &str) -> Result<(), SendError> {
    let name = HeaderName::from_bytes(name.trim().as_bytes())
        .map_err(|_| SendError::Other(format!("invalid header name {name:?}")))?;
    let value = HeaderValue::from_str(value)
        .map_err(|_| SendError::Other(format!("invalid value for header {name}")))?;
    headers.append(name, value);
    Ok(())
}

pub(crate) fn host_header(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

async fn read_response(
    shared: &std::sync::Arc<Shared>,
    key: PoolKey,
    sender: Sender,
    response: hyper::Response<Incoming>,
    request: &HopRequest<'_>,
    phases: ConnectionPhases,
    ttfb: std::time::Duration,
) -> Result<HopResponse, SendError> {
    let head_received_at = Instant::now();
    let (head, mut incoming) = response.into_parts();
    let status = head.status;
    let reason = head
        .extensions
        .get::<hyper::ext::ReasonPhrase>()
        .and_then(|phrase| std::str::from_utf8(phrase.as_bytes()).ok())
        .or_else(|| status.canonical_reason())
        .unwrap_or_default()
        .to_string();
    let http_version = version_label(head.version);
    let headers = collect_headers(&head.headers);
    let head_bytes = approximate_head_bytes(http_version, status.as_u16(), &reason, &headers);

    let expected_length = head
        .headers
        .get(hyper::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok());
    let mut wire_body = WireBody::new(request.max_wire_bytes, expected_length);
    while let Some(frame) = incoming.frame().await {
        let frame = frame
            .map_err(|error| SendError::Other(format!("reading body: {}", describe(&error))))?;
        let Ok(chunk) = frame.into_data() else {
            continue;
        };
        if !wire_body.push(&chunk) {
            break;
        }
    }
    let download = head_received_at.elapsed();
    let (wire_body, wire_truncated) = wire_body.finish();

    let connection_reusable = !wire_truncated && keeps_alive(&head.headers, head.version);
    match sender {
        Sender::Http1(_) if connection_reusable => shared.pool.checkin(key, sender),
        _ => {}
    }
    Ok(HopResponse {
        status: status.as_u16(),
        reason,
        http_version,
        headers,
        head_bytes,
        wire_body,
        wire_truncated,
        timing: HopTiming {
            connection: phases,
            ttfb,
            download,
        },
    })
}

/// Returns false when the cap was hit (the chunk is cut to fit).
pub(crate) fn append_capped(buffer: &mut Vec<u8>, chunk: &Bytes, cap: u64) -> bool {
    let room = cap.saturating_sub(buffer.len() as u64) as usize;
    if chunk.len() > room {
        buffer.extend_from_slice(&chunk[..room]);
        return false;
    }
    buffer.extend_from_slice(chunk);
    true
}

fn keeps_alive(headers: &HeaderMap, version: Version) -> bool {
    let connection = headers
        .get_all(hyper::header::CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(|token| token.trim().to_ascii_lowercase())
        .collect::<Vec<_>>();
    if connection.iter().any(|token| token == "close") {
        return false;
    }
    version != Version::HTTP_10 || connection.iter().any(|token| token == "keep-alive")
}

fn version_label(version: Version) -> &'static str {
    match version {
        Version::HTTP_09 => "HTTP/0.9",
        Version::HTTP_10 => "HTTP/1.0",
        Version::HTTP_2 => "HTTP/2",
        Version::HTTP_3 => "HTTP/3",
        _ => "HTTP/1.1",
    }
}

fn collect_headers(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect()
}

pub(crate) fn approximate_head_bytes(
    version: &str,
    status: u16,
    reason: &str,
    headers: &[(String, String)],
) -> u64 {
    let status_line = format!("{version} {status} {reason}\r\n").len();
    let header_lines: usize = headers
        .iter()
        .map(|(name, value)| name.len() + 2 + value.len() + 2)
        .sum();
    (status_line + header_lines + 2) as u64
}

/// Walks the source chain because hyper's top-level messages ("error sending request") hide
/// the cause users need.
pub(crate) fn describe(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_uses_default_ports_and_unbracketed_ipv6() {
        let target = target_of(&Url::parse("https://example.com/x").unwrap()).unwrap();
        assert_eq!(
            target,
            Target {
                https: true,
                host: "example.com".into(),
                port: 443
            }
        );
        let target = target_of(&Url::parse("http://[::1]:8080/").unwrap()).unwrap();
        assert_eq!(
            target,
            Target {
                https: false,
                host: "::1".into(),
                port: 8080
            }
        );
    }

    #[test]
    fn unsupported_scheme_is_invalid_url() {
        let error = target_of(&Url::parse("ftp://example.com/").unwrap())
            .err()
            .unwrap();
        assert!(matches!(error, SendError::InvalidUrl(_)));
    }

    #[test]
    fn host_header_omits_default_port_only() {
        assert_eq!(
            host_header(&Url::parse("http://a.test/").unwrap()),
            "a.test"
        );
        assert_eq!(
            host_header(&Url::parse("http://a.test:81/").unwrap()),
            "a.test:81"
        );
        assert_eq!(
            host_header(&Url::parse("http://[::1]:81/").unwrap()),
            "[::1]:81"
        );
    }

    #[test]
    fn append_capped_cuts_at_the_cap() {
        let mut buffer = Vec::new();
        assert!(append_capped(&mut buffer, &Bytes::from_static(b"abc"), 5));
        assert!(!append_capped(&mut buffer, &Bytes::from_static(b"defg"), 5));
        assert_eq!(buffer, b"abcde");
    }

    #[test]
    fn keep_alive_rules() {
        let mut headers = HeaderMap::new();
        assert!(keeps_alive(&headers, Version::HTTP_11));
        assert!(!keeps_alive(&headers, Version::HTTP_10));
        headers.insert("connection", HeaderValue::from_static("keep-alive"));
        assert!(keeps_alive(&headers, Version::HTTP_10));
        headers.insert("connection", HeaderValue::from_static("Close"));
        assert!(!keeps_alive(&headers, Version::HTTP_11));
    }

    #[test]
    fn head_bytes_counts_status_line_headers_and_blank_line() {
        let headers = vec![("a".to_string(), "b".to_string())];
        assert_eq!(
            approximate_head_bytes("HTTP/1.1", 200, "OK", &headers),
            17 + 6 + 2
        );
    }

    #[test]
    fn validate_headers_accepts_good_pairs_and_names_the_bad_one() {
        validate_headers(&[
            ("Accept".into(), "application/json".into()),
            ("X-Multi".into(), "a".into()),
            ("X-Multi".into(), "b".into()),
        ])
        .unwrap();
        let error = validate_headers(&[("bad header".into(), "v".into())])
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("bad header"), "{error}");
        let error = validate_headers(&[("X-Ok".into(), "line\nbreak".into())])
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("X-Ok") || error.contains("x-ok"), "{error}");
    }

    #[test]
    fn append_capped_handles_empty_caps_and_exact_fits() {
        let mut buffer = Vec::new();
        assert!(!append_capped(&mut buffer, &Bytes::from_static(b"ab"), 0));
        assert!(buffer.is_empty());
        assert!(append_capped(&mut buffer, &Bytes::from_static(b"ab"), 2));
        assert_eq!(buffer, b"ab");
        assert!(!append_capped(&mut buffer, &Bytes::from_static(b"c"), 2));
        assert_eq!(buffer, b"ab", "a full cap ignores the rest");
    }

    #[test]
    fn describe_walks_the_whole_source_chain() {
        #[derive(Debug)]
        struct Layer(&'static str, Option<Box<Layer>>);
        impl std::fmt::Display for Layer {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.0)
            }
        }
        impl std::error::Error for Layer {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                self.1
                    .as_deref()
                    .map(|layer| layer as &dyn std::error::Error)
            }
        }
        let error = Layer(
            "outer",
            Some(Box::new(Layer(
                "middle",
                Some(Box::new(Layer("root", None))),
            ))),
        );
        assert_eq!(describe(&error), "outer: middle: root");
    }
}
