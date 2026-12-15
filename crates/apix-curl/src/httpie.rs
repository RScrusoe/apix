use std::path::PathBuf;

use apix_core::{Auth, Body, KeyValue, Method, Part, PartValue, Request};

use crate::parse::{ParseError, Parsed};
use crate::tokenizer::strip_wrappers;

/// Cheap check for pasted HTTPie commands (`http` or `https`).
pub fn looks_like_httpie(input: &str) -> bool {
    let text = strip_wrappers(input);
    let first_word_end = text.find(char::is_whitespace).unwrap_or(text.len());
    is_httpie_program(&text[..first_word_end]) && first_word_end < text.len()
}

pub(super) fn is_httpie_program(word: &str) -> bool {
    let program = word.rsplit(['/', '\\']).next().unwrap_or(word);
    matches!(
        program.to_ascii_lowercase().as_str(),
        "http" | "https" | "http.exe" | "https.exe"
    )
}

pub(super) fn parse_httpie(arguments: &[String]) -> Result<Parsed, ParseError> {
    let mut method = None;
    let mut url = None;
    let mut auth = Auth::None;
    let mut auth_type = "basic".to_string();
    let mut form_mode = false;
    let mut fields = Vec::new();
    let mut headers = Vec::new();
    let mut auth_value = None;
    let mut notes = Vec::new();
    let mut index = 0;

    while index < arguments.len() {
        let token = &arguments[index];
        if token == "--form" || token == "-f" {
            form_mode = true;
        } else if token == "--json" || token == "-j" {
            form_mode = false;
        } else if token == "--auth" || token == "-a" {
            index += 1;
            let value = arguments
                .get(index)
                .ok_or_else(|| ParseError::MissingOptionValue("--auth".into()))?;
            auth_value = Some(value.clone());
        } else if let Some(value) = token.strip_prefix("--auth=") {
            auth_value = Some(value.to_string());
        } else if token == "--auth-type" {
            index += 1;
            auth_type = arguments
                .get(index)
                .ok_or_else(|| ParseError::MissingOptionValue("--auth-type".into()))?
                .to_ascii_lowercase();
        } else if let Some(value) = token.strip_prefix("--auth-type=") {
            auth_type = value.to_ascii_lowercase();
        } else if token.starts_with('-') {
            notes.push(format!("HTTPie option `{token}` was ignored"));
        } else if let Some((candidate_method, candidate_url)) = method_and_url(token) {
            method = Some(Method::parse(candidate_method));
            if url.is_none() {
                url = Some(candidate_url.to_string());
            }
        } else if url.is_none() && is_method(token) {
            method = Some(Method::parse(token));
        } else if url.is_none() {
            url = Some(token.clone());
        } else if let Some(field) = parse_field(token, &mut notes)? {
            match field {
                Field::Header(header) => headers.push(header),
                field => fields.push(field),
            }
        } else {
            notes.push(format!("HTTPie argument `{token}` was ignored"));
        }
        index += 1;
    }

    let url = url.ok_or(ParseError::MissingUrl)?;
    if let Some(value) = auth_value {
        auth = parse_auth(&value, &auth_type, &mut notes);
    }
    let method = method.unwrap_or({
        if fields.is_empty() {
            Method::Get
        } else {
            Method::Post
        }
    });
    let body = make_body(fields, form_mode, &mut notes)?;
    Ok(Parsed {
        request: Request {
            name: String::new(),
            method,
            url,
            headers,
            auth,
            body,
        },
        notes,
    })
}

fn method_and_url(token: &str) -> Option<(&str, &str)> {
    let (method, url) = token.split_once(':')?;
    (is_method(method) && !url.is_empty()).then_some((method, url))
}

fn is_method(token: &str) -> bool {
    matches!(
        token,
        "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS" | "TRACE" | "CONNECT"
    )
}

