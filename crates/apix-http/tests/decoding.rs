mod common;

use std::io::Write;

use apix_core::Request;
use apix_http::{Engine, SendOptions};
use common::{Reply, TestServer, get, send_with};
use flate2::Compression;
use flate2::write::{GzEncoder, ZlibEncoder};

fn sample() -> Vec<u8> {
    b"the quick brown fox jumps over the lazy dog. ".repeat(400)
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn brotli_bytes(data: &[u8]) -> Vec<u8> {
    let mut output = Vec::new();
    let mut writer = brotli::CompressorWriter::new(&mut output, 4096, 5, 22);
    writer.write_all(data).unwrap();
    drop(writer);
    output
}

fn zstd(data: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(data, ruzstd::encoding::CompressionLevel::Fastest)
}

fn serve_encoded(encoding: &'static str, wire: Vec<u8>) -> TestServer {
    TestServer::http(move |_| Reply::ok(wire.clone()).header("Content-Encoding", encoding))
}

#[test]
fn every_supported_encoding_is_decoded_with_size_accounting() {
    let original = sample();
    let cases: [(&'static str, Vec<u8>); 4] = [
        ("gzip", gzip(&original)),
        ("deflate", zlib(&original)),
        ("br", brotli_bytes(&original)),
        ("zstd", zstd(&original)),
    ];
    let engine = Engine::new();
    for (encoding, wire) in cases {
        let wire_length = wire.len() as u64;
        let server = serve_encoded(encoding, wire);
        let response = get(&engine, &server.url("/")).unwrap();
        assert_eq!(response.body, original, "{encoding}");
        assert_eq!(response.size.body_wire, wire_length, "{encoding}");
        assert_eq!(
            response.size.body_decoded,
            original.len() as u64,
            "{encoding}"
        );
        assert!(
            response.size.body_wire < response.size.body_decoded,
            "{encoding}"
        );
        assert_eq!(response.header("content-encoding"), Some(encoding));
        assert!(!response.body_truncated);
    }
}

#[test]
fn server_sees_all_four_encodings_advertised() {
    let server = TestServer::http(|_| Reply::ok(""));
    get(&Engine::new(), &server.url("/")).unwrap();
    let advertised = server.last().header("accept-encoding").unwrap().to_string();
    for encoding in ["gzip", "deflate", "br", "zstd"] {
        assert!(advertised.contains(encoding));
    }
}

#[test]
fn stacked_encodings_decode_in_reverse_order() {
    let original = sample();
    let wire = brotli_bytes(&gzip(&original));
    let server = serve_encoded("gzip, br", wire);
    assert_eq!(
        get(&Engine::new(), &server.url("/")).unwrap().body,
        original
    );
}

#[test]
fn decoded_cap_stops_compression_bombs_and_flags_truncation() {
    let bomb = gzip(&vec![b'a'; 5_000_000]);
    assert!(bomb.len() < 100_000);
    let server = serve_encoded("gzip", bomb);
    let options = SendOptions {
        max_body_bytes: 10_000,
        ..SendOptions::default()
    };
    let response = send_with(&Engine::new(), Request::get(server.url("/")), options).unwrap();
    assert_eq!(response.body.len(), 10_000);
    assert!(response.body_truncated);
    assert_eq!(response.size.body_decoded, 10_000);
}

#[test]
fn identity_bodies_are_truncated_at_the_cap() {
    let server = TestServer::http(|_| Reply::ok(vec![b'x'; 50_000]));
    let options = SendOptions {
        max_body_bytes: 1_234,
        ..SendOptions::default()
    };
    let response = send_with(&Engine::new(), Request::get(server.url("/")), options).unwrap();
    assert_eq!(response.body.len(), 1_234);
    assert!(response.body_truncated);
    assert_eq!(response.size.body_wire, 1_234);
}

#[test]
fn body_exactly_at_the_cap_is_not_truncated() {
    let server = TestServer::http(|_| Reply::ok(vec![b'x'; 1_000]));
    let options = SendOptions {
        max_body_bytes: 1_000,
        ..SendOptions::default()
    };
    let response = send_with(&Engine::new(), Request::get(server.url("/")), options).unwrap();
    assert_eq!(response.body.len(), 1_000);
    assert!(!response.body_truncated);
}

#[test]
fn truncated_connection_is_not_reused_but_next_request_works() {
    let server = TestServer::http(|_| Reply::ok(vec![b'x'; 50_000]));
    let engine = Engine::new();
    let options = SendOptions {
        max_body_bytes: 10,
        ..SendOptions::default()
    };
    send_with(&engine, Request::get(server.url("/")), options).unwrap();
    let response = get(&engine, &server.url("/")).unwrap();
    assert_eq!(response.body.len(), 50_000);
}

#[test]
fn unknown_encodings_are_left_undecoded() {
    let server = serve_encoded("compress", b"opaque".to_vec());
    let response = get(&Engine::new(), &server.url("/")).unwrap();
    assert_eq!(response.body, b"opaque");
}

#[test]
fn corrupt_encoded_bodies_fall_back_to_the_raw_bytes() {
    let server = serve_encoded("gzip", b"definitely not gzip".to_vec());
    let response = get(&Engine::new(), &server.url("/")).unwrap();
    assert_eq!(response.body, b"definitely not gzip");
    assert_eq!(response.size.body_decoded, response.size.body_wire);
}
