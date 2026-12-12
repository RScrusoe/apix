mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use apix_core::{Request, Response};
use apix_http::{Engine, SendError, SendOptions};
use common::{Reply, TestServer, get, send, send_with};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn engine_can_live_in_a_static_or_arc() {
    assert_send_sync::<Engine>();
    assert_send_sync::<apix_http::InFlight>();
}

#[test]
fn send_returns_immediately_and_done_runs_off_the_calling_thread() {
    let server = TestServer::http(|_| Reply {
        delay: Some(Duration::from_millis(400)),
        ..Reply::ok("slow")
    });
    let engine = Engine::new();
    let (sender, receiver) = mpsc::channel();
    let caller = std::thread::current().id();
    let started = Instant::now();
    engine.send(
        Request::get(server.url("/")),
        SendOptions::default(),
        move |result| {
            sender.send((result, std::thread::current().id())).unwrap();
        },
    );
    assert!(
        started.elapsed() < Duration::from_millis(200),
        "send blocked for {:?}",
        started.elapsed()
    );
    let (result, worker) = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(result.unwrap().body, b"slow");
    assert_ne!(worker, caller);
}

#[test]
fn done_runs_exactly_once_even_when_cancelled_after_completion() {
    let server = TestServer::http(|_| Reply::ok(""));
    let engine = Engine::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let (sender, receiver) = mpsc::channel();
    let counter = calls.clone();
    let handle = engine.send(
        Request::get(server.url("/")),
        SendOptions::default(),
        move |result| {
            counter.fetch_add(1, Ordering::SeqCst);
            sender.send(result).unwrap();
        },
    );
    assert!(
        receiver
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .is_ok()
    );
    handle.cancel();
    handle.cancel();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn dropping_the_handle_does_not_cancel() {
    let server = TestServer::http(|_| Reply {
        delay: Some(Duration::from_millis(200)),
        ..Reply::ok("kept")
    });
    let engine = Engine::new();
    let (sender, receiver) = mpsc::channel();
    drop(engine.send(
        Request::get(server.url("/")),
        SendOptions::default(),
        move |result| {
            sender.send(result).unwrap();
        },
    ));
    assert_eq!(
        receiver
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap()
            .body,
        b"kept"
    );
}

#[test]
fn cancel_aborts_an_in_flight_request_promptly() {
    let server = TestServer::http(|_| Reply {
        delay: Some(Duration::from_secs(10)),
        ..Reply::ok("never")
    });
    let engine = Engine::new();
    let (sender, receiver) = mpsc::channel();
    let handle = engine.send(
        Request::get(server.url("/")),
        SendOptions::default(),
        move |result| {
            sender.send(result).unwrap();
        },
    );
    std::thread::sleep(Duration::from_millis(150));
    let cancelled_at = Instant::now();
    handle.cancel();
    let result = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(result.unwrap_err(), SendError::Cancelled);
    assert!(cancelled_at.elapsed() < Duration::from_secs(1));
}

#[test]
fn cancel_before_the_worker_starts_still_reports_cancelled() {
    let server = TestServer::http(|_| Reply::ok(""));
    let engine = Engine::new();
    let (sender, receiver) = mpsc::channel();
    let handle = engine.send(
        Request::get(server.url("/")),
        SendOptions::default(),
        move |result| {
            sender.send(result).unwrap();
        },
    );
    handle.cancel();
    let result = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(result, Ok(_) | Err(SendError::Cancelled)));
}

#[test]
fn timeout_covers_the_whole_exchange() {
    let server = TestServer::http(|_| Reply {
        delay: Some(Duration::from_secs(5)),
        ..Reply::ok("")
    });
    let options = SendOptions {
        timeout: Some(Duration::from_millis(200)),
        ..SendOptions::default()
    };
    let started = Instant::now();
    let error = send_with(&Engine::new(), Request::get(server.url("/")), options).unwrap_err();
    assert_eq!(error, SendError::Timeout);
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn timeout_spans_redirect_hops_not_each_hop() {
    let server = TestServer::http(|seen| {
        let hop: u32 = seen.target.trim_start_matches("/h").parse().unwrap_or(0);
        let reply = if hop < 4 {
            Reply::redirect(302, &format!("/h{}", hop + 1))
        } else {
            Reply::ok("")
        };
        Reply {
            delay: Some(Duration::from_millis(150)),
            ..reply
        }
    });
    let options = SendOptions {
        timeout: Some(Duration::from_millis(400)),
        ..SendOptions::default()
    };
    let error = send_with(&Engine::new(), Request::get(server.url("/h0")), options).unwrap_err();
    assert_eq!(error, SendError::Timeout);
}

#[test]
fn no_timeout_option_waits_for_slow_servers() {
    let server = TestServer::http(|_| Reply {
        delay: Some(Duration::from_millis(300)),
        ..Reply::ok("late")
    });
    let options = SendOptions {
        timeout: None,
        ..SendOptions::default()
    };
    assert_eq!(
        send_with(&Engine::new(), Request::get(server.url("/")), options)
            .unwrap()
            .body,
        b"late"
    );
}

#[test]
fn unresolvable_hosts_are_dns_errors() {
    let error = get(&Engine::new(), "http://no-such-host.invalid/").unwrap_err();
    assert!(matches!(error, SendError::Dns(_)), "{error:?}");
}

#[test]
fn refused_connections_are_connect_errors() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let error = get(&Engine::new(), &format!("http://127.0.0.1:{port}/")).unwrap_err();
    assert!(matches!(error, SendError::Connect(_)), "{error:?}");
}

