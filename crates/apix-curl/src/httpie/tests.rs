use crate::parse::parse;
use apix_core::{Auth, Body, KeyValue, Method, PartValue, Request};

use super::*;

fn req(command: &str) -> Request {
    parse(command)
        .unwrap_or_else(|error| panic!("{command}: {error}"))
        .request
}

#[test]
fn detects_httpie_executable_and_wrappers() {
    assert!(looks_like_httpie("http https://example.com"));
    assert!(looks_like_httpie("https GET example.com"));
    assert!(looks_like_httpie("```sh\n$ http GET example.com\n```"));
    assert!(!looks_like_httpie("http"));
    assert!(!looks_like_httpie("httping example.com"));
    assert!(!looks_like_httpie("curl example.com"));
}

#[test]
fn imports_implicit_and_explicit_methods() {
    assert_eq!(req("http example.com").method, Method::Get);
    assert_eq!(req("http POST example.com").method, Method::Post);
    assert_eq!(
        req("https DELETE https://example.com/a").method,
        Method::Delete
    );
    let implicit_post = req("http example.com name=apix");
    assert_eq!(implicit_post.method, Method::Post);
    assert_eq!(
        implicit_post.body,
        Body::Raw {
            text: r#"{"name":"apix"}"#.into(),
            content_type: "application/json".into()
        }
    );
}

#[test]
fn imports_headers_text_and_json_fields() {
    let request = req(
        r#"http PUT https://example.com X-Trace:abc Content-Type:application/json title=hello count:=42 active:=true"#,
    );
    assert_eq!(request.method, Method::Put);
    assert_eq!(
        request.headers,
        [
            KeyValue::new("X-Trace", "abc"),
            KeyValue::new("Content-Type", "application/json")
        ]
    );
    assert_eq!(
        request.body,
        Body::Raw {
            text: r#"{"active":true,"count":42,"title":"hello"}"#.into(),
            content_type: "application/json".into()
        }
    );
}

#[test]
fn single_letter_header_is_not_parsed_as_method_and_url() {
    let request = req("http example.com X:trace");
    assert_eq!(request.method, Method::Get);
    assert_eq!(request.url, "example.com");
    assert_eq!(request.headers, [KeyValue::new("X", "trace")]);
}

#[test]
fn imports_urlencoded_and_file_form_fields() {
    assert_eq!(
        req("http --form POST example.com name=apix empty=").body,
        Body::Form(vec![
            KeyValue::new("name", "apix"),
            KeyValue::new("empty", "")
        ])
    );
    assert_eq!(
        req("http --form POST example.com note=hi upload=@/tmp/a.bin").body,
        Body::Multipart(vec![
            apix_core::Part {
                name: "note".into(),
                value: PartValue::Text("hi".into()),
                enabled: true,
            },
            apix_core::Part {
                name: "upload".into(),
                value: PartValue::File {
                    path: "/tmp/a.bin".into(),
                    filename: None,
                    content_type: None,
                },
                enabled: true,
            },
        ])
    );
}

#[test]
fn imports_basic_and_bearer_auth() {
    assert_eq!(
        req("http --auth user:pass example.com").auth,
        Auth::Basic {
            username: "user".into(),
            password: "pass".into(),
        }
    );
    assert_eq!(
        req("http --auth-type=bearer --auth token example.com").auth,
        Auth::Bearer {
            token: "token".into()
        }
    );
}

#[test]
fn reports_malformed_or_unsupported_input() {
    assert_eq!(parse("http POST"), Err(ParseError::MissingUrl));
    assert_eq!(
        parse("http --auth"),
        Err(ParseError::MissingOptionValue("--auth".into()))
    );
    assert!(matches!(
        parse("http example.com value:=not-json"),
        Err(ParseError::InvalidHttpieInput(_))
    ));
    let parsed = parse("http --digest example.com").unwrap();
    assert_eq!(parsed.request, Request::get("example.com"));
    assert_eq!(parsed.notes.len(), 1);
}
