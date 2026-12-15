use std::fmt;
use std::path::PathBuf;

use apix_core::{Auth, Body, KeyValue, Method, Part, Request};

use crate::codec::{URLENCODED, base64_decode, percent_decode, percent_encode};
use crate::multipart::parse_field;
use crate::options::{Occurrence, parse_args};
use crate::tokenizer::{strip_wrappers, tokenize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub request: Request,
    /// User-visible warnings about flags that were ignored or only partly honoured.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    NotCurl,
    MissingUrl,
    InvalidHttpieInput(String),
    UnterminatedQuote(char),
    MissingOptionValue(String),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::NotCurl => f.write_str("not a curl command"),
            ParseError::MissingUrl => f.write_str("the curl command has no URL"),
            ParseError::InvalidHttpieInput(message) => f.write_str(message),
            ParseError::UnterminatedQuote(quote) => write!(f, "unterminated {quote} quote"),
            ParseError::MissingOptionValue(option) => write!(f, "option {option} needs a value"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Cheap check for the URL bar's paste handler: does this text start like a curl command?
pub fn looks_like_curl(input: &str) -> bool {
    let text = strip_wrappers(input);
    let first_word_end = text.find(char::is_whitespace).unwrap_or(text.len());
    is_curl_program(&text[..first_word_end]) && first_word_end < text.len()
}

fn is_curl_program(word: &str) -> bool {
    let program = word
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(word)
        .to_ascii_lowercase();
    program == "curl" || program == "curl.exe"
}

pub fn parse(input: &str) -> Result<Parsed, ParseError> {
    let tokens = tokenize(input)?;
    let (program, arguments) = tokens.split_first().ok_or(ParseError::NotCurl)?;
    if crate::httpie::is_httpie_program(program) {
        return crate::httpie::parse_httpie(arguments);
    }
    if !is_curl_program(program) {
        return Err(ParseError::NotCurl);
    }
    let mut notes = Vec::new();
    let args = parse_args(arguments, &mut notes)?;
    if args.stopped_at_next {
        notes.push("only the first request of a `--next` chain was imported".to_string());
    }

    let mut draft = Draft::default();
    for occurrence in &args.occurrences {
        draft.apply(occurrence, &mut notes);
    }

    let mut positionals = args.positionals.into_iter();
    let url = draft
        .url
        .take()
        .or_else(|| positionals.next())
        .ok_or(ParseError::MissingUrl)?;
    if positionals.next().is_some() {
        notes.push("several URLs were given; only the first was imported".to_string());
    }
    let request = draft.into_request(url, &mut notes);
    Ok(Parsed { request, notes })
}

enum DataSource {
    Text(String),
    File { path: String, binary: bool },
}

#[derive(Default)]
struct Draft {
    method: Option<Method>,
    url: Option<String>,
    headers: Vec<KeyValue>,
    content_type_removed: bool,
    data: Vec<DataSource>,
    json: bool,
    form: Vec<Part>,
    auth: Auth,
    head: bool,
    get: bool,
}

impl Draft {
    fn apply(&mut self, occurrence: &Occurrence, notes: &mut Vec<String>) {
        let value = occurrence.value.as_deref().unwrap_or_default();
        match occurrence.name {
            "request" => self.method = Some(Method::parse(value)),
            "header" => self.add_header(value, notes),
            "data" => self.add_data(value, false),
            "data-binary" => self.add_data(value, true),
            "data-raw" => self.data.push(DataSource::Text(value.to_string())),
            "data-urlencode" => self.add_urlencoded_data(value, notes),
            "json" => {
                self.json = true;
                self.add_data(value, false);
            }
            "form" => self.form.extend(parse_field(value, true, notes)),
            "form-string" => self.form.extend(parse_field(value, false, notes)),
            "user" => self.auth = basic_auth(value, notes),
            "oauth2-bearer" => {
                self.auth = Auth::Bearer {
                    token: value.to_string(),
                }
            }
            "cookie" => self.add_cookie(value, notes),
            "user-agent" => self.headers.push(KeyValue::new("User-Agent", value)),
            "referer" => {
                let referer = value.strip_suffix(";auto").unwrap_or(value);
                self.headers.push(KeyValue::new("Referer", referer));
            }
            "url" => {
                if self.url.is_none() {
                    self.url = Some(value.to_string());
                }
            }
            "head" => self.head = true,
            "get" => self.get = true,
            _ => {}
        }
    }

    fn add_header(&mut self, raw: &str, notes: &mut Vec<String>) {
        if let Some((name, value)) = raw.split_once(':') {
            let name = name.trim();
            let value = value.trim_start();
            if name.is_empty() {
                notes.push(format!("header `{raw}` has no name and was ignored"));
            } else if value.trim().is_empty() {
                self.remove_builtin_header(name, notes);
            } else {
                self.content_type_removed &= !name.eq_ignore_ascii_case("content-type");
                self.headers.push(KeyValue::new(name, value));
            }
        } else if let Some(name) = raw.trim().strip_suffix(';') {
            self.headers.push(KeyValue::new(name.trim(), ""));
        } else {
            notes.push(format!("header `{raw}` is malformed and was ignored"));
        }
    }

    fn remove_builtin_header(&mut self, name: &str, notes: &mut Vec<String>) {
        if name.eq_ignore_ascii_case("content-type") {
            self.content_type_removed = true;
            self.headers
                .retain(|header| !header.name.eq_ignore_ascii_case("content-type"));
        } else {
            notes.push(format!("removing the `{name}` header is not supported"));
        }
    }

    fn add_data(&mut self, value: &str, binary: bool) {
        match value.strip_prefix('@') {
            Some(path) => self.data.push(DataSource::File {
                path: path.to_string(),
                binary,
            }),
            None => self.data.push(DataSource::Text(value.to_string())),
        }
    }

    fn add_urlencoded_data(&mut self, value: &str, notes: &mut Vec<String>) {
        let equals = value.find('=');
        let at = value.find('@');
        match (equals, at) {
            (Some(eq), at) if at.is_none_or(|at| eq < at) => {
                let (name, content) = (&value[..eq], &value[eq + 1..]);
                let encoded = percent_encode(content);
                let text = if name.is_empty() {
                    encoded
                } else {
                    format!("{name}={encoded}")
                };
                self.data.push(DataSource::Text(text));
            }
            (_, Some(_)) => notes.push(format!(
                "`--data-urlencode {value}` reads a file and was ignored"
            )),
            _ => self.data.push(DataSource::Text(percent_encode(value))),
        }
    }

    fn add_cookie(&mut self, value: &str, notes: &mut Vec<String>) {
        if !value.contains('=') {
            notes.push(format!(
                "cookie file `{value}` is not read; cookies were not imported"
            ));
            return;
        }
        match self
            .headers
            .iter_mut()
            .find(|header| header.name.eq_ignore_ascii_case("cookie"))
        {
            Some(existing) => existing.value = format!("{}; {value}", existing.value),
            None => self.headers.push(KeyValue::new("Cookie", value)),
        }
    }

    fn into_request(mut self, url: String, notes: &mut Vec<String>) -> Request {
        self.promote_authorization_header();
        let had_data = !self.data.is_empty() || !self.form.is_empty();
        let (body, url) = self.build_body_and_url(url, notes);
        if self.json
            && !self
                .headers
                .iter()
                .any(|h| h.name.eq_ignore_ascii_case("accept"))
        {
            self.headers
                .push(KeyValue::new("Accept", "application/json"));
        }
        let inferred_method = if self.head {
            Method::Head
        } else if had_data && !self.get {
            Method::Post
        } else {
            Method::Get
        };
        let method = self.method.take().unwrap_or(inferred_method);
        Request {
            name: String::new(),
            method,
            url,
            headers: self.headers,
            auth: self.auth,
            body,
        }
    }

    fn promote_authorization_header(&mut self) {
        if self.auth != Auth::None {
            return;
        }
        let Some(position) = self
            .headers
            .iter()
            .position(|h| h.name.eq_ignore_ascii_case("authorization"))
        else {
            return;
        };
        if let Some(auth) = auth_from_header_value(&self.headers[position].value) {
            self.auth = auth;
            self.headers.remove(position);
        }
    }

    fn build_body_and_url(&mut self, url: String, notes: &mut Vec<String>) -> (Body, String) {
        if !self.form.is_empty() {
            if !self.data.is_empty() {
                notes.push("`--form` and `--data` cannot be combined; the data was ignored".into());
            }
            self.headers
                .retain(|header| !is_multipart_content_type(header));
            return (Body::Multipart(std::mem::take(&mut self.form)), url);
        }
        if let (false, [DataSource::File { path, binary: true }]) = (self.get, self.data.as_slice())
        {
            let path = PathBuf::from(path);
            let content_type = self.take_content_type().filter(|ct| ct != OCTET_STREAM);
            return (Body::Binary { path, content_type }, url);
        }

        let mut texts = Vec::new();
        for source in std::mem::take(&mut self.data) {
            match source {
                DataSource::Text(text) => texts.push(text),
                DataSource::File { path, .. } => notes.push(format!(
                    "body from file `@{path}` is not imported; use --data-binary on its own"
                )),
            }
        }
        if texts.is_empty() {
            return (Body::None, url);
        }
        let separator = if self.json { "" } else { "&" };
        let text = texts.join(separator);
        if self.get {
            return (Body::None, append_query(&url, &text));
        }
        (self.text_body(text), url)
    }

    fn text_body(&mut self, text: String) -> Body {
        let header_content_type = self.take_content_type();
        let content_type = match header_content_type {
            _ if self.json => header_content_type.unwrap_or_else(|| "application/json".into()),
            Some(content_type) => content_type,
            None if self.content_type_removed => String::new(),
            None => URLENCODED.to_string(),
        };
        let pairs = is_urlencoded(&content_type)
            .then(|| parse_form_pairs(&text))
            .flatten();
        match pairs {
            Some(pairs) => Body::Form(pairs),
            None => Body::Raw { text, content_type },
        }
    }

    fn take_content_type(&mut self) -> Option<String> {
        let value = self
            .headers
            .iter()
            .rev()
            .find(|header| header.name.eq_ignore_ascii_case("content-type"))
            .map(|header| header.value.clone());
        self.headers
            .retain(|header| !header.name.eq_ignore_ascii_case("content-type"));
        value
    }
}

const OCTET_STREAM: &str = "application/octet-stream";

fn is_multipart_content_type(header: &KeyValue) -> bool {
    header.name.eq_ignore_ascii_case("content-type")
        && header
            .value
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("multipart/form-data")
}

fn is_urlencoded(content_type: &str) -> bool {
    content_type
        .split(';')
        .next()
        .is_some_and(|essence| essence.trim().eq_ignore_ascii_case(URLENCODED))
}

fn basic_auth(credentials: &str, notes: &mut Vec<String>) -> Auth {
    match credentials.split_once(':') {
        Some((username, password)) => Auth::Basic {
            username: username.to_string(),
            password: password.to_string(),
        },
        None => {
            notes.push(
                "`--user` without a password would prompt in curl; the password is empty".into(),
            );
            Auth::Basic {
                username: credentials.to_string(),
                password: String::new(),
            }
        }
    }
}

fn auth_from_header_value(value: &str) -> Option<Auth> {
    let (scheme, credentials) = value.trim().split_once(char::is_whitespace)?;
    let credentials = credentials.trim();
    if credentials.is_empty() {
        return None;
    }
    if scheme.eq_ignore_ascii_case("bearer") {
        return Some(Auth::Bearer {
            token: credentials.to_string(),
        });
    }
    if scheme.eq_ignore_ascii_case("basic") {
        let decoded = String::from_utf8(base64_decode(credentials)?).ok()?;
        let (username, password) = decoded.split_once(':')?;
        return Some(Auth::Basic {
            username: username.to_string(),
            password: password.to_string(),
        });
    }
    None
}

/// Only text that plainly looks like `a=1&b=2` becomes form rows; JSON or other payloads that
/// happen to contain `=` must stay raw.
fn parse_form_pairs(text: &str) -> Option<Vec<KeyValue>> {
    let looks_structured =
        (text.starts_with('{') && !text.starts_with("{{")) || text.starts_with('[');
    if text.is_empty() || looks_structured || text.contains(['\n', '\r']) {
        return None;
    }
    text.split('&')
        .map(|segment| {
            let (name, value) = segment.split_once('=')?;
            let invalid_name = name.is_empty() || name.contains(['"', '\'', '<', ' ', '\t']);
            (!invalid_name).then(|| KeyValue::new(percent_decode(name), percent_decode(value)))
        })
        .collect()
}

fn append_query(url: &str, query: &str) -> String {
    let (base, fragment) = match url.split_once('#') {
        Some((base, fragment)) => (base, Some(fragment)),
        None => (url, None),
    };
    let separator = if !base.contains('?') {
        "?"
    } else if base.ends_with(['?', '&']) {
        ""
    } else {
        "&"
    };
    let fragment = fragment
        .map(|fragment| format!("#{fragment}"))
        .unwrap_or_default();
    format!("{base}{separator}{query}{fragment}")
}

#[cfg(test)]
mod tests;
