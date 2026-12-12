mod common;

use apix_core::{ApiKeyLocation, Auth, Body, KeyValue, Method, Request};
use apix_http::{Engine, SendError, SendOptions};
use common::{Reply, TestServer, get, send};

#[test]
fn get_returns_status_reason_headers_body_and_version() {
    let server = TestServer::http(|_| Reply::ok("hello").header("X-Thing", "42"));
    let response = get(&Engine::new(), &server.url("/greet?x=1")).unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.reason, "OK");
    assert_eq!(response.http_version, "HTTP/1.1");
    assert_eq!(response.body, b"hello");
    assert_eq!(response.header("x-thing"), Some("42"));
    assert!(!response.body_truncated);
    let seen = server.last();
    assert_eq!(
        (seen.method.as_str(), seen.target.as_str()),
        ("GET", "/greet?x=1")
    );
    assert_eq!(
        seen.header("host"),
        Some(format!("127.0.0.1:{}", server.addr.port()).as_str())
    );
}

#[test]
fn error_statuses_are_responses_not_errors() {
    let server = TestServer::http(|_| Reply::status(404).header("Content-Length", "0"));
    let response = get(&Engine::new(), &server.url("/missing")).unwrap();
    assert_eq!(
        (response.status, response.reason.as_str()),
        (404, "Not Found")
    );
}

#[test]
fn size_accounting_for_identity_bodies() {
    let server = TestServer::http(|_| Reply::ok("12345"));
    let response = get(&Engine::new(), &server.url("/")).unwrap();
    assert_eq!(response.size.body_wire, 5);
    assert_eq!(response.size.body_decoded, 5);
    assert!(
        response.size.headers > 20,
        "head size was {}",
        response.size.headers
    );
}

#[test]
fn raw_post_body_and_content_type_arrive_intact() {
    let server = TestServer::http(|_| Reply::ok("ok"));
    let request = Request {
        method: Method::Post,
        url: server.url("/items"),
        body: Body::Raw {
            text: "{\"a\":1}".into(),
            content_type: "application/json".into(),
        },
        ..Request::default()
    };
    send(&Engine::new(), request).unwrap();
    let seen = server.last();
    assert_eq!(seen.method, "POST");
    assert_eq!(seen.body, b"{\"a\":1}");
    assert_eq!(seen.header("content-type"), Some("application/json"));
    assert_eq!(seen.header("content-length"), Some("7"));
}

#[test]
fn user_headers_override_defaults_and_defaults_fill_gaps() {
    let server = TestServer::http(|_| Reply::ok(""));
    let request = Request {
        headers: vec![
            KeyValue::new("User-Agent", "custom/1"),
            KeyValue::new("X-Trace", "abc"),
            KeyValue {
                enabled: false,
                ..KeyValue::new("X-Off", "1")
            },
        ],
        url: server.url("/"),
        ..Request::default()
    };
    send(&Engine::new(), request).unwrap();
    let seen = server.last();
    assert_eq!(seen.header("user-agent"), Some("custom/1"));
    assert_eq!(seen.header("x-trace"), Some("abc"));
    assert_eq!(seen.header("x-off"), None);
    assert_eq!(seen.header("accept"), Some("*/*"));
    assert_eq!(
        seen.header("accept-encoding"),
        Some("gzip, deflate, br, zstd")
    );
}

#[test]
fn default_user_agent_names_apix() {
    let server = TestServer::http(|_| Reply::ok(""));
    get(&Engine::new(), &server.url("/")).unwrap();
    assert!(
        server
            .last()
            .header("user-agent")
            .unwrap()
            .starts_with("apix/")
    );
}

