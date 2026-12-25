//! Editable request state: headers, auth and body. Kept as `TextEdit`s so every row is a real
//! keyboard-editable field, and converted to `apix_core::Request` only when sending or saving.

use apix_core::{ApiKeyLocation, Auth, Body, JwtAuth, KeyValue, Method, Part, PartValue, Request};
use rune::{Span, TextEdit};

/// The request body's highlight spans, kept between frames: tokenizing a large body on every
/// `view()` costs milliseconds. An entry is valid while the state revision (bumped by every
/// edit and action) and the content type are unchanged.
#[derive(Default)]
pub struct BodySpans {
    cached: Option<(u64, String)>,
    spans: Vec<Span>,
}

impl BodySpans {
    /// The spans for `content_type`, built by `build` only when the revision or the type changed.
    pub fn get(
        &mut self,
        revision: u64,
        content_type: &str,
        build: impl FnOnce() -> Vec<Span>,
    ) -> Vec<Span> {
        let hit = self
            .cached
            .as_ref()
            .is_some_and(|(cached, kind)| *cached == revision && kind == content_type);
        if !hit {
            self.spans = build();
            self.cached = Some((revision, content_type.to_owned()));
        }
        self.spans.clone()
    }

    /// The revision the cached spans were built at; `None` before the first build.
    #[cfg(test)]
    pub fn cached_revision(&self) -> Option<u64> {
        self.cached.as_ref().map(|(revision, _)| *revision)
    }
}