fn parse_field(token: &str, notes: &mut Vec<String>) -> Result<Option<Field>, ParseError> {
    if let Some((name, value)) = token.split_once(":=") {
        if name.is_empty() {
            return Err(ParseError::InvalidHttpieInput(
                "HTTPie JSON field has no name".into(),
            ));
        }
        let parsed: serde_json::Value = serde_json::from_str(value).map_err(|_| {
            ParseError::InvalidHttpieInput(format!("HTTPie JSON field `{name}` has invalid JSON"))
        })?;
        return Ok(Some(Field::Json(name.to_string(), parsed)));
    }
    if let Some((name, value)) = token.split_once(':') {
        if name.is_empty() || name.contains([' ', '\t']) {
            notes.push(format!(
                "HTTPie header `{token}` is malformed and was ignored"
            ));
        } else {
            return Ok(Some(Field::Header(KeyValue::new(name, value))));
        }
        return Ok(None);
    }
    if let Some((name, value)) = token.split_once('=') {
        if name.is_empty() {
            notes.push(format!(
                "HTTPie field `{token}` has no name and was ignored"
            ));
            return Ok(None);
        }
        return Ok(Some(Field::Text(name.to_string(), value.to_string())));
    }
    notes.push(format!(
        "HTTPie field `{token}` has no operator and was ignored"
    ));
    Ok(None)
}

fn parse_auth(value: &str, auth_type: &str, notes: &mut Vec<String>) -> Auth {
    match auth_type {
        "basic" => match value.split_once(':') {
            Some((username, password)) => Auth::Basic {
                username: username.to_string(),
                password: password.to_string(),
            },
            None => {
                notes.push(
                    "HTTPie basic auth has no password; an empty password was imported".into(),
                );
                Auth::Basic {
                    username: value.to_string(),
                    password: String::new(),
                }
            }
        },
        "bearer" => Auth::Bearer {
            token: value.to_string(),
        },
        other => {
            notes.push(format!(
                "HTTPie auth type `{other}` is unsupported; auth was ignored"
            ));
            Auth::None
        }
    }
}

enum Field {
    Header(KeyValue),
    Text(String, String),
    Json(String, serde_json::Value),
}

fn make_body(
    fields: Vec<Field>,
    form_mode: bool,
    notes: &mut Vec<String>,
) -> Result<Body, ParseError> {
    let mut text_fields = Vec::new();
    let mut json_fields = Vec::new();
    for field in fields {
        match field {
            Field::Header(_) => {}
            Field::Text(name, value) => text_fields.push((name, value)),
            Field::Json(name, value) => json_fields.push((name, value)),
        }
    }
    if form_mode {
        if text_fields.is_empty() && json_fields.is_empty() {
            return Ok(Body::None);
        }
        if !json_fields.is_empty() {
            notes.push("JSON fields used with `--form` were ignored".into());
        }
        if text_fields.iter().any(|(_, value)| value.starts_with('@')) {
            return Ok(Body::Multipart(
                text_fields
                    .into_iter()
                    .map(|(name, value)| Part {
                        name,
                        value: match value.strip_prefix('@') {
                            Some(path) => PartValue::File {
                                path: PathBuf::from(path),
                                filename: None,
                                content_type: None,
                            },
                            None => PartValue::Text(value),
                        },
                        enabled: true,
                    })
                    .collect(),
            ));
        }
        return Ok(Body::Form(
            text_fields
                .into_iter()
                .map(|(name, value)| KeyValue::new(name, value))
                .collect(),
        ));
    }
    if text_fields.is_empty() && json_fields.is_empty() {
        return Ok(Body::None);
    }
    let mut object = serde_json::Map::new();
    for (name, value) in text_fields {
        object.insert(name, serde_json::Value::String(value));
    }
    for (name, value) in json_fields {
        object.insert(name, value);
    }
    let text = serde_json::to_string(&serde_json::Value::Object(object)).map_err(|error| {
        ParseError::InvalidHttpieInput(format!("could not serialize HTTPie body: {error}"))
    })?;
    Ok(Body::Raw {
        text,
        content_type: "application/json".into(),
    })
}

#[cfg(test)]
mod tests;
