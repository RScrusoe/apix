use std::path::PathBuf;

use apix_core::{Auth, Body, KeyValue, Method, PartValue, Request};

use super::*;

fn req(command: &str) -> Request {
    parse(command)
        .unwrap_or_else(|error| panic!("{command}: {error}"))
        .request
}

fn notes(command: &str) -> Vec<String> {
    parse(command).unwrap().notes
}

fn header_pairs(request: &Request) -> Vec<(&str, &str)> {
    request
        .headers
        .iter()
        .map(|h| (h.name.as_str(), h.value.as_str()))
        .collect()
}

fn raw(text: &str, content_type: &str) -> Body {
    Body::Raw {
        text: text.into(),
        content_type: content_type.into(),
    }
}

fn form(rows: &[(&str, &str)]) -> Body {
    Body::Form(rows.iter().map(|(k, v)| KeyValue::new(*k, *v)).collect())
}

#[test]
fn bare_url_is_a_get() {
    let request = req("curl https://x.io/a?b=1");
    assert_eq!(request, Request::get("https://x.io/a?b=1"));
}

#[test]
fn errors() {
    assert_eq!(parse("wget x"), Err(ParseError::NotCurl));
    assert_eq!(parse(""), Err(ParseError::NotCurl));
    assert_eq!(parse("curl -s"), Err(ParseError::MissingUrl));
    assert_eq!(parse("curl 'x"), Err(ParseError::UnterminatedQuote('\'')));
    assert_eq!(
        parse("curl x -H"),
        Err(ParseError::MissingOptionValue("--header".into()))
    );
    assert_eq!(ParseError::NotCurl.to_string(), "not a curl command");
}

#[test]
fn looks_like_curl_checks_first_word() {
    assert!(looks_like_curl("curl https://x"));
    assert!(looks_like_curl("  $ curl -s x"));
    assert!(looks_like_curl("```sh\ncurl x\n```"));
    assert!(looks_like_curl("/usr/bin/curl x"));
    assert!(looks_like_curl("curl.exe x"));
    assert!(looks_like_curl("CURL x"));
    assert!(!looks_like_curl("curl"));
    assert!(!looks_like_curl("curling https://x"));
    assert!(!looks_like_curl("https://x.io"));
    assert!(!looks_like_curl(""));
}

#[test]
fn request_flag_forms() {
    for command in [
        "curl -X PUT x",
        "curl -XPUT x",
        "curl --request PUT x",
        "curl --request=PUT x",
        "curl x -X put",
    ] {
        assert_eq!(req(command).method, Method::Put, "{command}");
    }
    assert_eq!(req("curl -X PURGE x").method, Method::Other("PURGE".into()));
}

#[test]
fn url_flag_and_positional_and_extras() {
    assert_eq!(req("curl --url https://a x").url, "https://a");
    let parsed = parse("curl https://a https://b").unwrap();
    assert_eq!(parsed.request.url, "https://a");
    assert_eq!(parsed.notes.len(), 1);
}

