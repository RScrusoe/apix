mod common;

use apix_core::{Body, Method, Part, PartValue, Request};
use apix_http::{Engine, SendError};
use common::{Reply, TestServer, send};

struct ParsedPart {
    disposition: String,
    content_type: Option<String>,
    data: Vec<u8>,
}

fn parse_multipart(content_type: &str, body: &[u8]) -> Vec<ParsedPart> {
    let boundary = content_type
        .split("boundary=")
        .nth(1)
        .expect("boundary in content-type");
    let delimiter = format!("--{boundary}").into_bytes();
    let mut parts = Vec::new();
    let mut rest = body;
    assert!(
        rest.starts_with(&delimiter),
        "body must open with the boundary"
    );
    rest = &rest[delimiter.len()..];
    loop {
        if rest.starts_with(b"--\r\n") {
            assert_eq!(rest, b"--\r\n", "nothing after the closing boundary");
            return parts;
        }
        assert!(rest.starts_with(b"\r\n"));
        rest = &rest[2..];
        let head_end = find(rest, b"\r\n\r\n").expect("part head");
        let head = String::from_utf8(rest[..head_end].to_vec()).unwrap();
        rest = &rest[head_end + 4..];
        let mut marker = b"\r\n".to_vec();
        marker.extend_from_slice(&delimiter);
        let data_end = find(rest, &marker).expect("part end");
        let mut disposition = String::new();
        let mut part_type = None;
        for line in head.split("\r\n") {
            if let Some(value) = line.strip_prefix("Content-Disposition: ") {
                disposition = value.to_string();
            } else if let Some(value) = line.strip_prefix("Content-Type: ") {
                part_type = Some(value.to_string());
            }
        }
        parts.push(ParsedPart {
            disposition,
            content_type: part_type,
            data: rest[..data_end].to_vec(),
        });
        rest = &rest[data_end + marker.len()..];
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn post(url: String, body: Body) -> Request {
    Request {
        method: Method::Post,
        url,
        body,
        ..Request::default()
    }
}

#[test]
fn multipart_text_and_file_parts_are_received_correctly() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("report.json");
    std::fs::write(&file, b"{\"k\":\"v\"}").unwrap();
    let plain = directory.path().join("blob");
    std::fs::write(&plain, [0u8, 1, 2, 255, 13, 10, 13, 10]).unwrap();
    let server = TestServer::http(|_| Reply::ok(""));
    let parts = vec![
        Part {
            name: "title".into(),
            value: PartValue::Text("Hello \"world\"".into()),
            enabled: true,
        },
        Part {
            name: "off".into(),
            value: PartValue::Text("x".into()),
            enabled: false,
        },
        Part {
            name: "doc".into(),
            value: PartValue::File {
                path: file,
                filename: None,
                content_type: None,
            },
            enabled: true,
        },
        Part {
            name: "raw".into(),
            value: PartValue::File {
                path: plain,
                filename: Some("renamed \"x\".bin".into()),
                content_type: Some("application/x-custom".into()),
            },
            enabled: true,
        },
    ];
    send(
        &Engine::new(),
        post(server.url("/up"), Body::Multipart(parts)),
    )
    .unwrap();

    let seen = server.last();
    let content_type = seen.header("content-type").unwrap();
    assert!(content_type.starts_with("multipart/form-data; boundary="));
    assert_eq!(
        seen.header("content-length").unwrap(),
        seen.body.len().to_string()
    );
    let parsed = parse_multipart(content_type, &seen.body);
    assert_eq!(parsed.len(), 3);
    assert_eq!(parsed[0].disposition, "form-data; name=\"title\"");
    assert_eq!(parsed[0].data, b"Hello \"world\"");
    assert_eq!(parsed[0].content_type, None);
    assert_eq!(
        parsed[1].disposition,
        "form-data; name=\"doc\"; filename=\"report.json\""
    );
    assert_eq!(parsed[1].content_type.as_deref(), Some("application/json"));
    assert_eq!(parsed[1].data, b"{\"k\":\"v\"}");
    assert_eq!(
        parsed[2].disposition,
        "form-data; name=\"raw\"; filename=\"renamed %22x%22.bin\""
    );
    assert_eq!(
        parsed[2].content_type.as_deref(),
        Some("application/x-custom")
    );
    assert_eq!(parsed[2].data, [0u8, 1, 2, 255, 13, 10, 13, 10]);
}

#[test]
fn user_content_type_on_multipart_is_replaced_by_one_with_the_boundary() {
    let server = TestServer::http(|_| Reply::ok(""));
    let mut request = post(
        server.url("/"),
        Body::Multipart(vec![Part {
            name: "a".into(),
            value: PartValue::Text("1".into()),
            enabled: true,
        }]),
    );
    request.headers.push(apix_core::KeyValue::new(
        "Content-Type",
        "multipart/form-data",
    ));
    send(&Engine::new(), request).unwrap();
    assert!(
        server
            .last()
            .header("content-type")
            .unwrap()
            .contains("boundary=")
    );
}

#[test]
fn large_multipart_file_streams_intact() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("big.bin");
    let data: Vec<u8> = (0..3_000_000u32).map(|n| (n % 251) as u8).collect();
    std::fs::write(&path, &data).unwrap();
    let server = TestServer::http(|_| Reply::ok(""));
    let part = Part {
        name: "f".into(),
        value: PartValue::File {
            path,
            filename: None,
            content_type: None,
        },
        enabled: true,
    };
    send(
        &Engine::new(),
        post(server.url("/"), Body::Multipart(vec![part])),
    )
    .unwrap();
    let seen = server.last();
    let parsed = parse_multipart(seen.header("content-type").unwrap(), &seen.body);
    assert_eq!(parsed[0].data, data);
}