#[cfg(test)]
thread_local! {
    /// `to_request` runs once per autosave check; tests count it to prove checks are not per frame.
    static TO_REQUEST_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub fn to_request_calls() -> usize {
    TO_REQUEST_CALLS.with(std::cell::Cell::get)
}

#[cfg(test)]
pub fn reset_to_request_calls() {
    TO_REQUEST_CALLS.with(|calls| calls.set(0));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Params,
    Headers,
    Auth,
    Body,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AuthKind {
    #[default]
    None,
    Bearer,
    Basic,
    ApiKey,
    Jwt,
    Cookie,
    Digest,
}

impl AuthKind {
    pub const ALL: [AuthKind; 7] = [
        Self::None,
        Self::Bearer,
        Self::Basic,
        Self::ApiKey,
        Self::Jwt,
        Self::Cookie,
        Self::Digest,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Bearer => "Bearer",
            Self::Basic => "Basic",
            Self::ApiKey => "API key",
            Self::Jwt => "JWT",
            Self::Cookie => "Cookie",
            Self::Digest => "Digest",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BodyMode {
    #[default]
    None,
    Raw,
    Graphql,
    Form,
    Multipart,
    Binary,
}

impl BodyMode {
    pub const ALL: [BodyMode; 6] = [
        Self::None,
        Self::Raw,
        Self::Graphql,
        Self::Form,
        Self::Multipart,
        Self::Binary,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Raw => "raw",
            Self::Graphql => "GraphQL",
            Self::Form => "form",
            Self::Multipart => "multipart",
            Self::Binary => "binary",
        }
    }
}

/// Every content type the app offers: the body's type menu and a Content-Type header's
/// suggestion menu share this one list.
pub const CONTENT_TYPES: [&str; 10] = [
    "application/json",
    "application/xml",
    "application/graphql-response+json",
    "application/x-www-form-urlencoded",
    "application/vnd.api+json",
    "application/problem+json",
    "text/plain",
    "text/html",
    "text/csv",
    "application/octet-stream",
];

#[derive(Clone)]
pub struct Field {
    pub name: TextEdit,
    pub value: TextEdit,
    pub enabled: bool,
}

impl Field {
    pub(crate) fn new(name: &str, value: &str) -> Self {
        Self {
            name: TextEdit::new(name),
            value: TextEdit::new(value),
            enabled: true,
        }
    }
}

#[derive(Clone)]
pub struct PartField {
    pub name: TextEdit,
    pub value: TextEdit,
    pub file: bool,
    pub enabled: bool,
}

#[derive(Clone)]
pub struct ParamField {
    pub name: TextEdit,
    pub value: TextEdit,
    pub enabled: bool,
    raw_name: String,
    raw_value: String,
    original_name: String,
    original_value: String,
    path_template: Option<String>,
}

impl ParamField {
    fn parsed(raw_name: &str, raw_value: &str) -> Self {
        let name = decode_query_component(raw_name);
        let value = decode_query_component(raw_value);
        Self {
            name: TextEdit::new(&name),
            value: TextEdit::new(&value),
            enabled: true,
            raw_name: raw_name.into(),
            raw_value: raw_value.into(),
            original_name: name,
            original_value: value,
            path_template: None,
        }
    }

    pub(crate) fn new(name: &str, value: &str) -> Self {
        Self {
            name: TextEdit::new(name),
            value: TextEdit::new(value),
            enabled: true,
            raw_name: String::new(),
            raw_value: String::new(),
            original_name: String::new(),
            original_value: String::new(),
            path_template: None,
        }
    }

    fn path(template: &str, name: &str) -> Self {
        let mut field = Self::new(name, "");
        field.path_template = Some(template.into());
        field
    }
}

impl PartField {
    pub(crate) fn new(name: &str, value: &str, file: bool) -> Self {
        Self {
            name: TextEdit::new(name),
            value: TextEdit::new(value),
            file,
            enabled: true,
        }
    }
}

#[derive(Clone)]
pub struct AuthDraft {
    pub kind: AuthKind,
    pub token: TextEdit,
    pub username: TextEdit,
    pub password: TextEdit,
    pub key: TextEdit,
    pub value: TextEdit,
    pub in_query: bool,
    pub jwt_algorithm: TextEdit,
    pub jwt_secret: TextEdit,
    pub jwt_header: TextEdit,
    pub jwt_payload: TextEdit,
    pub cookie: TextEdit,
    /// Whether the masked secret of the active kind is shown in the clear. Per tab, and
    /// reset whenever the kind changes so a revealed secret never follows into another field.
    pub revealed: bool,
}

impl Default for AuthDraft {
    fn default() -> Self {
        Self {
            kind: AuthKind::None,
            token: TextEdit::new(""),
            username: TextEdit::new(""),
            password: TextEdit::new(""),
            key: TextEdit::new(""),
            value: TextEdit::new(""),
            in_query: false,
            jwt_algorithm: TextEdit::new("HS256"),
            jwt_secret: TextEdit::new(""),
            jwt_header: TextEdit::new(r#"{"alg":"HS256","typ":"JWT"}"#),
            jwt_payload: TextEdit::new("{}"),
            cookie: TextEdit::new(""),
            revealed: false,
        }
    }
}

#[derive(Clone)]
pub struct BodyDraft {
    pub mode: BodyMode,
    pub raw: TextEdit,
    pub graphql_query: TextEdit,
    pub graphql_variables: TextEdit,
    raw_original: Option<String>,
    raw_formatted: Option<String>,
    pub content_type: TextEdit,
    pub form: Vec<Field>,
    pub parts: Vec<PartField>,
    pub binary_path: TextEdit,
    pub binary_type: TextEdit,
    /// Read-only folded view of the raw body: the toggle and its cached folds.
    pub fold: crate::body_fold::BodyFold,
}

impl Default for BodyDraft {
    fn default() -> Self {
        Self {
            mode: BodyMode::None,
            raw: TextEdit::new(""),
            graphql_query: TextEdit::new(""),
            graphql_variables: TextEdit::new("{}"),
            raw_original: None,
            raw_formatted: None,
            content_type: TextEdit::new("application/json"),
            form: Vec::new(),
            parts: Vec::new(),
            binary_path: TextEdit::new(""),
            binary_type: TextEdit::new("application/octet-stream"),
            fold: crate::body_fold::BodyFold::default(),
        }
    }
}

#[derive(Default, Clone)]
pub struct Draft {
    pub headers: Vec<Field>,
    pub params: Vec<ParamField>,
    pub path_params: Vec<ParamField>,
    pub params_source_url: String,
    pub auth: AuthDraft,
    pub body: BodyDraft,
}

impl Draft {
    pub fn from_request(request: &Request) -> Self {
        Self::build(request, true)
    }

    /// The same draft with the body left as it is: cheap enough for the UI thread while a
    /// worker pretty-prints a big body.
    pub fn from_request_unformatted(request: &Request) -> Self {
        Self::build(request, false)
    }

    fn build(request: &Request, format: bool) -> Self {
        let headers = request
            .headers
            .iter()
            .map(|header| Field {
                name: TextEdit::new(&header.name),
                value: TextEdit::new(&header.value),
                enabled: header.enabled,
            })
            .collect();

        let mut auth = AuthDraft::default();
        match &request.auth {
            Auth::None => {}
            Auth::Bearer { token } => {
                auth.kind = AuthKind::Bearer;
                auth.token = TextEdit::new(token);
            }
            Auth::Basic { username, password } => {
                auth.kind = AuthKind::Basic;
                auth.username = TextEdit::new(username);
                auth.password = TextEdit::new(password);
            }
            Auth::ApiKey {
                name,
                value,
                location,
            } => {
                auth.kind = AuthKind::ApiKey;
                auth.key = TextEdit::new(name);
                auth.value = TextEdit::new(value);
                auth.in_query = *location == ApiKeyLocation::Query;
            }
            Auth::Jwt(spec) => {
                auth.kind = AuthKind::Jwt;
                auth.jwt_algorithm = TextEdit::new(&spec.algorithm);
                auth.jwt_secret = TextEdit::new(&spec.secret);
                auth.jwt_header = TextEdit::new(&spec.header_json);
                auth.jwt_payload = TextEdit::new(&spec.payload_json);
            }
            Auth::Cookie { value } => {
                auth.kind = AuthKind::Cookie;
                auth.cookie = TextEdit::new(value);
            }
            Auth::Digest { username, password } => {
                auth.kind = AuthKind::Digest;
                auth.username = TextEdit::new(username);
                auth.password = TextEdit::new(password);
            }
        }

        let mut body = BodyDraft::default();
        match &request.body {
            Body::None => {}
            Body::Raw { text, content_type } => {
                let formatted = if format {
                    crate::fmt::format_body(text, content_type)
                } else {
                    text.clone()
                };
                if content_type.eq_ignore_ascii_case("application/json")
                    && let Some((query, variables)) = parse_graphql_payload(&formatted)
                {
                    body.mode = BodyMode::Graphql;
                    body.graphql_query = TextEdit::new(query);
                    body.graphql_variables = TextEdit::new(variables);
                } else {
                    body.mode = BodyMode::Raw;
                    body.raw = TextEdit::new(&formatted);
                    if formatted != *text {
                        body.raw_original = Some(text.clone());
                        body.raw_formatted = Some(formatted);
                    }
                }
                body.content_type = TextEdit::new(content_type);
            }
            Body::Form(entries) => {
                body.mode = BodyMode::Form;
                body.form = entries
                    .iter()
                    .map(|entry| Field {
                        enabled: entry.enabled,
                        ..Field::new(&entry.name, &entry.value)
                    })
                    .collect();
            }
            Body::Multipart(parts) => {
                body.mode = BodyMode::Multipart;
                body.parts = parts
                    .iter()
                    .map(|part| {
                        let value = match &part.value {
                            PartValue::Text(text) => text.clone(),
                            PartValue::File { path, .. } => path.to_string_lossy().into_owned(),
                        };
                        PartField::new(
                            &part.name,
                            &value,
                            matches!(part.value, PartValue::File { .. }),
                        )
                    })
                    .collect();
            }
            Body::Binary { path, content_type } => {
                body.mode = BodyMode::Binary;
                body.binary_path = TextEdit::new(path.to_string_lossy());
                if let Some(kind) = content_type {
                    body.binary_type = TextEdit::new(kind);
                }
            }
        }

        Self {
            headers,
            params: query_fields(&request.url),
            path_params: path_fields(&request.url),
            params_source_url: request.url.clone(),
            auth,
            body,
        }
    }

    /// The header rows a send would include: enabled and named.
    pub fn header_count(&self) -> usize {
        self.headers
            .iter()
            .filter(|field| field.enabled && !field.name.text.trim().is_empty())
            .count()
    }

    /// The query parameter rows a send would include: enabled and named.
    pub fn param_count(&self) -> usize {
        self.params
            .iter()
            .filter(|field| field.enabled && !field.name.text.is_empty())
            .count()
    }

    pub fn to_request(&self, base: &Request) -> Request {
        #[cfg(test)]
        TO_REQUEST_CALLS.with(|calls| calls.set(calls.get() + 1));
        let headers: Vec<KeyValue> = self
            .headers
            .iter()
            .filter(|field| field.enabled && !field.name.text.trim().is_empty())
            .map(|field| KeyValue {
                name: field.name.text.clone(),
                value: field.value.text.clone(),
                enabled: true,
            })
            .collect();

        let auth = match self.auth.kind {
            AuthKind::None => Auth::None,
            AuthKind::Bearer => Auth::Bearer {
                token: self.auth.token.text.clone(),
            },
            AuthKind::Basic => Auth::Basic {
                username: self.auth.username.text.clone(),
                password: self.auth.password.text.clone(),
            },
            AuthKind::ApiKey => Auth::ApiKey {
                name: self.auth.key.text.clone(),
                value: self.auth.value.text.clone(),
                location: if self.auth.in_query {
                    ApiKeyLocation::Query
                } else {
                    ApiKeyLocation::Header
                },
            },
            AuthKind::Jwt => Auth::Jwt(Box::new(JwtAuth {
                algorithm: self.auth.jwt_algorithm.text.clone(),
                secret: self.auth.jwt_secret.text.clone(),
                header_json: self.auth.jwt_header.text.clone(),
                payload_json: self.auth.jwt_payload.text.clone(),
            })),
            AuthKind::Cookie => Auth::Cookie {
                value: self.auth.cookie.text.clone(),
            },
            AuthKind::Digest => Auth::Digest {
                username: self.auth.username.text.clone(),
                password: self.auth.password.text.clone(),
            },
        };

        let body = match self.body.mode {
            BodyMode::None => Body::None,
            BodyMode::Raw => Body::Raw {
                text: match (&self.body.raw_original, &self.body.raw_formatted) {
                    (Some(original), Some(formatted)) if &self.body.raw.text == formatted => {
                        original.clone()
                    }
                    _ => self.body.raw.text.clone(),
                },
                content_type: self.body.content_type.text.clone(),
            },
            BodyMode::Graphql => {
                let variables =
                    serde_json::from_str::<serde_json::Value>(&self.body.graphql_variables.text)
                        .unwrap_or_else(|_| {
                            serde_json::Value::String(self.body.graphql_variables.text.clone())
                        });
                Body::Raw {
                    text: serde_json::to_string_pretty(&serde_json::json!({
                        "query": self.body.graphql_query.text,
                        "variables": variables,
                    }))
                    .unwrap_or_default(),
                    content_type: "application/json".into(),
                }
            }
            BodyMode::Form => Body::Form(
                self.body
                    .form
                    .iter()
                    .filter(|field| !field.name.text.trim().is_empty())
                    .map(|field| KeyValue {
                        enabled: field.enabled,
                        ..KeyValue::new(field.name.text.clone(), field.value.text.clone())
                    })
                    .collect(),
            ),
            BodyMode::Multipart => Body::Multipart(
                self.body
                    .parts
                    .iter()
                    .filter(|part| part.enabled && !part.name.text.trim().is_empty())
                    .map(|part| Part {
                        name: part.name.text.clone(),
                        value: if part.file {
                            PartValue::File {
                                path: part.value.text.clone().into(),
                                filename: None,
                                content_type: None,
                            }
                        } else {
                            PartValue::Text(part.value.text.clone())
                        },
                        enabled: true,
                    })
                    .collect(),
            ),
            BodyMode::Binary => Body::Binary {
                path: self.body.binary_path.text.clone().into(),
                content_type: Some(self.body.binary_type.text.clone())
                    .filter(|kind| !kind.is_empty()),
            },
        };

        Request {
            name: base.name.clone(),
            method: base.method.clone(),
            url: base.url.clone(),
            headers,
            auth,
            body,
        }
    }
}

fn parse_graphql_payload(raw: &str) -> Option<(String, String)> {
    let value = serde_json::from_str::<serde_json::Value>(raw).ok()?;
    let object = value.as_object()?;
    let query = object.get("query")?.as_str()?.to_owned();
    let variables = object
        .get("variables")
        .map(|variables| match variables {
            serde_json::Value::String(raw) => raw.clone(),
            value => serde_json::to_string(value).unwrap_or_else(|_| "{}".into()),
        })
        .unwrap_or_else(|| "{}".into());
    Some((query, variables))
}

impl BodyDraft {
    /// Whether both hold the same body content, ignoring caret, selection and focus: a
    /// worker's formatted copy may replace this one only when nothing was typed meanwhile.
    pub fn same_content(&self, other: &Self) -> bool {
        let fields = |a: &[Field], b: &[Field]| {
            a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| {
                    a.enabled == b.enabled
                        && a.name.text == b.name.text
                        && a.value.text == b.value.text
                })
        };
        let parts = |a: &[PartField], b: &[PartField]| {
            a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| {
                    a.file == b.file
                        && a.enabled == b.enabled
                        && a.name.text == b.name.text
                        && a.value.text == b.value.text
                })
        };
        self.mode == other.mode
            && self.raw.text == other.raw.text
            && self.graphql_query.text == other.graphql_query.text
            && self.graphql_variables.text == other.graphql_variables.text
            && self.content_type.text == other.content_type.text
            && self.binary_path.text == other.binary_path.text
            && self.binary_type.text == other.binary_type.text
            && fields(&self.form, &other.form)
            && parts(&self.parts, &other.parts)
    }
}

impl Draft {
    /// Pretty-print the body being edited (⌘⇧F): the raw text by its content type, or the
    /// GraphQL variables as JSON. A no-op when the formatter leaves the text unchanged.
    pub fn format_body(&mut self) {
        let (text, content_type) = match self.body.mode {
            BodyMode::Raw => (&mut self.body.raw, self.body.content_type.text.clone()),
            BodyMode::Graphql => (&mut self.body.graphql_variables, "application/json".into()),
            _ => return,
        };
        let formatted = crate::fmt::format_body(&text.text, &content_type);
        if formatted != text.text {
            *text = TextEdit::new(&formatted);
            self.body.raw_original = None;
            self.body.raw_formatted = None;
            self.body.fold.invalidate();
        }
    }
}

pub fn sync_params_for_url(draft: &mut Draft, url: &str) {
    if draft.params_source_url != url {
        draft.params = query_fields(url);
        draft.path_params = path_fields(url);
        draft.params_source_url = url.to_string();
    }
}

pub fn request_with_draft(base: &Request, draft: &Draft, method: &Method, url: &str) -> Request {
    let mut request = draft.to_request(base);
    request.method = method.clone();
    request.url = if draft.params_source_url == url {
        url_with_params(url, &draft.path_params, &draft.params)
    } else {
        url.to_string()
    };
    request
}

pub fn query_fields(url: &str) -> Vec<ParamField> {
    let Some((_, query)) = url.split_once('?') else {
        return Vec::new();
    };
    let query = query.split_once('#').map_or(query, |(query, _)| query);
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            ParamField::parsed(name, value)
        })
        .collect()
}

