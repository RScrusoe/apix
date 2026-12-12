mod common;

use apix_core::{Auth, Body, KeyValue, Method, Request};
use apix_http::{Engine, SendError, SendOptions};
use common::{Reply, TestServer, send, send_with};

fn post_with_auth(url: String) -> Request {
    Request {
        method: Method::Post,
        url,
        auth: Auth::Bearer {
            token: "secret".into(),
        },
        body: Body::Raw {
            text: "payload".into(),
            content_type: "text/plain".into(),
        },
        ..Request::default()
    }
}

#[test]
fn redirect_chain_is_followed_to_the_final_response() {
    let server = TestServer::http(|seen| match seen.target.as_str() {
        "/a" => Reply::redirect(301, "/b"),
        "/b" => Reply::redirect(302, "c"),
        "/c" => Reply::redirect(307, "/d?x=1"),
        _ => Reply::ok("done"),
    });
    let response = send(&Engine::new(), Request::get(server.url("/a"))).unwrap();
    assert_eq!(
        (response.status, response.body.as_slice()),
        (200, b"done".as_slice())
    );
    let targets: Vec<_> = server
        .recorded()
        .into_iter()
        .map(|seen| seen.target)
        .collect();
    assert_eq!(targets, ["/a", "/b", "/c", "/d?x=1"]);
}

#[test]
fn disabled_following_returns_the_redirect_itself() {
    let server = TestServer::http(|_| Reply::redirect(302, "/elsewhere"));
    let options = SendOptions {
        follow_redirects: false,
        ..SendOptions::default()
    };
    let response = send_with(&Engine::new(), Request::get(server.url("/")), options).unwrap();
    assert_eq!(response.status, 302);
    assert_eq!(response.header("location"), Some("/elsewhere"));
    assert_eq!(server.recorded().len(), 1);
}

fn chain_server(length: u32) -> TestServer {
    TestServer::http(move |seen| {
        let hop: u32 = seen.target.trim_start_matches("/hop/").parse().unwrap_or(0);
        if hop < length {
            Reply::redirect(302, &format!("/hop/{}", hop + 1))
        } else {
            Reply::ok("end")
        }
    })
}

#[test]
fn ten_redirects_are_allowed() {
    let server = chain_server(10);
    assert_eq!(
        send(&Engine::new(), Request::get(server.url("/hop/0")))
            .unwrap()
            .body,
        b"end"
    );
}

#[test]
fn eleven_redirects_fail() {
    let server = chain_server(11);
    let error = send(&Engine::new(), Request::get(server.url("/hop/0"))).unwrap_err();
    assert!(matches!(error, SendError::Other(ref message) if message.contains("redirects")));
}

#[test]
fn redirect_loop_terminates_with_an_error() {
    let server = TestServer::http(|_| Reply::redirect(302, "/"));
    assert!(send(&Engine::new(), Request::get(server.url("/"))).is_err());
}

#[test]
fn post_becomes_get_without_body_on_301_302_303() {
    for status in [301, 302, 303] {
        let server = TestServer::http(move |seen| match seen.target.as_str() {
            "/start" => Reply::redirect(status, "/landed"),
            _ => Reply::ok("ok"),
        });
        send(&Engine::new(), post_with_auth(server.url("/start"))).unwrap();
        let landed = server.last();
        assert_eq!(landed.method, "GET", "{status}");
        assert!(landed.body.is_empty(), "{status}");
        assert_eq!(landed.header("content-type"), None, "{status}");
        assert_eq!(
            landed.header("authorization"),
            Some("Bearer secret"),
            "same origin keeps auth"
        );
    }
}

#[test]
fn put_survives_301_but_not_303() {
    let server = TestServer::http(|seen| match seen.target.as_str() {
        "/301" => Reply::redirect(301, "/end"),
        "/303" => Reply::redirect(303, "/end"),
        _ => Reply::ok(""),
    });
    let engine = Engine::new();
    for (path, expected) in [("/301", "PUT"), ("/303", "GET")] {
        let request = Request {
            method: Method::Put,
            url: server.url(path),
            ..Request::default()
        };
        send(&engine, request).unwrap();
        assert_eq!(server.last().method, expected, "{path}");
    }
}

#[test]
fn temporary_and_permanent_redirects_replay_method_and_body() {
    for status in [307, 308] {
        let server = TestServer::http(move |seen| match seen.target.as_str() {
            "/start" => Reply::redirect(status, "/landed"),
            _ => Reply::ok("ok"),
        });
        send(&Engine::new(), post_with_auth(server.url("/start"))).unwrap();
        let landed = server.last();
        assert_eq!(landed.method, "POST", "{status}");
        assert_eq!(landed.body, b"payload", "{status}");
        assert_eq!(
            landed.header("content-type"),
            Some("text/plain"),
            "{status}"
        );
    }
}

#[test]
fn authorization_is_stripped_on_cross_origin_hops_only() {
    let destination = TestServer::http(|_| Reply::ok("far"));
    let target = destination.url("/far");
    let origin = TestServer::http(move |seen| match seen.target.as_str() {
        "/cross" => Reply::redirect(302, &target),
        "/same" => Reply::redirect(302, "/same-end"),
        _ => Reply::ok("near"),
    });
    let engine = Engine::new();
    let build = |path: &str| Request {
        url: origin.url(path),
        auth: Auth::Bearer {
            token: "secret".into(),
        },
        headers: vec![KeyValue::new("X-Keep", "yes")],
        ..Request::default()
    };

    assert_eq!(send(&engine, build("/cross")).unwrap().body, b"far");
    let far = destination.last();
    assert_eq!(far.header("authorization"), None);
    assert_eq!(far.header("x-keep"), Some("yes"));
    assert_eq!(
        origin.recorded()[0].header("authorization"),
        Some("Bearer secret")
    );

    send(&engine, build("/same")).unwrap();
    assert_eq!(origin.last().header("authorization"), Some("Bearer secret"));
}

#[test]
fn host_header_follows_the_redirect_target() {
    let destination = TestServer::http(|_| Reply::ok(""));
    let target = destination.url("/");
    let origin = TestServer::http(move |_| Reply::redirect(302, &target));
    send(&Engine::new(), Request::get(origin.url("/"))).unwrap();
    assert_eq!(
        destination.last().header("host"),
        Some(format!("127.0.0.1:{}", destination.addr.port()).as_str())
    );
}

#[test]
fn redirect_without_location_is_returned_as_is() {
    let server = TestServer::http(|_| Reply::status(302).header("Content-Length", "0"));
    assert_eq!(
        send(&Engine::new(), Request::get(server.url("/")))
            .unwrap()
            .status,
        302
    );
}

#[test]
fn timing_covers_every_hop() {
    let server = TestServer::http(|seen| match seen.target.as_str() {
        "/a" => Reply::redirect(302, "/b"),
        _ => Reply::ok("x"),
    });
    let response = send(&Engine::new(), Request::get(server.url("/a"))).unwrap();
    let timing = response.timing;
    assert!(timing.ttfb + timing.download <= timing.total);
}
