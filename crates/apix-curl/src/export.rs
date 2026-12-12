use apix_core::{Auth, Body, Method, Request};

use crate::codec::{URLENCODED, percent_encode, shell_quote, shell_word};
use crate::multipart::export_field;

/// Renders a request as a multi-line curl command.
///
/// Intentionally lossy so that `parse(to_curl(r)).request` is stable: the request name, disabled
/// rows, API-key auth (it becomes a plain header or query parameter), an explicit
/// `application/octet-stream` binary type (parses back as `None`), form bodies whose raw text
/// looks like `k=v` pairs (parse back as `Body::Form`), and empty form/multipart bodies
/// (parse back as `Body::None`).
pub fn to_curl(request: &Request) -> String {
    let body_arguments = body_arguments(&request.body);
    let mut arguments = Vec::new();
    arguments.extend(header_arguments(request));
    arguments.extend(basic_auth_argument(request));
    arguments.extend(body_arguments.iter().cloned());

    let mut first_line = String::from("curl");
    if let Some(method_flag) = method_flag(&request.method, !body_arguments.is_empty()) {
        first_line.push(' ');
        first_line.push_str(&method_flag);
    }
    first_line.push(' ');
    first_line.push_str(&shell_quote(&request.effective_url()));

    let mut lines = vec![first_line];
    lines.extend(arguments);
    lines.join(" \\\n  ")
}

fn method_flag(method: &Method, has_body: bool) -> Option<String> {
    match (method, has_body) {
        (Method::Get, false) | (Method::Post, true) => None,
        (Method::Head, false) => Some("-I".to_string()),
        (method, _) => Some(format!("-X {}", shell_word(method.as_str()))),
    }
}

fn header_arguments(request: &Request) -> Vec<String> {
    let user_set_authorization = request
        .headers
        .iter()
        .any(|header| header.enabled && header.name.eq_ignore_ascii_case("authorization"));
    let basic_header = match (&request.auth, user_set_authorization) {
        (Auth::Basic { .. }, false) => request.auth.header(),
        _ => None,
    };
    let default_content_type_is_implicit = matches!(request.body, Body::Form(_) | Body::Raw { .. });

    let mut headers = request.effective_headers();
    let basic_position = basic_header
        .and_then(|basic_header| headers.iter().position(|header| *header == basic_header));
    if let Some(position) = basic_position {
        headers.remove(position);
    }
    headers.retain(|(name, value)| {
        let implicit = name.eq_ignore_ascii_case("content-type") && value == URLENCODED;
        !(implicit && default_content_type_is_implicit)
    });

    let mut arguments: Vec<String> = headers
        .iter()
        .map(|(name, value)| {
            let line = if value.is_empty() {
                format!("{name};")
            } else {
                format!("{name}: {value}")
            };
            format!("-H {}", shell_quote(&line))
        })
        .collect();
    let has_content_type = request
        .effective_headers()
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("content-type"));
    if matches!(&request.body, Body::Raw { .. }) && !has_content_type {
        arguments.push("-H 'Content-Type:'".to_string());
    }
    arguments
}

fn basic_auth_argument(request: &Request) -> Option<String> {
    let user_set_authorization = request
        .headers
        .iter()
        .any(|header| header.enabled && header.name.eq_ignore_ascii_case("authorization"));
    match &request.auth {
        Auth::Basic { username, password } if !user_set_authorization => Some(format!(
            "-u {}",
            shell_quote(&format!("{username}:{password}"))
        )),
        _ => None,
    }
}

fn body_arguments(body: &Body) -> Vec<String> {
    match body {
        Body::None => Vec::new(),
        Body::Raw { text, .. } => vec![format!("--data-raw {}", shell_quote(text))],
        Body::Form(rows) => rows
            .iter()
            .filter(|row| row.enabled)
            .map(|row| {
                let pair = format!(
                    "{}={}",
                    percent_encode(&row.name),
                    percent_encode(&row.value)
                );
                format!("-d {}", shell_quote(&pair))
            })
            .collect(),
        Body::Multipart(parts) => parts
            .iter()
            .filter(|part| part.enabled)
            .map(export_field)
            .collect(),
        Body::Binary { path, .. } => {
            vec![format!(
                "--data-binary {}",
                shell_quote(&format!("@{}", path.to_string_lossy()))
            )]
        }
    }
}

#[cfg(test)]
mod tests;