pub fn url_with_query_fields(url: &str, fields: &[ParamField]) -> String {
    let (without_fragment, fragment) = url
        .split_once('#')
        .map_or((url, None), |(base, fragment)| (base, Some(fragment)));
    let base = without_fragment
        .split_once('?')
        .map_or(without_fragment, |(base, _)| base);
    let query = fields
        .iter()
        .filter(|field| field.enabled && !field.name.text.is_empty())
        .map(|field| {
            format!(
                "{}={}",
                if field.name.text == field.original_name {
                    field.raw_name.clone()
                } else {
                    encode_query_component(&field.name.text)
                },
                if field.value.text == field.original_value {
                    field.raw_value.clone()
                } else {
                    encode_query_component(&field.value.text)
                }
            )
        })
        .collect::<Vec<_>>()
        .join("&");
    let mut result = base.to_string();
    if !query.is_empty() {
        result.push('?');
        result.push_str(&query);
    }
    if let Some(fragment) = fragment {
        result.push('#');
        result.push_str(fragment);
    }
    result
}

pub fn url_with_params(url: &str, path: &[ParamField], query: &[ParamField]) -> String {
    let (without_fragment, fragment) = url
        .split_once('#')
        .map_or((url, None), |(base, fragment)| (base, Some(fragment)));
    let base = without_fragment
        .split_once('?')
        .map_or(without_fragment, |(base, _)| base);
    let mut path_url = base.to_string();
    for field in path {
        let Some(template) = &field.path_template else {
            continue;
        };
        if field.enabled && !field.value.text.is_empty() {
            path_url = path_url.replace(template, &encode_path_component(&field.value.text));
        }
    }
    let query_text = url_with_query_fields("", query)
        .strip_prefix('?')
        .unwrap_or_default()
        .to_string();
    let mut result = path_url;
    if !query_text.is_empty() {
        result.push('?');
        result.push_str(&query_text);
    }
    if let Some(fragment) = fragment {
        result.push('#');
        result.push_str(fragment);
    }
    result
}

