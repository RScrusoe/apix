use apix_core::{ApiKeyLocation, Auth, Body, KeyValue, Method, Part, PartValue, Request};

use super::*;
use crate::parse;

fn round_trip(request: &Request) -> Request {
    let command = to_curl(request);
    parse(&command)
        .unwrap_or_else(|error| panic!("{command}\n{error}"))
        .request
}

fn assert_round_trips(request: Request) {
    assert_eq!(round_trip(&request), request, "{}", to_curl(&request));
}

fn with(url: &str, method: Method, body: Body) -> Request {
    Request {
        url: url.into(),
        method,
        body,
        ..Request::default()
    }
}

#[test]
fn simple_get_is_one_line() {
    assert_eq!(
        to_curl(&Request::get("https://x.io/a?b=1")),
        "curl 'https://x.io/a?b=1'"
    );
}

#[test]
fn continuation_layout_for_headers_and_body() {
    let request = Request {
        url: "https://x.io".into(),
        method: Method::Post,
        headers: vec![KeyValue::new("Accept", "*/*")],
        body: Body::Raw {
            text: "{}".into(),
            content_type: "application/json".into(),
        },
        ..Request::default()
    };
    assert_eq!(
        to_curl(&request),
        "curl 'https://x.io' \\\n  -H 'Accept: */*' \\\n  -H 'Content-Type: application/json' \\\n  --data-raw '{}'"
    );
}

#[test]
fn single_quotes_use_posix_escaping() {
    let request = Request {
        headers: vec![KeyValue::new("X-Name", "it's")],
        ..Request::get("https://x.io/?q=it's")
    };
    let command = to_curl(&request);
    assert_eq!(
        command,
        "curl 'https://x.io/?q=it'\\''s' \\\n  -H 'X-Name: it'\\''s'"
    );
    assert_round_trips(request);
}

#[test]
fn method_flags() {
    assert_eq!(to_curl(&with("u", Method::Head, Body::None)), "curl -I 'u'");
    assert_eq!(
        to_curl(&with("u", Method::Delete, Body::None)),
        "curl -X DELETE 'u'"
    );
    assert_eq!(
        to_curl(&with("u", Method::Other("PURGE".into()), Body::None)),
        "curl -X PURGE 'u'"
    );
    assert_eq!(
        to_curl(&with("u", Method::Post, Body::None)),
        "curl -X POST 'u'"
    );
    let get_with_body = with(
        "u",
        Method::Get,
        Body::Raw {
            text: "x".into(),
            content_type: "text/plain".into(),
        },
    );
    assert!(to_curl(&get_with_body).starts_with("curl -X GET 'u'"));
}

#[test]
fn basic_auth_uses_user_flag_and_bearer_a_header() {
    let basic = Request {
        auth: Auth::Basic {
            username: "me".into(),
            password: "p'w".into(),
        },
        ..Request::get("u")
    };
    assert_eq!(to_curl(&basic), "curl 'u' \\\n  -u 'me:p'\\''w'");
    let bearer = Request {
        auth: Auth::Bearer { token: "t".into() },
        ..Request::get("u")
    };
    assert_eq!(
        to_curl(&bearer),
        "curl 'u' \\\n  -H 'Authorization: Bearer t'"
    );
}

#[test]
fn user_authorization_header_wins_over_basic_flag() {
    let request = Request {
        headers: vec![KeyValue::new("Authorization", "Custom z")],
        auth: Auth::Basic {
            username: "a".into(),
            password: "b".into(),
        },
        ..Request::get("u")
    };
    assert_eq!(
        to_curl(&request),
        "curl 'u' \\\n  -H 'Authorization: Custom z'"
    );
}

#[test]
fn disabled_rows_are_not_exported() {
    let request = Request {
        headers: vec![KeyValue {
            enabled: false,
            ..KeyValue::new("X-Off", "1")
        }],
        body: Body::Form(vec![
            KeyValue {
                enabled: false,
                ..KeyValue::new("a", "1")
            },
            KeyValue::new("b", "2"),
        ]),
        method: Method::Post,
        ..Request::get("u")
    };
    assert_eq!(to_curl(&request), "curl 'u' \\\n  -d 'b=2'");
}

#[test]
fn api_key_query_is_folded_into_the_url_and_header_key_into_a_header() {
    let query = Request {
        auth: Auth::ApiKey {
            name: "k".into(),
            value: "v w".into(),
            location: ApiKeyLocation::Query,
        },
        ..Request::get("https://x.io/p")
    };
    assert_eq!(to_curl(&query), "curl 'https://x.io/p?k=v%20w'");
    let header = Request {
        auth: Auth::ApiKey {
            name: "X-Key".into(),
            value: "v".into(),
            location: ApiKeyLocation::Header,
        },
        ..Request::get("u")
    };
    assert_eq!(to_curl(&header), "curl 'u' \\\n  -H 'X-Key: v'");
}

#[test]
fn form_body_omits_the_implicit_content_type_and_encodes_rows() {
    let request = with(
        "u",
        Method::Post,
        Body::Form(vec![
            KeyValue::new("a b", "c&d"),
            KeyValue::new("e", "{{v}}"),
        ]),
    );
    assert_eq!(
        to_curl(&request),
        "curl 'u' \\\n  -d 'a%20b=c%26d' \\\n  -d 'e={{v}}'"
    );
}

#[test]
fn binary_body_exports_data_binary_with_octet_stream_header() {
    let request = with(
        "u",
        Method::Post,
        Body::Binary {
            path: "/tmp/a b.bin".into(),
            content_type: None,
        },
    );
    assert_eq!(
        to_curl(&request),
        "curl 'u' \\\n  -H 'Content-Type: application/octet-stream' \\\n  --data-binary '@/tmp/a b.bin'"
    );
}