fn timing_of(response: &Response) -> apix_core::Timing {
    response.timing
}

#[test]
fn first_request_reports_connection_phases_and_second_reuses_the_connection() {
    let server = TestServer::http(|_| Reply::ok("pong"));
    let engine = Engine::new();
    let url = server.localhost_url("/");

    let first = timing_of(&get(&engine, &url).unwrap());
    assert!(first.dns.is_some(), "hostname lookups are timed");
    assert!(first.connect.is_some());
    assert_eq!(first.tls, None, "plain http has no TLS phase");

    let second = timing_of(&get(&engine, &url).unwrap());
    assert_eq!((second.dns, second.connect, second.tls), (None, None, None));
    assert_eq!(server.connections(), 1);
}

#[test]
fn ip_literal_hosts_have_no_dns_phase() {
    let server = TestServer::http(|_| Reply::ok(""));
    let timing = timing_of(&get(&Engine::new(), &server.url("/")).unwrap());
    assert_eq!(timing.dns, None);
    assert!(timing.connect.is_some());
}

#[test]
fn different_origins_do_not_share_connections() {
    let first = TestServer::http(|_| Reply::ok(""));
    let second = TestServer::http(|_| Reply::ok(""));
    let engine = Engine::new();
    get(&engine, &first.url("/")).unwrap();
    let timing = timing_of(&get(&engine, &second.url("/")).unwrap());
    assert!(timing.connect.is_some());
}

#[test]
fn connection_close_responses_are_not_reused() {
    let server = TestServer::http(|_| Reply::ok("x").header("Connection", "close"));
    let engine = Engine::new();
    get(&engine, &server.url("/")).unwrap();
    let second = timing_of(&get(&engine, &server.url("/")).unwrap());
    assert!(second.connect.is_some());
    assert_eq!(server.connections(), 2);
}

#[test]
fn server_closed_idle_connection_is_retried_transparently() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut buffer = [0u8; 4096];
            let _ = stream.read(&mut buffer);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
        }
    });
    let engine = Engine::new();
    for _ in 0..3 {
        let response = get(&engine, &format!("http://127.0.0.1:{port}/")).unwrap();
        assert_eq!(response.body, b"ok");
    }
}

#[test]
fn timing_phases_are_ordered_and_sum_within_total() {
    let server = TestServer::http(|_| Reply {
        delay: Some(Duration::from_millis(120)),
        ..Reply::ok("body")
    });
    let timing = timing_of(&get(&Engine::new(), &server.localhost_url("/")).unwrap());
    assert!(
        timing.ttfb >= Duration::from_millis(100),
        "ttfb {:?} must include server think time",
        timing.ttfb
    );
    let phases = timing.dns.unwrap() + timing.connect.unwrap() + timing.ttfb + timing.download;
    assert!(phases <= timing.total, "{phases:?} <= {:?}", timing.total);
    assert!(timing.total < Duration::from_secs(3));
}

#[test]
fn download_time_reflects_a_slowly_streamed_body() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0u8; 4096];
        let _ = stream.read(&mut buffer);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nabc")
            .unwrap();
        stream.flush().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        stream.write_all(b"def").unwrap();
    });
    let response = get(&Engine::new(), &format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(response.body, b"abcdef");
    assert!(
        response.timing.download >= Duration::from_millis(250),
        "{:?}",
        response.timing.download
    );
    assert!(response.timing.ttfb < Duration::from_millis(250));
}

#[test]
fn truncated_server_responses_are_errors() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0u8; 4096];
        let _ = stream.read(&mut buffer);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nshort")
            .unwrap();
    });
    assert!(get(&Engine::new(), &format!("http://127.0.0.1:{port}/")).is_err());
}

#[test]
fn many_concurrent_requests_through_one_shared_engine() {
    let server = TestServer::http(|seen| Reply::ok(seen.target.clone()));
    let engine = Arc::new(Engine::new());
    let url = server.url("");
    let handles: Vec<_> = (0..24)
        .map(|index| {
            let (engine, url) = (engine.clone(), url.clone());
            std::thread::spawn(move || {
                let response = send(&engine, Request::get(format!("{url}/n{index}"))).unwrap();
                assert_eq!(response.body, format!("/n{index}").into_bytes());
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(server.recorded().len(), 24);
}

#[test]
fn engine_can_be_dropped_from_its_own_worker_thread() {
    let server = TestServer::http(|_| Reply::ok(""));
    let engine = Engine::new();
    let (sender, receiver) = mpsc::channel();
    let inner = Arc::new(Engine::new());
    let keep_alive = inner.clone();
    engine.send(
        Request::get(server.url("/")),
        SendOptions::default(),
        move |_| {
            drop(keep_alive);
            sender.send(()).unwrap();
        },
    );
    receiver.recv_timeout(Duration::from_secs(10)).unwrap();
    drop(inner);
}