pub fn path_fields(url: &str) -> Vec<ParamField> {
    let Some(scheme) = url.find("://") else {
        return Vec::new();
    };
    let authority_start = scheme + 3;
    let path_start = url[authority_start..]
        .find('/')
        .map_or(url.len(), |at| authority_start + at);
    let path = url[path_start..]
        .split(['?', '#'])
        .next()
        .unwrap_or_default();
    path.split('/')
        .filter_map(|segment| {
            if segment.starts_with("{{") && segment.ends_with("}}") {
                return None;
            }
            let (name, template) = if segment.starts_with(':') && segment.len() > 1 {
                (&segment[1..], segment)
            } else if segment.starts_with('{') && segment.ends_with('}') && segment.len() > 2 {
                (&segment[1..segment.len() - 1], segment)
            } else {
                return None;
            };
            Some(ParamField::path(template, name))
        })
        .collect()
}

pub fn remove_path_parameter(url: &str, param: &ParamField) -> String {
    let Some(template) = param.path_template.as_deref() else {
        return url.to_string();
    };
    let path_end = url.find(['?', '#']).unwrap_or(url.len());
    let path = &url[..path_end];
    let Some(scheme_end) = path.find("://").map(|at| at + 3) else {
        return url.to_string();
    };
    let path_start = path[scheme_end..]
        .find('/')
        .map_or(path.len(), |at| scheme_end + at);
    let Some(start) = path[path_start..].find(template).map(|at| path_start + at) else {
        return url.to_string();
    };
    let end = start + template.len();
    let before = &path[..start];
    let after = &path[end..];
    let remove = if after.starts_with('/') {
        start..end + 1
    } else if before.ends_with('/') && start > path_start + 1 {
        start - 1..end
    } else {
        start..end
    };
    let mut result = String::with_capacity(url.len() - (remove.end - remove.start));
    result.push_str(&url[..remove.start]);
    result.push_str(&url[remove.end..]);
    result
}