#[test]
fn raw_body_without_content_type_removes_curls_default() {
    let request = with(
        "u",
        Method::Post,
        Body::Raw {
            text: "a=b".into(),
            content_type: String::new(),
        },
    );
    assert_eq!(
        to_curl(&request),
        "curl 'u' \\\n  -H 'Content-Type:' \\\n  --data-raw 'a=b'"
    );
}

#[test]
fn empty_header_value_uses_semicolon_form() {
    let request = Request {
        headers: vec![KeyValue::new("X-Empty", "")],
        ..Request::get("u")
    };
    assert_eq!(to_curl(&request), "curl 'u' \\\n  -H 'X-Empty;'");
}

#[test]
fn round_trip_representative_requests() {
    let json = Body::Raw {
        text: "{\n  \"a\": \"it's {{x}}\"\n}".into(),
        content_type: "application/json".into(),
    };
    let multipart = Body::Multipart(vec![
        Part {
            name: "title".into(),
            value: PartValue::Text("hello world".into()),
            enabled: true,
        },
        Part {
            name: "tricky".into(),
            value: PartValue::Text("@not-a-file;type=x".into()),
            enabled: true,
        },
        Part {
            name: "file".into(),
            value: PartValue::File {
                path: "/tmp/a;b.png".into(),
                filename: Some("a.png".into()),
                content_type: Some("image/png".into()),
            },
            enabled: true,
        },
        Part {
            name: "plain".into(),
            value: PartValue::File {
                path: "rel/p.txt".into(),
                filename: None,
                content_type: None,
            },
            enabled: true,
        },
    ]);
    let requests = vec![
        Request::get("https://x.io"),
        Request::get("{{base}}/v1/{{id}}?a=1&b=two"),
        with("u", Method::Head, Body::None),
        with("u", Method::Put, Body::None),
        with("u", Method::Delete, Body::None),
        with("u", Method::Other("PURGE".into()), Body::None),
        with("u", Method::Post, json.clone()),
        with("u", Method::Patch, json),
        with(
            "u",
            Method::Post,
            Body::Form(vec![
                KeyValue::new("a b", "c+d&e=f"),
                KeyValue::new("é", "{{v}}"),
                KeyValue::new("k", ""),
            ]),
        ),
        with("u", Method::Post, multipart),
        with(
            "u",
            Method::Post,
            Body::Binary {
                path: "/tmp/a.bin".into(),
                content_type: Some("image/png".into()),
            },
        ),
        with(
            "u",
            Method::Post,
            Body::Binary {
                path: "/tmp/a.bin".into(),
                content_type: None,
            },
        ),
        with(
            "u",
            Method::Post,
            Body::Raw {
                text: "plain text".into(),
                content_type: "text/plain".into(),
            },
        ),
        with(
            "u",
            Method::Post,
            Body::Raw {
                text: "a=b".into(),
                content_type: String::new(),
            },
        ),
        with(
            "u",
            Method::Post,
            Body::Raw {
                text: String::new(),
                content_type: "application/json".into(),
            },
        ),
        with(
            "u",
            Method::Get,
            Body::Raw {
                text: "x".into(),
                content_type: "text/plain".into(),
            },
        ),
        Request {
            headers: vec![
                KeyValue::new("Accept", "application/json"),
                KeyValue::new("X-Quote", "it's \"q\""),
                KeyValue::new("X-Empty", ""),
                KeyValue::new("X-Same", "1"),
                KeyValue::new("X-Same", "2"),
            ],
            ..Request::get("u")
        },
        Request {
            auth: Auth::Bearer {
                token: "tok.en".into(),
            },
            ..Request::get("u")
        },
        Request {
            auth: Auth::Basic {
                username: "me".into(),
                password: "pa:ss".into(),
            },
            ..Request::get("u")
        },
        Request {
            auth: Auth::Basic {
                username: "me".into(),
                password: String::new(),
            },
            ..Request::get("u")
        },
        Request {
            auth: Auth::Bearer { token: "t".into() },
            headers: vec![KeyValue::new("Cookie", "a=1; b=2")],
            method: Method::Post,
            body: Body::Raw {
                text: "{}".into(),
                content_type: "application/json; charset=utf-8".into(),
            },
            ..Request::get("https://x.io/a")
        },
    ];
    for request in requests {
        assert_round_trips(request);
    }
}

#[test]
fn documented_lossy_cases_are_stable_after_one_pass() {
    let named = Request {
        name: "My request".into(),
        ..Request::get("u")
    };
    assert_eq!(round_trip(&named).name, "");

    let query_key = Request {
        auth: Auth::ApiKey {
            name: "k".into(),
            value: "v".into(),
            location: ApiKeyLocation::Query,
        },
        ..Request::get("https://x.io")
    };
    assert_eq!(round_trip(&query_key), Request::get("https://x.io?k=v"));

    let pairs_as_raw = with(
        "u",
        Method::Post,
        Body::Raw {
            text: "a=1&b=2".into(),
            content_type: URLENCODED.into(),
        },
    );
    let normalised = round_trip(&pairs_as_raw);
    assert_eq!(
        normalised.body,
        Body::Form(vec![KeyValue::new("a", "1"), KeyValue::new("b", "2")])
    );
    assert_eq!(round_trip(&normalised), normalised);

    let octet = with(
        "u",
        Method::Post,
        Body::Binary {
            path: "f".into(),
            content_type: Some("application/octet-stream".into()),
        },
    );
    assert_eq!(
        round_trip(&octet).body,
        Body::Binary {
            path: "f".into(),
            content_type: None
        }
    );
}

#[test]
fn exported_command_is_recognised_by_the_paste_check() {
    assert!(crate::looks_like_curl(&to_curl(&Request::get(
        "https://x.io"
    ))));
}