#[test]
fn template_variables_are_kept_verbatim() {
    let request = req(
        r#"curl -X POST '{{base}}/users/{{id}}' -H 'X-Key: {{key}}' -d '{"n":"{{name}}"}' -H 'Content-Type: application/json'"#,
    );
    assert_eq!(request.url, "{{base}}/users/{{id}}");
    assert_eq!(header_pairs(&request), [("X-Key", "{{key}}")]);
    assert_eq!(request.body, raw(r#"{"n":"{{name}}"}"#, "application/json"));
}

#[test]
fn headers_forms_and_edge_cases() {
    let request = req(
        "curl x -H 'A: 1' -H'B:2' --header 'C:   3' --header='D: 4' -H 'E;' -H 'F: has: colon'",
    );
    assert_eq!(
        header_pairs(&request),
        [
            ("A", "1"),
            ("B", "2"),
            ("C", "3"),
            ("D", "4"),
            ("E", ""),
            ("F", "has: colon")
        ]
    );
}

#[test]
fn malformed_and_removal_headers_are_noted() {
    let parsed = parse("curl x -H 'nocolon' -H ': v' -H 'Accept:'").unwrap();
    assert!(parsed.request.headers.is_empty());
    assert_eq!(parsed.notes.len(), 3);
}

#[test]
fn data_makes_a_post_unless_method_given() {
    assert_eq!(req("curl x -d a=1").method, Method::Post);
    assert_eq!(req("curl x -d a=1 -X PUT").method, Method::Put);
    assert_eq!(req("curl x -X GET -d a=1").method, Method::Get);
}

#[test]
fn every_data_flag_name_is_accepted() {
    for flag in [
        "-d",
        "--data",
        "--data-raw",
        "--data-ascii",
        "--data-binary",
    ] {
        let request = req(&format!("curl x {flag} a=1"));
        assert_eq!(request.body, form(&[("a", "1")]), "{flag}");
    }
}

#[test]
fn multiple_data_flags_join_with_ampersand() {
    assert_eq!(
        req("curl x -d a=1 -d b=2 --data c=3").body,
        form(&[("a", "1"), ("b", "2"), ("c", "3")])
    );
}

#[test]
fn urlencoded_data_decodes_into_form_rows() {
    assert_eq!(
        req("curl x -d 'name=John+Doe&q=a%26b&empty='").body,
        form(&[("name", "John Doe"), ("q", "a&b"), ("empty", "")])
    );
}

#[test]
fn data_without_pairs_stays_raw_with_form_content_type() {
    assert_eq!(
        req("curl x -d 'hello world'").body,
        raw("hello world", URLENCODED)
    );
    assert_eq!(
        req(r#"curl x -d '{"a":"b=c"}'"#).body,
        raw(r#"{"a":"b=c"}"#, URLENCODED)
    );
    assert_eq!(
        req("curl x -d 'a=1&&b=2'").body,
        raw("a=1&&b=2", URLENCODED)
    );
    assert_eq!(req("curl x -d ''").body, raw("", URLENCODED));
}

#[test]
fn content_type_header_drives_raw_body() {
    let request = req(r#"curl x -H 'content-type: application/json; charset=utf-8' -d '{"a":1}'"#);
    assert_eq!(
        request.body,
        raw(r#"{"a":1}"#, "application/json; charset=utf-8")
    );
    assert!(request.headers.is_empty());
}

#[test]
fn form_content_type_header_still_parses_pairs() {
    let request = req("curl x -H 'Content-Type: application/x-www-form-urlencoded' -d a=1");
    assert_eq!(request.body, form(&[("a", "1")]));
    assert!(request.headers.is_empty());
}

#[test]
fn removed_content_type_gives_empty_raw_type() {
    assert_eq!(req("curl x -H 'Content-Type:' -d a=1").body, raw("a=1", ""));
    assert_eq!(
        req("curl x -H 'Content-Type: a/b' -H 'Content-Type:' -d x").body,
        raw("x", "")
    );
    assert_eq!(
        req("curl x -H 'Content-Type:' -H 'Content-Type: a/b' -d x").body,
        raw("x", "a/b")
    );
}

#[test]
fn content_type_without_body_stays_a_header() {
    let request = req("curl x -H 'Content-Type: application/json'");
    assert_eq!(
        header_pairs(&request),
        [("Content-Type", "application/json")]
    );
    assert_eq!(request.body, Body::None);
}

#[test]
fn data_raw_does_not_read_files() {
    assert_eq!(
        req("curl x --data-raw '@not-a-file'").body,
        raw("@not-a-file", URLENCODED)
    );
}

#[test]
fn data_file_is_noted_and_dropped_but_still_posts() {
    let parsed = parse("curl x -d @payload.json").unwrap();
    assert_eq!(parsed.request.method, Method::Post);
    assert_eq!(parsed.request.body, Body::None);
    assert!(parsed.notes[0].contains("payload.json"));
}

#[test]
fn data_binary_file_alone_is_a_binary_body() {
    let request = req("curl x --data-binary @/tmp/a.bin -H 'Content-Type: image/png'");
    assert_eq!(request.method, Method::Post);
    assert_eq!(
        request.body,
        Body::Binary {
            path: PathBuf::from("/tmp/a.bin"),
            content_type: Some("image/png".into())
        }
    );
    assert!(request.headers.is_empty());
}

#[test]
fn binary_body_without_type_and_with_octet_stream_has_none() {
    for command in [
        "curl x --data-binary @f",
        "curl x --data-binary @f -H 'Content-Type: application/octet-stream'",
    ] {
        assert_eq!(
            req(command).body,
            Body::Binary {
                path: "f".into(),
                content_type: None
            }
        );
    }
}

#[test]
fn data_binary_file_with_other_data_is_noted() {
    let parsed = parse("curl x -d a=1 --data-binary @f").unwrap();
    assert_eq!(parsed.request.body, form(&[("a", "1")]));
    assert_eq!(parsed.notes.len(), 1);
}

#[test]
fn data_urlencode_forms() {
    assert_eq!(
        req("curl x --data-urlencode 'a=b c&d'").body,
        form(&[("a", "b c&d")])
    );
    assert_eq!(
        req("curl x --data-urlencode '=b c' -d z=1").body,
        raw("b%20c&z=1", URLENCODED)
    );
}

#[test]
fn data_urlencode_file_forms_are_noted() {
    assert_eq!(notes("curl x --data-urlencode name@file").len(), 1);
    assert_eq!(notes("curl x --data-urlencode @file").len(), 1);
}

#[test]
fn json_flag_sets_type_and_accept() {
    let request = req(r#"curl x --json '{"a":1}'"#);
    assert_eq!(request.method, Method::Post);
    assert_eq!(request.body, raw(r#"{"a":1}"#, "application/json"));
    assert_eq!(header_pairs(&request), [("Accept", "application/json")]);
}

#[test]
fn json_flag_respects_explicit_headers_and_concatenates() {
    let request = req(r#"curl x -H 'Accept: text/plain' --json '{"a":' --json '1}'"#);
    assert_eq!(request.body, raw(r#"{"a":1}"#, "application/json"));
    assert_eq!(header_pairs(&request), [("Accept", "text/plain")]);
}

#[test]
fn multipart_text_and_file_fields() {
    let request = req(
        "curl x -F a=1 --form 'f=@/tmp/p.png;type=image/png;filename=q.png' --form-string 'lit=@x'",
    );
    assert_eq!(request.method, Method::Post);
    let Body::Multipart(parts) = request.body else {
        panic!("expected multipart")
    };
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0].value, PartValue::Text("1".into()));
    assert_eq!(
        parts[1].value,
        PartValue::File {
            path: "/tmp/p.png".into(),
            filename: Some("q.png".into()),
            content_type: Some("image/png".into())
        }
    );
    assert_eq!(parts[2].value, PartValue::Text("@x".into()));
}

#[test]
fn multipart_drops_its_content_type_header_but_keeps_others() {
    let request =
        req("curl x -F a=1 -H 'Content-Type: multipart/form-data; boundary=zz' -H 'X: y'");
    assert_eq!(header_pairs(&request), [("X", "y")]);
}

#[test]
fn multipart_wins_over_data() {
    let parsed = parse("curl x -F a=1 -d b=2").unwrap();
    assert!(matches!(parsed.request.body, Body::Multipart(_)));
    assert_eq!(parsed.notes.len(), 1);
}

#[test]
fn basic_auth_from_user_flag() {
    for command in ["curl x -u me:pw", "curl x --user me:pw", "curl x -ume:pw"] {
        assert_eq!(
            req(command).auth,
            Auth::Basic {
                username: "me".into(),
                password: "pw".into()
            }
        );
    }
    assert_eq!(
        req("curl x -u 'a:b:c'").auth,
        Auth::Basic {
            username: "a".into(),
            password: "b:c".into()
        }
    );
}

#[test]
fn user_without_password_is_noted() {
    let parsed = parse("curl x -u me").unwrap();
    assert_eq!(
        parsed.request.auth,
        Auth::Basic {
            username: "me".into(),
            password: String::new()
        }
    );
    assert_eq!(parsed.notes.len(), 1);
}

#[test]
fn bearer_from_flag_and_header() {
    let expected = Auth::Bearer {
        token: "tok".into(),
    };
    assert_eq!(req("curl x --oauth2-bearer tok").auth, expected);
    let from_header = req("curl x -H 'Authorization: Bearer tok'");
    assert_eq!(from_header.auth, expected);
    assert!(from_header.headers.is_empty());
    assert_eq!(req("curl x -H 'authorization: bearer tok'").auth, expected);
}

#[test]
fn basic_header_is_decoded_into_auth() {
    let request = req("curl x -H 'Authorization: Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ=='");
    assert_eq!(
        request.auth,
        Auth::Basic {
            username: "Aladdin".into(),
            password: "open sesame".into()
        }
    );
    assert!(request.headers.is_empty());
}

#[test]
fn undecodable_or_unknown_authorization_headers_stay_headers() {
    for value in [
        "Basic !!!",
        "Basic Zm9v",
        "Digest abc",
        "Bearer",
        "Token xyz",
    ] {
        let request = req(&format!("curl x -H 'Authorization: {value}'"));
        assert_eq!(request.auth, Auth::None, "{value}");
        assert_eq!(request.headers.len(), 1, "{value}");
    }
}

#[test]
fn explicit_auth_flag_beats_authorization_header() {
    let request = req("curl x -u a:b -H 'Authorization: Bearer t'");
    assert_eq!(
        request.auth,
        Auth::Basic {
            username: "a".into(),
            password: "b".into()
        }
    );
    assert_eq!(header_pairs(&request), [("Authorization", "Bearer t")]);
}

#[test]
fn get_flag_moves_data_into_the_query() {
    let request = req("curl -G x.io/p -d a=1 --data-urlencode 'q=b c'");
    assert_eq!(request.method, Method::Get);
    assert_eq!(request.url, "x.io/p?a=1&q=b%20c");
    assert_eq!(request.body, Body::None);
}

#[test]
fn get_flag_appends_to_existing_query_and_before_fragment() {
    assert_eq!(
        req("curl -G 'x.io/p?z=0#top' -d a=1").url,
        "x.io/p?z=0&a=1#top"
    );
    assert_eq!(req("curl -G 'x.io/p?' -d a=1").url, "x.io/p?a=1");
    assert_eq!(
        req("curl --get x.io -X DELETE -d a=1").method,
        Method::Delete
    );
}

#[test]
fn head_flag() {
    assert_eq!(req("curl -I x").method, Method::Head);
    assert_eq!(req("curl --head x").method, Method::Head);
    assert_eq!(req("curl -I -X GET x").method, Method::Get);
}

#[test]
fn cookie_flag_becomes_cookie_header_and_merges() {
    assert_eq!(
        header_pairs(&req("curl x -b 'a=1; b=2'")),
        [("Cookie", "a=1; b=2")]
    );
    assert_eq!(
        header_pairs(&req("curl x -H 'Cookie: a=1' --cookie b=2")),
        [("Cookie", "a=1; b=2")]
    );
    assert_eq!(notes("curl x -b jar.txt").len(), 1);
}

#[test]
fn user_agent_and_referer_flags() {
    let request = req(
        "curl x -A 'my-agent/1.0' --user-agent ua2 -e 'https://r.io;auto' --referer https://s.io",
    );
    assert_eq!(
        header_pairs(&request),
        [
            ("User-Agent", "my-agent/1.0"),
            ("User-Agent", "ua2"),
            ("Referer", "https://r.io"),
            ("Referer", "https://s.io")
        ]
    );
}

#[test]
fn silent_flags_do_not_affect_the_request() {
    let request = req(
        "curl -sSLkvi --compressed -f -N -o out.txt -m 5 --connect-timeout 2 --retry 3 --max-redirs 4 \
         --http2 -4 -w '%{http_code}' --cacert ca.pem x.io",
    );
    assert_eq!(request, Request::get("x.io"));
    assert!(notes("curl -s --compressed -o f x.io").is_empty());
}

#[test]
fn unsupported_flags_are_noted() {
    let parsed =
        parse("curl --digest -u a:b --proxy http://p:8 --weird --resolve h:80:1.2.3.4 x").unwrap();
    assert_eq!(
        parsed.request.auth,
        Auth::Basic {
            username: "a".into(),
            password: "b".into()
        }
    );
    assert_eq!(parsed.notes.len(), 4);
    assert!(parsed.notes.iter().any(|n| n.contains("--digest")));
}

#[test]
fn next_chain_imports_first_request_only() {
    let parsed = parse("curl a -d x=1 --next b -d y=2").unwrap();
    assert_eq!(parsed.request.url, "a");
    assert_eq!(parsed.request.body, form(&[("x", "1")]));
    assert!(parsed.notes[0].contains("--next"));
}

#[test]
fn pipes_and_continuations_and_prompts() {
    let request = req("$ curl -s \\\n  -H 'A: 1' \\\n  https://x.io | jq .");
    assert_eq!(request.url, "https://x.io");
    assert_eq!(header_pairs(&request), [("A", "1")]);
}

#[test]
fn fenced_markdown_block() {
    assert_eq!(
        req("```bash\ncurl -X DELETE https://x.io/1\n```").method,
        Method::Delete
    );
}

#[test]
fn windows_continuations() {
    assert_eq!(req("curl ^\n -X PUT ^\n x").method, Method::Put);
    assert_eq!(req("curl.exe `\r\n -X PUT `\r\n x").method, Method::Put);
}

#[test]
fn chrome_copy_as_curl() {
    let command = r#"curl 'https://api.example.com/v1/items?limit=10' \
  -H 'accept: application/json, text/plain, */*' \
  -H 'accept-language: en-US,en;q=0.9' \
  -H 'authorization: Bearer eyJhbGciOi.payload.sig' \
  -H 'content-type: application/json' \
  -H 'origin: https://app.example.com' \
  -H 'user-agent: Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36' \
  --data-raw '{"name":"it'\''s","tags":["a","b"]}' \
  --compressed"#;
    let request = req(command);
    assert_eq!(request.method, Method::Post);
    assert_eq!(request.url, "https://api.example.com/v1/items?limit=10");
    assert_eq!(
        request.auth,
        Auth::Bearer {
            token: "eyJhbGciOi.payload.sig".into()
        }
    );
    assert_eq!(
        request.body,
        raw(r#"{"name":"it's","tags":["a","b"]}"#, "application/json")
    );
    assert_eq!(request.headers.len(), 4);
}

#[test]
fn chrome_ansi_c_body_with_unicode_and_newlines() {
    let request = req(
        r#"curl 'https://x.io/api' -H 'content-type: application/json' --data-raw $'{"msg":"café\\n","text":"line1\nline2","q":"it\'s"}'"#,
    );
    assert_eq!(
        request.body,
        raw(
            "{\"msg\":\"caf\u{e9}\\n\",\"text\":\"line1\nline2\",\"q\":\"it's\"}",
            "application/json"
        )
    );
}

#[test]
fn firefox_copy_as_curl() {
    let command = r#"curl 'https://x.io/search' --compressed -X POST -H 'User-Agent: Mozilla/5.0 (X11; Linux x86_64; rv:109.0) Gecko/20100101 Firefox/115.0' -H 'Accept: */*' -H 'Content-Type: application/x-www-form-urlencoded; charset=UTF-8' -H 'Cookie: sid=abc; theme=dark' --data-raw 'q=rust+lang&page=2'"#;
    let request = req(command);
    assert_eq!(request.method, Method::Post);
    assert_eq!(request.body, form(&[("q", "rust lang"), ("page", "2")]));
    assert_eq!(
        header_pairs(&request),
        [
            (
                "User-Agent",
                "Mozilla/5.0 (X11; Linux x86_64; rv:109.0) Gecko/20100101 Firefox/115.0"
            ),
            ("Accept", "*/*"),
            ("Cookie", "sid=abc; theme=dark")
        ]
    );
}

struct Snippet {
    command: &'static str,
    method: Method,
    url: &'static str,
    header_count: usize,
    has_body: bool,
}

#[test]
fn real_world_snippet_table() {
    let snippets = [
        Snippet {
            command: "curl https://api.github.com/repos/rust-lang/rust",
            method: Method::Get,
            url: "https://api.github.com/repos/rust-lang/rust",
            header_count: 0,
            has_body: false,
        },
        Snippet {
            command: "curl -H \"Accept: application/vnd.github+json\" -H \"X-GitHub-Api-Version: 2022-11-28\" https://api.github.com/user",
            method: Method::Get,
            url: "https://api.github.com/user",
            header_count: 2,
            has_body: false,
        },
        Snippet {
            command: "curl -X POST https://hooks.slack.com/services/T0/B0/xx -H 'Content-type: application/json' --data '{\"text\":\"Hello, World!\"}'",
            method: Method::Post,
            url: "https://hooks.slack.com/services/T0/B0/xx",
            header_count: 0,
            has_body: true,
        },
        Snippet {
            command: "curl https://api.stripe.com/v1/charges -u sk_test_abc: -d amount=2000 -d currency=usd -d source=tok_visa",
            method: Method::Post,
            url: "https://api.stripe.com/v1/charges",
            header_count: 0,
            has_body: true,
        },
        Snippet {
            command: "curl -sS -X DELETE 'https://api.example.com/items/42' -H \"Authorization: Bearer $TOKEN\"",
            method: Method::Delete,
            url: "https://api.example.com/items/42",
            header_count: 0,
            has_body: false,
        },
        Snippet {
            command: "curl -i -L -o /dev/null -w '%{http_code}' http://localhost:3000/health",
            method: Method::Get,
            url: "http://localhost:3000/health",
            header_count: 0,
            has_body: false,
        },
        Snippet {
            command: "curl -T file.bin https://up.example.com/f",
            method: Method::Get,
            url: "https://up.example.com/f",
            header_count: 0,
            has_body: false,
        },
        Snippet {
            command: "curl -X PATCH 'https://x.io/u/1' -H 'Content-Type: application/merge-patch+json' -d '{\"a\":null}'",
            method: Method::Patch,
            url: "https://x.io/u/1",
            header_count: 0,
            has_body: true,
        },
        Snippet {
            command: "curl -X OPTIONS https://x.io -H 'Origin: https://a.io' -H 'Access-Control-Request-Method: POST'",
            method: Method::Options,
            url: "https://x.io",
            header_count: 2,
            has_body: false,
        },
        Snippet {
            command: "curl localhost:8080/api -d 'k=v' --header 'X-Trace: 1'",
            method: Method::Post,
            url: "localhost:8080/api",
            header_count: 1,
            has_body: true,
        },
    ];
    for snippet in snippets {
        let request = req(snippet.command);
        assert_eq!(request.method, snippet.method, "{}", snippet.command);
        assert_eq!(request.url, snippet.url, "{}", snippet.command);
        assert_eq!(
            request.headers.len(),
            snippet.header_count,
            "{}",
            snippet.command
        );
        assert_eq!(
            request.body != Body::None,
            snippet.has_body,
            "{}",
            snippet.command
        );
    }
}

#[test]
fn stripe_style_empty_password_basic_auth() {
    let request = req("curl https://x.io -u sk_test_abc:");
    assert_eq!(
        request.auth,
        Auth::Basic {
            username: "sk_test_abc".into(),
            password: String::new()
        }
    );
}

#[test]
fn environment_variables_are_not_expanded() {
    let request = req("curl -H \"Authorization: Bearer $TOKEN\" https://x.io");
    assert_eq!(
        request.auth,
        Auth::Bearer {
            token: "$TOKEN".into()
        }
    );
}