#[test]
fn auth_variants_reach_the_server() {
    let server = TestServer::http(|_| Reply::ok(""));
    let engine = Engine::new();
    let cases = [
        (
            Auth::Bearer {
                token: "tok".into(),
            },
            "/bearer",
        ),
        (
            Auth::Basic {
                username: "u".into(),
                password: "p".into(),
            },
            "/basic",
        ),
        (
            Auth::ApiKey {
                name: "X-Key".into(),
                value: "k1".into(),
                location: ApiKeyLocation::Header,
            },
            "/key-header",
        ),
        (
            Auth::ApiKey {
                name: "key".into(),
                value: "a b".into(),
                location: ApiKeyLocation::Query,
            },
            "/key-query",
        ),
    ];
    for (auth, path) in cases {
        send(
            &engine,
            Request {
                url: server.url(path),
                auth,
                ..Request::default()
            },
        )
        .unwrap();
    }
    let seen = server.recorded();
    assert_eq!(seen[0].header("authorization"), Some("Bearer tok"));
    assert_eq!(seen[1].header("authorization"), Some("Basic dTpw"));
    assert_eq!(seen[2].header("x-key"), Some("k1"));
    assert_eq!(seen[3].target, "/key-query?key=a%20b");
}

#[test]
fn form_bodies_are_urlencoded_with_default_content_type() {
    let server = TestServer::http(|_| Reply::ok(""));
    let request = Request {
        method: Method::Post,
        url: server.url("/form"),
        body: Body::Form(vec![
            KeyValue::new("name", "Ada Lovelace"),
            KeyValue::new("q", "a&b=c"),
            KeyValue {
                enabled: false,
                ..KeyValue::new("skip", "me")
            },
        ]),
        ..Request::default()
    };
    send(&Engine::new(), request).unwrap();
    let seen = server.last();
    assert_eq!(
        seen.header("content-type"),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(
        String::from_utf8(seen.body).unwrap(),
        "name=Ada+Lovelace&q=a%26b%3Dc"
    );
}

#[test]
fn bodyless_post_declares_zero_length() {
    let server = TestServer::http(|_| Reply::ok(""));
    let request = Request {
        method: Method::Post,
        url: server.url("/"),
        ..Request::default()
    };
    send(&Engine::new(), request).unwrap();
    assert_eq!(server.last().header("content-length"), Some("0"));
}

#[test]
fn head_and_custom_methods_are_sent_verbatim() {
    let server = TestServer::http(|_| Reply::status(200).header("Content-Length", "10"));
    let engine = Engine::new();
    let head = send(
        &engine,
        Request {
            method: Method::Head,
            url: server.url("/"),
            ..Request::default()
        },
    )
    .unwrap();
    assert!(head.body.is_empty());
    send(
        &engine,
        Request {
            method: Method::Other("PURGE".into()),
            url: server.url("/"),
            ..Request::default()
        },
    )
    .ok();
    assert_eq!(server.recorded()[0].method, "HEAD");
    assert_eq!(server.recorded()[1].method, "PURGE");
}

#[test]
fn malformed_urls_are_invalid_url_errors() {
    let engine = Engine::new();
    for url in ["not a url", "", "ftp://example.com/x", "http://"] {
        let error = get(&engine, url).unwrap_err();
        assert!(
            matches!(error, SendError::InvalidUrl(_)),
            "{url:?} gave {error:?}"
        );
    }
}

#[test]
fn invalid_header_names_are_reported() {
    let request = Request {
        url: "http://127.0.0.1:1/".into(),
        headers: vec![KeyValue::new("bad name", "x")],
        ..Request::default()
    };
    assert!(matches!(
        send(&Engine::new(), request),
        Err(SendError::Other(_))
    ));
}

#[test]
fn query_string_is_preserved_exactly() {
    let server = TestServer::http(|_| Reply::ok(""));
    get(&Engine::new(), &server.url("/p?a=1&a=2&b=%20x#frag")).unwrap();
    assert_eq!(server.last().target, "/p?a=1&a=2&b=%20x");
}

#[test]
fn options_default_matches_documented_contract() {
    let options = SendOptions::default();
    assert!(options.follow_redirects && !options.insecure);
}
