mod common;

use apix_core::{Body, Method, Request};
use apix_http::{Engine, SendError, SendOptions};
use common::{Reply, TestServer, get, send, send_with};

fn insecure() -> SendOptions {
    SendOptions {
        insecure: true,
        ..SendOptions::default()
    }
}

#[test]
fn insecure_succeeds_against_a_self_signed_certificate_with_all_phases_timed() {
    let server = TestServer::https(&["http/1.1"], |_| Reply::ok("secure"));
    let response = send_with(
        &Engine::new(),
        Request::get(server.https_url("/")),
        insecure(),
    )
    .unwrap();
    assert_eq!(response.body, b"secure");
    assert_eq!(response.http_version, "HTTP/1.1");
    let timing = response.timing;
    assert!(timing.dns.is_some() && timing.connect.is_some() && timing.tls.is_some());
}

#[test]
fn verification_failure_is_a_tls_error() {
    let server = TestServer::https(&["http/1.1"], |_| Reply::ok("secure"));
    let error = send(&Engine::new(), Request::get(server.https_url("/"))).unwrap_err();
    assert!(matches!(error, SendError::Tls(_)), "{error:?}");
    assert!(server.recorded().is_empty());
}

#[test]
fn http2_is_negotiated_via_alpn_and_the_connection_is_shared() {
    let server = TestServer::https(&["h2", "http/1.1"], |_| Reply::ok("h2 says hi"));
    let engine = Engine::new();
    let first = send_with(&engine, Request::get(server.https_url("/a")), insecure()).unwrap();
    assert_eq!(first.http_version, "HTTP/2");
    assert_eq!(first.body, b"h2 says hi");
    assert_eq!(first.reason, "OK");
    assert_eq!(server.last().version, "HTTP/2.0");

    let second = send_with(&engine, Request::get(server.https_url("/b")), insecure()).unwrap();
    let timing = second.timing;
    assert_eq!((timing.dns, timing.connect, timing.tls), (None, None, None));
    assert_eq!(server.connections(), 1);
}

#[test]
fn http2_post_bodies_and_headers_arrive() {
    let server = TestServer::https(&["h2"], |_| Reply::ok(""));
    let request = Request {
        method: Method::Post,
        url: server.https_url("/p"),
        body: Body::Raw {
            text: "over h2".into(),
            content_type: "text/plain".into(),
        },
        headers: vec![apix_core::KeyValue::new("X-Via", "test")],
        ..Request::default()
    };
    send_with(&Engine::new(), request, insecure()).unwrap();
    let seen = server.last();
    assert_eq!(seen.body, b"over h2");
    assert_eq!(seen.header("x-via"), Some("test"));
    assert_eq!(seen.header("content-type"), Some("text/plain"));
}

#[test]
fn http1_keep_alive_over_tls_skips_the_handshake_the_second_time() {
    let server = TestServer::https(&["http/1.1"], |_| Reply::ok("x"));
    let engine = Engine::new();
    send_with(&engine, Request::get(server.https_url("/")), insecure()).unwrap();
    let second = send_with(&engine, Request::get(server.https_url("/")), insecure()).unwrap();
    assert_eq!(second.timing.tls, None);
    assert_eq!(server.connections(), 1);
}

#[test]
fn insecure_and_verified_connections_are_never_mixed() {
    let server = TestServer::https(&["http/1.1"], |_| Reply::ok("x"));
    let engine = Engine::new();
    send_with(&engine, Request::get(server.https_url("/")), insecure()).unwrap();
    let error = send(&engine, Request::get(server.https_url("/"))).unwrap_err();
    assert!(
        matches!(error, SendError::Tls(_)),
        "a verified request must not reuse the insecure pool entry: {error:?}"
    );
}

#[test]
fn ip_literal_https_targets_work_with_insecure() {
    let server = TestServer::https(&["http/1.1"], |_| Reply::ok("ip"));
    let url = format!("https://127.0.0.1:{}/", server.addr.port());
    let response = send_with(&Engine::new(), Request::get(url), insecure()).unwrap();
    assert_eq!(response.body, b"ip");
    assert_eq!(response.timing.dns, None);
}

#[test]
fn https_to_a_plain_http_server_fails_as_tls() {
    let server = TestServer::http(|_| Reply::ok(""));
    let url = format!("https://127.0.0.1:{}/", server.addr.port());
    let error = get(&Engine::new(), &url).unwrap_err();
    assert!(matches!(error, SendError::Tls(_)), "{error:?}");
}
