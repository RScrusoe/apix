//! Masks credentials before text is painted or copied.
//!
//! One path serves the AI transcript, "copy as cURL" and the error card's diagnostics, so a
//! secret cannot leak through a surface that forgot its own filter.

use std::borrow::Cow;

/// What a masked value becomes. Not a prefix of the value, so a search for the secret never
/// matches the masked text.
pub const MASK: &str = "••••";

/// Header names whose value is a credential. Matched case-insensitively.
const SECRET_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
    "api-key",
    "x-auth-token",
];

/// Query and form parameter names whose value is a credential.
const SECRET_PARAMS: &[&str] = &[
    "token",
    "access_token",
    "refresh_token",
    "id_token",
    "password",
    "passwd",
    "secret",
    "client_secret",
    "api_key",
    "apikey",
];

/// The shortest environment secret worth masking: a shorter value would match unrelated text.
const MIN_SECRET: usize = 4;

/// Where an unquoted header value stops.
const HEADER_END: &[char] = &['\n', '\r', ',', '}', ']'];
/// Where an unquoted query value stops.
const PARAM_END: &[char] = &['&', '#', ' ', '\n', '\r', ',', '}', ']', ';'];

pub fn redact(text: &str) -> Cow<'_, str> {
    redact_with(text, &[])
}

/// [`redact`] plus exact values from the active environment's secret variables.
pub fn redact_with<'a>(text: &'a str, secrets: &[&str]) -> Cow<'a, str> {
    let mut out: Option<String> = None;
    let mut copied = 0;
    let mut at = 0;
    while at < text.len() {
        let Some((mask_start, mask_end)) = match_at(text, at, secrets) else {
            at += char_len(text, at);
            continue;
        };
        let out = out.get_or_insert_with(String::new);
        out.push_str(&text[copied..mask_start]);
        out.push_str(MASK);
        copied = mask_end;
        at = mask_end;
    }
    match out {
        None => Cow::Borrowed(text),
        Some(mut out) => {
            out.push_str(&text[copied..]);
            Cow::Owned(out)
        }
    }
}

fn char_len(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(1, char::len_utf8)
}

fn previous_char(text: &str, at: usize) -> Option<char> {
    text[..at].chars().next_back()
}

/// The span to mask when a pattern starts at `at`, or `None`.
fn match_at(text: &str, at: usize, secrets: &[&str]) -> Option<(usize, usize)> {
    let rest = &text[at..];
    if let Some(secret) = secrets
        .iter()
        .filter(|secret| secret.len() >= MIN_SECRET)
        .find(|secret| rest.starts_with(**secret))
    {
        return Some((at, at + secret.len()));
    }
    if let Some(len) = jwt_len(rest) {
        return Some((at, at + len));
    }
    let previous = previous_char(text, at);
    for name in SECRET_HEADERS {
        if let Some(name_len) = word_len(rest, name, previous)
            && let Some(span) = value_span(rest, name_len, &[':', '='], HEADER_END)
        {
            return Some((at + span.0, at + span.1));
        }
    }
    for name in SECRET_PARAMS {
        if let Some(name_len) = word_len(rest, name, previous)
            && let Some(span) = value_span(rest, name_len, &['='], PARAM_END)
        {
            return Some((at + span.0, at + span.1));
        }
    }
    None
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-')
}

/// `name` at the start of `rest`, on a word boundary, case-insensitively.
fn word_len(rest: &str, name: &str, previous: Option<char>) -> Option<usize> {
    if previous.is_some_and(is_word_char) {
        return None;
    }
    rest.get(..name.len())
        .filter(|head| head.eq_ignore_ascii_case(name))
        .map(|_| name.len())
}

/// The value after a name: skips spaces, an optional quote around the name, the separator,
/// then masks the value itself (its quotes stay visible).
fn value_span(
    rest: &str,
    after: usize,
    separators: &[char],
    terminators: &[char],
) -> Option<(usize, usize)> {
    let mut offset = after + leading_spaces(&rest[after..]);
    if matches!(rest[offset..].chars().next(), Some('"' | '\'')) {
        offset += 1;
        offset += leading_spaces(&rest[offset..]);
    }
    let separator = rest[offset..].chars().next()?;
    if !separators.contains(&separator) {
        return None;
    }
    offset += separator.len_utf8();
    offset += leading_spaces(&rest[offset..]);

    let first = rest[offset..].chars().next()?;
    if first == '"' || first == '\'' {
        let close = rest[offset + 1..].find(first).map(|at| offset + 1 + at)?;
        return (close > offset + 1).then_some((offset + 1, close));
    }
    let end = rest[offset..]
        .char_indices()
        .find(|(_, c)| terminators.contains(c) || matches!(c, '"' | '\''))
        .map(|(at, _)| offset + at)
        .unwrap_or(rest.len());
    let end = offset + rest[offset..end].trim_end().len();
    (end > offset).then_some((offset, end))
}

fn leading_spaces(text: &str) -> usize {
    text.len() - text.trim_start_matches(' ').len()
}

fn is_secret_name(name: &str) -> bool {
    SECRET_HEADERS
        .iter()
        .chain(SECRET_PARAMS)
        .any(|secret| name.eq_ignore_ascii_case(secret))
}

