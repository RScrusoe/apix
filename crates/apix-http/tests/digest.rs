mod common;

use apix_core::{Auth, Request};
use apix_http::Engine;
use common::{Reply, TestServer, send};

const CHALLENGE: &str = r#"Digest realm="testrealm@host.com", qop="auth,auth-int", nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093", opaque="5ccc069c403ebaf9f0171e9517f40e41""#;

fn digest_auth() -> Auth {
    Auth::Digest {
        username: "Mufasa".into(),
        password: "Circle Of Life".into(),
    }
}

#[test]
fn digest_auth_resends_once_with_the_challenge_response() {
    let server = TestServer::http(|seen| match seen.header("authorization") {
        Some(value) if value.starts_with("Digest ") => Reply::ok("welcome"),
        _ => Reply::status(401).header("WWW-Authenticate", CHALLENGE),
    });
    let request = Request {
        auth: digest_auth(),
        ..Request::get(server.url("/dir/index.html?x=1"))
    };
    let response = send(&Engine::new(), request).unwrap();
    assert_eq!(
        (response.status, response.body.as_slice()),
        (200, b"welcome".as_slice())
    );

    let recorded = server.recorded();
    assert_eq!(recorded.len(), 2);
    assert!(recorded[0].header("authorization").is_none());
    let authorization = recorded[1].header("authorization").unwrap();
    assert!(
        authorization.contains(r#"username="Mufasa""#),
        "{authorization}"
    );
    assert!(
        authorization.contains(r#"uri="/dir/index.html?x=1""#),
        "{authorization}"
    );
    assert!(authorization.contains("qop=auth"), "{authorization}");
    assert!(authorization.contains("response=\""), "{authorization}");
}

#[test]
fn digest_auth_retries_only_once() {
    let server = TestServer::http(|_| Reply::status(401).header("WWW-Authenticate", CHALLENGE));
    let request = Request {
        auth: digest_auth(),
        ..Request::get(server.url("/"))
    };
    let response = send(&Engine::new(), request).unwrap();
    assert_eq!(response.status, 401);
    assert_eq!(server.recorded().len(), 2);
}

#[test]
fn a_401_without_a_digest_challenge_does_not_retry() {
    let server =
        TestServer::http(|_| Reply::status(401).header("WWW-Authenticate", "Basic realm=\"x\""));
    let request = Request {
        auth: digest_auth(),
        ..Request::get(server.url("/"))
    };
    send(&Engine::new(), request).unwrap();
    assert_eq!(server.recorded().len(), 1);
}

#[test]
fn a_401_does_not_retry_other_auth_kinds() {
    let server = TestServer::http(|_| Reply::status(401).header("WWW-Authenticate", CHALLENGE));
    let request = Request {
        auth: Auth::Bearer { token: "t".into() },
        ..Request::get(server.url("/"))
    };
    send(&Engine::new(), request).unwrap();
    assert_eq!(server.recorded().len(), 1);
}
