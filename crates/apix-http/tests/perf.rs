//! Endpoint latency benchmarks against an in-process server, so numbers are comparable
//! between checkouts. Run with:
//! `cargo test -p apix-http --release --test perf -- --ignored --nocapture`

mod common;

use std::time::{Duration, Instant};

use apix_http::Engine;
use common::{Reply, TestServer, get};

const SEQUENTIAL: usize = 300;
const WARMUP: usize = 20;
const LARGE_BODY_BYTES: usize = 1024 * 1024;

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    let index = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[index]
}

fn report(label: &str, samples: &mut [Duration]) {
    samples.sort();
    let total: Duration = samples.iter().sum();
    println!(
        "perf http {label} n={} mean={:.3}ms p50={:.3}ms p95={:.3}ms max={:.3}ms",
        samples.len(),
        total.as_secs_f64() * 1000.0 / samples.len() as f64,
        percentile(samples, 0.50).as_secs_f64() * 1000.0,
        percentile(samples, 0.95).as_secs_f64() * 1000.0,
        percentile(samples, 0.99).as_secs_f64() * 1000.0,
    );
}

fn sample(engine: &Engine, url: &str, runs: usize) -> Vec<Duration> {
    for _ in 0..WARMUP {
        get(engine, url).unwrap();
    }
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        let started = Instant::now();
        let response = get(engine, url).unwrap();
        samples.push(started.elapsed());
        assert_eq!(response.status, 200);
    }
    samples
}

#[test]
#[ignore = "perf: run with `cargo test -p apix-http --release --test perf -- --ignored --nocapture`"]
fn sequential_small_get_latency() {
    let server = TestServer::http(|_| Reply::ok("hello"));
    let engine = Engine::new();
    let mut samples = sample(&engine, &server.url("/greet?x=1"), SEQUENTIAL);
    report("get-small", &mut samples);
}

#[test]
#[ignore = "perf: run with `cargo test -p apix-http --release --test perf -- --ignored --nocapture`"]
fn one_megabyte_get() {
    let server = TestServer::http(|_| Reply::ok(vec![b'x'; LARGE_BODY_BYTES]));
    let engine = Engine::new();
    let mut samples = sample(&engine, &server.url("/large"), SEQUENTIAL);
    report("get-1mb", &mut samples);
}