/// Masks a parsed JSON value while keeping its shape, so it still pretty-prints: members
/// named like a credential, and the `value` beside a `name` that is one (the MCP tools return
/// headers as `[{ "name": "Authorization", "value": … }]`). Every string is redacted too.
pub fn redact_json(value: &serde_json::Value, secrets: &[&str]) -> serde_json::Value {
    use serde_json::{Map, Value};
    match value {
        Value::Object(map) => {
            let named_credential = map
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(is_secret_name);
            let mut out = Map::new();
            for (key, child) in map {
                let masked = if is_secret_name(key) || (named_credential && key == "value") {
                    Value::String(MASK.into())
                } else {
                    redact_json(child, secrets)
                };
                out.insert(key.clone(), masked);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| redact_json(item, secrets))
                .collect(),
        ),
        Value::String(text) => Value::String(redact_with(text, secrets).into_owned()),
        other => other.clone(),
    }
}

/// The length of a JWT-shaped run (`eyJ…`, three base64url segments), if `rest` starts one.
fn jwt_len(rest: &str) -> Option<usize> {
    const SEGMENTS: usize = 3;
    if !rest.starts_with("eyJ") {
        return None;
    }
    let mut at = 0;
    for segment in 0..SEGMENTS {
        if segment > 0 {
            if !rest[at..].starts_with('.') {
                return None;
            }
            at += 1;
        }
        let len = rest[at..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .count();
        if len == 0 {
            return None;
        }
        at += len;
    }
    Some(at)
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;

    fn masked(text: &str) -> String {
        redact(text).into_owned()
    }

    #[test]
    fn authorization_header_values_are_masked_in_every_shape() {
        for text in [
            "Authorization: Bearer secret-token-123",
            "-H 'Authorization: Bearer secret-token-123'",
            "\"Authorization\": \"Bearer secret-token-123\"",
            "authorization=Bearer secret-token-123",
        ] {
            let out = masked(text);
            assert!(!out.contains("secret-token-123"), "{text} -> {out}");
            assert!(out.contains(MASK), "{text} -> {out}");
            assert!(out.contains("uthorization"), "the name stays: {out}");
        }
    }

    #[test]
    fn cookie_and_api_key_headers_are_masked() {
        for text in [
            "Cookie: session=secret-token-123; theme=dark",
            "X-Api-Key: secret-token-123",
            "-H 'x-api-key: secret-token-123'",
        ] {
            let out = masked(text);
            assert!(!out.contains("secret-token-123"), "{text} -> {out}");
            assert!(out.contains(MASK), "{text} -> {out}");
        }
    }

    #[test]
    fn token_and_password_query_params_are_masked() {
        for text in [
            "https://api.test/login?user=ada&token=secret-token-123&limit=2",
            "https://api.test/login?password=secret-token-123",
            "access_token=secret-token-123&refresh_token=other-secret",
        ] {
            let out = masked(text);
            assert!(!out.contains("secret-token-123"), "{text} -> {out}");
            assert!(!out.contains("other-secret"), "{text} -> {out}");
        }
        assert_eq!(
            masked("https://api.test/x?token=secret-token-123&limit=2"),
            format!("https://api.test/x?token={MASK}&limit=2")
        );
    }

    #[test]
    fn jwt_looking_strings_are_masked() {
        let jwt = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiIxMjM0In0.c2lnbmF0dXJl";
        let out = masked(&format!("bearer {jwt} trailing"));
        assert!(!out.contains("eyJ"), "{out}");
        assert!(out.contains("trailing"), "{out}");
    }

    #[test]
    fn environment_secret_values_are_masked() {
        let out = redact_with(
            "sent with key secret-token-123 and host api.test",
            &["secret-token-123"],
        )
        .into_owned();
        assert_eq!(out, format!("sent with key {MASK} and host api.test"));
    }

    #[test]
    fn a_short_secret_is_left_alone_so_unrelated_text_survives() {
        let out = redact_with("a cat sat", &["a"]).into_owned();
        assert_eq!(out, "a cat sat");
    }

    #[test]
    fn json_members_named_like_credentials_and_name_value_pairs_are_masked() {
        let value = serde_json::json!({
            "Authorization": "Bearer secret-token-123",
            "headers": [
                { "name": "Authorization", "value": "Bearer secret-token-123" },
                { "name": "Accept", "value": "application/json" }
            ],
            "url": "https://api.test/x?token=secret-token-123"
        });
        let out = redact_json(&value, &[]).to_string();
        assert!(!out.contains("secret-token-123"), "{out}");
        assert!(out.contains("application/json"), "{out}");
        assert!(out.contains("Authorization"), "the name stays: {out}");
    }

    #[test]
    fn ordinary_text_is_borrowed_unchanged() {
        let text = "GET https://api.test/users?limit=2";
        assert!(matches!(redact(text), Cow::Borrowed(_)));
        assert_eq!(masked(text), text);
    }

    #[test]
    fn a_param_name_inside_a_longer_word_is_not_a_param() {
        assert_eq!(masked("mytoken=keepme"), "mytoken=keepme");
    }
}