fn encode_path_component(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn decode_query_component(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'+' {
            decoded.push(b' ');
            at += 1;
        } else if bytes[at] == b'%' && at + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[at + 1]), hex(bytes[at + 2])) {
                decoded.push(high * 16 + low);
                at += 3;
            } else {
                decoded.push(bytes[at]);
                at += 1;
            }
        } else {
            decoded.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn encode_query_component(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn a_round_trip_keeps_headers_auth_and_raw_body() {
        let original = Request {
            headers: vec![KeyValue::new("X-Test", "1")],
            auth: Auth::Bearer {
                token: "secret".into(),
            },
            body: Body::Raw {
                text: "{\"a\":1}".into(),
                content_type: "application/json".into(),
            },
            ..Request::default()
        };
        let rebuilt = Draft::from_request(&original).to_request(&Request::default());
        assert_eq!(rebuilt.headers, original.headers);
        assert_eq!(rebuilt.auth, original.auth);
        assert_eq!(rebuilt.body, original.body);
    }

    #[test]
    fn jwt_cookie_and_digest_round_trip() {
        let cases = [
            Auth::Jwt(Box::new(JwtAuth {
                algorithm: "HS256".into(),
                secret: "s3cret".into(),
                header_json: r#"{"alg":"HS256","typ":"JWT"}"#.into(),
                payload_json: r#"{"sub":"42"}"#.into(),
            })),
            Auth::Cookie {
                value: "session=abc; theme=dark".into(),
            },
            Auth::Digest {
                username: "Mufasa".into(),
                password: "Circle Of Life".into(),
            },
        ];
        for auth in cases {
            let request = Request {
                auth: auth.clone(),
                ..Request::default()
            };
            let rebuilt = Draft::from_request(&request).to_request(&Request::default());
            assert_eq!(rebuilt.auth, auth);
        }
    }

    #[test]
    fn jwt_draft_defaults_to_hs256_and_signs_the_typed_payload() {
        let mut draft = Draft::default();
        draft.auth.kind = AuthKind::Jwt;
        draft.auth.jwt_secret = TextEdit::new("your-256-bit-secret");
        draft.auth.jwt_header = TextEdit::new(r#"{"alg":"HS256","typ":"JWT"}"#);
        draft.auth.jwt_payload =
            TextEdit::new(r#"{"sub":"1234567890","name":"John Doe","iat":1516239022}"#);
        let request = draft.to_request(&Request::default());
        let (name, value) = request.auth.header().unwrap();
        assert_eq!(name, "Authorization");
        assert_eq!(
            value,
            "Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.\
             eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4gRG9lIiwiaWF0IjoxNTE2MjM5MDIyfQ.\
             SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"
        );
    }

    #[test]
    fn form_and_multipart_and_binary_round_trip() {
        let body = Body::Multipart(vec![
            Part {
                name: "field".into(),
                value: PartValue::Text("hello".into()),
                enabled: true,
            },
            Part {
                name: "upload".into(),
                value: PartValue::File {
                    path: PathBuf::from("/tmp/a.png"),
                    filename: None,
                    content_type: None,
                },
                enabled: true,
            },
        ]);
        let draft = Draft::from_request(&Request {
            body: body.clone(),
            ..Request::default()
        });
        assert_eq!(draft.body.mode, BodyMode::Multipart);
        assert!(draft.body.parts[1].file);
        assert_eq!(draft.to_request(&Request::default()).body, body);
    }

    #[test]
    fn blank_rows_are_dropped_when_building_the_request() {
        let mut draft = Draft::default();
        draft.headers.push(Field::new("", "ignored"));
        draft.headers.push(Field::new("X", "kept"));
        let request = draft.to_request(&Request::default());
        assert_eq!(request.headers, vec![KeyValue::new("X", "kept")]);
    }

    #[test]
    fn tab_counts_count_only_the_rows_a_send_would_include() {
        let mut draft = Draft::default();
        draft.headers.push(Field::new("Accept", "application/json"));
        draft.headers.push(Field::new("", "ignored"));
        draft.headers.push(Field {
            enabled: false,
            ..Field::new("X-Off", "1")
        });
        assert_eq!(draft.header_count(), 1);

        draft.params.push(ParamField::new("page", "2"));
        draft.params.push(ParamField::new("", "ignored"));
        draft.params.push(ParamField {
            enabled: false,
            ..ParamField::parsed("off", "x")
        });
        assert_eq!(draft.param_count(), 1);
        assert_eq!(Draft::default().header_count(), 0);
        assert_eq!(Draft::default().param_count(), 0);
    }

    #[test]
    fn raw_json_is_pretty_printed_when_a_request_is_opened() {
        let draft = Draft::from_request(&Request {
            body: Body::Raw {
                text: r#"{"title":"phone","price":9.99}"#.into(),
                content_type: "application/json".into(),
            },
            ..Request::default()
        });
        assert_eq!(
            draft.body.raw.text,
            "{\n  \"title\": \"phone\",\n  \"price\": 9.99\n}"
        );
    }

    #[test]
    fn malformed_raw_json_is_preserved_when_a_request_is_opened() {
        let source = r#"{"title": "unfinished""#;
        let draft = Draft::from_request(&Request {
            body: Body::Raw {
                text: source.into(),
                content_type: "application/json".into(),
            },
            ..Request::default()
        });
        assert_eq!(draft.body.raw.text, source);
        assert_eq!(
            draft.to_request(&Request::default()).body,
            Body::Raw {
                text: source.into(),
                content_type: "application/json".into(),
            }
        );
    }

    #[test]
    fn graphql_payload_opens_as_query_and_variables_and_round_trips() {
        let request = Request {
            body: Body::Raw {
                text: r#"{"query":"query User($id: ID!) { user(id: $id) { name } }","variables":{"id":"42"}}"#.into(),
                content_type: "application/json".into(),
            },
            ..Request::default()
        };
        let draft = Draft::from_request(&request);
        assert_eq!(draft.body.mode, BodyMode::Graphql);
        assert_eq!(
            draft.body.graphql_query.text,
            "query User($id: ID!) { user(id: $id) { name } }"
        );
        assert_eq!(draft.body.graphql_variables.text, "{\"id\":\"42\"}");
        let Body::Raw { text, content_type } = draft.to_request(&request).body else {
            panic!("GraphQL is stored as a JSON request body")
        };
        let payload: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(payload["query"], draft.body.graphql_query.text);
        assert_eq!(payload["variables"]["id"], "42");
        assert_eq!(content_type, "application/json");
    }

    #[test]
    fn invalid_graphql_variables_are_preserved_in_the_draft_and_payload() {
        let request = Request {
            body: Body::Raw {
                text: r#"{"query":"{ user { name } }","variables":"{ invalid"}"#.into(),
                content_type: "application/json".into(),
            },
            ..Request::default()
        };
        let draft = Draft::from_request(&request);
        assert_eq!(draft.body.mode, BodyMode::Graphql);
        assert_eq!(draft.body.graphql_variables.text, "{ invalid");
        let Body::Raw { text, .. } = draft.to_request(&request).body else {
            panic!("GraphQL is stored as a JSON request body")
        };
        let payload: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(payload["variables"], "{ invalid");
    }

    #[test]
    fn query_rows_keep_raw_encoding_and_disabled_values_are_not_sent() {
        let url = "https://example.test/items?name=Ana+Maria&next=%2f%3F#top";
        let mut draft = Draft::from_request(&Request {
            url: url.into(),
            ..Request::default()
        });
        assert_eq!(draft.params[0].name.text, "name");
        assert_eq!(draft.params[0].value.text, "Ana Maria");
        assert_eq!(draft.params[1].value.text, "/?");
        draft.params[0].enabled = false;
        let request = request_with_draft(&Request::default(), &draft, &Method::Get, url);
        assert_eq!(request.url, "https://example.test/items?next=%2f%3F#top");
    }

    #[test]
    fn path_rows_replace_templates_and_encode_the_value() {
        let url = "https://example.test/users/{user_id}?active=true#profile";
        let mut draft = Draft::from_request(&Request {
            url: url.into(),
            ..Request::default()
        });
        assert_eq!(draft.path_params[0].name.text, "user_id");
        draft.path_params[0].value.text = "a/b".into();
        let request = request_with_draft(&Request::default(), &draft, &Method::Get, url);
        assert_eq!(
            request.url,
            "https://example.test/users/a%2Fb?active=true#profile"
        );
    }

    #[test]
    fn removing_a_path_parameter_removes_its_segment_and_keeps_query_and_fragment() {
        let url = "https://example.test/users/:user_id/profile?active=true#top";
        let draft = Draft::from_request(&Request {
            url: url.into(),
            ..Request::default()
        });
        assert_eq!(
            remove_path_parameter(url, &draft.path_params[0]),
            "https://example.test/users/profile?active=true#top"
        );
    }

    #[test]
    fn query_fields_handle_missing_query_empty_pairs_and_valueless_keys() {
        assert!(query_fields("https://x.test/path").is_empty());
        assert!(query_fields("https://x.test/path?").is_empty());
        assert!(query_fields("https://x.test/path#frag").is_empty());
        let fields = query_fields("https://x.test/p?flag&&a=1&b=&c#frag");
        let rows: Vec<_> = fields
            .iter()
            .map(|f| (f.name.text.as_str(), f.value.text.as_str()))
            .collect();
        assert_eq!(rows, [("flag", ""), ("a", "1"), ("b", ""), ("c", "")]);
    }

    #[test]
    fn query_fields_split_only_on_the_first_equals_and_decode_plus_and_percent() {
        let fields = query_fields("https://x.test?jwt=a%3Db%3Dc&q=hello+world&raw=%zz");
        assert_eq!(fields[0].value.text, "a=b=c");
        assert_eq!(fields[1].value.text, "hello world");
        assert_eq!(
            fields[2].value.text, "%zz",
            "invalid escapes are left as typed, never dropped"
        );
    }

    #[test]
    fn url_with_query_fields_rebuilds_enabled_rows_and_keeps_fragment() {
        let url = "https://x.test/p?a=1#top";
        let mut fields = query_fields(url);
        fields.push(ParamField::new("b", "two words"));
        fields.push(ParamField {
            enabled: false,
            ..ParamField::parsed("off", "x")
        });
        assert_eq!(
            url_with_query_fields(url, &fields),
            "https://x.test/p?a=1&b=two%20words#top"
        );
    }

    #[test]
    fn unchanged_query_values_keep_their_original_encoding() {
        let url = "https://x.test/p?q=a+b%2Fc";
        let fields = query_fields(url);
        assert_eq!(url_with_query_fields(url, &fields), url);
    }

    #[test]
    fn removing_every_query_row_drops_the_question_mark() {
        let url = "https://x.test/p?a=1&b=2";
        assert_eq!(url_with_query_fields(url, &[]), "https://x.test/p");
    }

    #[test]
    fn path_fields_recognize_colon_and_brace_templates_and_skip_variables() {
        let url = "https://x.test:8443/a/:id/b/{slug}/{{collection}}/plain";
        let names: Vec<_> = path_fields(url)
            .iter()
            .map(|field| field.name.text.clone())
            .collect();
        assert_eq!(names, ["id", "slug"]);
        assert!(path_fields("mailto:a@b.test").is_empty());
        assert!(path_fields("https://x.test").is_empty());
    }

    #[test]
    fn removing_a_middle_or_trailing_path_parameter_leaves_a_clean_url() {
        let middle = "https://x.test/a/:one/b/:two/c?q=1";
        let params = path_fields(middle);
        assert_eq!(
            remove_path_parameter(middle, &params[1]),
            "https://x.test/a/:one/b/c?q=1"
        );
        let trailing = "https://x.test/a/:one";
        let params = path_fields(trailing);
        assert_eq!(
            remove_path_parameter(trailing, &params[0]),
            "https://x.test/a"
        );
        assert_eq!(
            remove_path_parameter(middle, &ParamField::parsed("q", "1")),
            middle,
            "non-path rows never change the url"
        );
    }

    #[test]
    fn sync_params_for_url_only_reparses_when_the_url_changed() {
        let mut draft = Draft::default();
        sync_params_for_url(&mut draft, "https://x.test?page=1");
        assert_eq!(draft.params.len(), 1);
        draft.params[0].value.text = "2".into();
        sync_params_for_url(&mut draft, "https://x.test?page=1");
        assert_eq!(
            draft.params[0].value.text, "2",
            "an edited row survives a no-op sync"
        );
        sync_params_for_url(&mut draft, "https://x.test?page=3&sort=name");
        let rows: Vec<_> = draft.params.iter().map(|f| f.value.text.clone()).collect();
        assert_eq!(rows, ["3", "name"]);
    }

    #[test]
    fn request_with_draft_keeps_a_manually_typed_url_when_params_are_stale() {
        let draft = Draft::default();
        let typed = "https://x.test/typed?a=b";
        let request = request_with_draft(&Request::default(), &draft, &Method::Post, typed);
        assert_eq!(request.url, typed);
        assert_eq!(request.method, Method::Post);
    }

    #[test]
    fn every_auth_kind_round_trips_through_a_draft() {
        let cases = [
            Auth::None,
            Auth::Bearer { token: "t".into() },
            Auth::Basic {
                username: "u".into(),
                password: "p".into(),
            },
            Auth::ApiKey {
                name: "X-Key".into(),
                value: "v".into(),
                location: ApiKeyLocation::Header,
            },
            Auth::ApiKey {
                name: "k".into(),
                value: "v".into(),
                location: ApiKeyLocation::Query,
            },
        ];
        for auth in cases {
            let request = Request {
                auth: auth.clone(),
                ..Request::default()
            };
            let rebuilt = Draft::from_request(&request).to_request(&Request::default());
            assert_eq!(rebuilt.auth, auth);
        }
    }

    #[test]
    fn form_and_binary_bodies_round_trip_through_a_draft() {
        for body in [
            Body::Form(vec![
                KeyValue::new("user", "me"),
                KeyValue {
                    enabled: false,
                    ..KeyValue::new("remember", "1")
                },
            ]),
            Body::Binary {
                path: PathBuf::from("/tmp/a.bin"),
                content_type: Some("application/octet-stream".into()),
            },
            Body::None,
        ] {
            let request = Request {
                body: body.clone(),
                ..Request::default()
            };
            assert_eq!(
                Draft::from_request(&request)
                    .to_request(&Request::default())
                    .body,
                body
            );
        }
    }

    #[test]
    fn to_request_keeps_the_base_name_and_unknown_fields() {
        let base = Request {
            name: "Saved name".into(),
            ..Request::default()
        };
        let request = Draft::default().to_request(&base);
        assert_eq!(request.name, "Saved name");
    }

    #[test]
    fn json_body_formatting_is_skipped_above_the_size_cap() {
        let big = format!(
            r#"{{"blob":"{}"}}"#,
            "x".repeat(crate::theme::request_editor::MAX_BODY_FORMAT_BYTES)
        );
        let draft = Draft::from_request(&Request {
            body: Body::Raw {
                text: big.clone(),
                content_type: "application/json".into(),
            },
            ..Request::default()
        });
        assert_eq!(draft.body.raw.text, big, "huge bodies open verbatim");
    }
}