#[test]
fn binary_file_is_streamed_with_exact_length_and_content_type() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("payload.bin");
    let data: Vec<u8> = (0..500_000u32).map(|n| (n % 253) as u8).collect();
    std::fs::write(&path, &data).unwrap();
    let server = TestServer::http(|_| Reply::ok(""));
    send(
        &Engine::new(),
        post(
            server.url("/bin"),
            Body::Binary {
                path,
                content_type: Some("image/png".into()),
            },
        ),
    )
    .unwrap();
    let seen = server.last();
    assert_eq!(seen.body, data);
    assert_eq!(seen.header("content-length"), Some("500000"));
    assert_eq!(seen.header("content-type"), Some("image/png"));
}

#[test]
fn binary_without_content_type_defaults_to_octet_stream() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("p");
    std::fs::write(&path, b"x").unwrap();
    let server = TestServer::http(|_| Reply::ok(""));
    send(
        &Engine::new(),
        post(
            server.url("/"),
            Body::Binary {
                path,
                content_type: None,
            },
        ),
    )
    .unwrap();
    assert_eq!(
        server.last().header("content-type"),
        Some("application/octet-stream")
    );
}

#[test]
fn missing_files_fail_before_anything_is_sent() {
    let server = TestServer::http(|_| Reply::ok(""));
    let engine = Engine::new();
    let missing = std::path::PathBuf::from("/definitely/not/here.bin");
    let bodies = [
        Body::Binary {
            path: missing.clone(),
            content_type: None,
        },
        Body::Multipart(vec![Part {
            name: "f".into(),
            value: PartValue::File {
                path: missing,
                filename: None,
                content_type: None,
            },
            enabled: true,
        }]),
    ];
    for body in bodies {
        let error = send(&engine, post(server.url("/"), body)).unwrap_err();
        assert!(
            matches!(error, SendError::File { ref path, .. } if path.ends_with("here.bin")),
            "{error:?}"
        );
    }
    assert!(server.recorded().is_empty());
}

#[test]
fn directories_are_not_valid_upload_files() {
    let directory = tempfile::tempdir().unwrap();
    let body = Body::Binary {
        path: directory.path().to_path_buf(),
        content_type: None,
    };
    let error = send(&Engine::new(), post("http://127.0.0.1:1/".into(), body)).unwrap_err();
    assert!(matches!(error, SendError::File { .. }), "{error:?}");
}
