use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::Auth;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Method {
    #[default]
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
    Other(String),
}

impl Method {
    pub const COMMON: [Method; 7] = [
        Method::Get,
        Method::Post,
        Method::Put,
        Method::Patch,
        Method::Delete,
        Method::Head,
        Method::Options,
    ];

    pub fn parse(raw: &str) -> Method {
        match raw.trim().to_ascii_uppercase().as_str() {
            "GET" => Method::Get,
            "POST" => Method::Post,
            "PUT" => Method::Put,
            "PATCH" => Method::Patch,
            "DELETE" => Method::Delete,
            "HEAD" => Method::Head,
            "OPTIONS" => Method::Options,
            other => Method::Other(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
            Method::Head => "HEAD",
            Method::Options => "OPTIONS",
            Method::Other(name) => name,
        }
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyValue {
    pub name: String,
    pub value: String,
    #[serde(default = "enabled_by_default", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

impl KeyValue {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            enabled: true,
        }
    }
}

fn enabled_by_default() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartValue {
    Text(String),
    File {
        path: PathBuf,
        filename: Option<String>,
        content_type: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub name: String,
    pub value: PartValue,
    #[serde(default = "enabled_by_default", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Body {
    #[default]
    None,
    /// Raw text; the content type is a hint for editing and the default Content-Type header.
    Raw {
        text: String,
        content_type: String,
    },
    /// application/x-www-form-urlencoded
    Form(Vec<KeyValue>),
    Multipart(Vec<Part>),
    Binary {
        path: PathBuf,
        content_type: Option<String>,
    },
}

impl Body {
    /// Content-Type sent when the user set none. Multipart is left to the client so it can
    /// attach the boundary.
    pub fn default_content_type(&self) -> Option<&str> {
        match self {
            Body::None | Body::Multipart(_) => None,
            Body::Raw { content_type, .. } if content_type.is_empty() => None,
            Body::Raw { content_type, .. } => Some(content_type),
            Body::Form(_) => Some("application/x-www-form-urlencoded"),
            Body::Binary { content_type, .. } => Some(
                content_type
                    .as_deref()
                    .unwrap_or("application/octet-stream"),
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Request {
    pub name: String,
    pub method: Method,
    /// Full URL including the query string; the query editor is a view over it.
    pub url: String,
    pub headers: Vec<KeyValue>,
    pub auth: Auth,
    pub body: Body,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            ..Self::default()
        }
    }

    /// Headers on the wire before the client adds its own: enabled user headers, then auth,
    /// then the body's default Content-Type when the user set none.
    pub fn effective_headers(&self) -> Vec<(String, String)> {
        let mut headers: Vec<(String, String)> = self
            .headers
            .iter()
            .filter(|header| header.enabled && !header.name.trim().is_empty())
            .map(|header| (header.name.clone(), header.value.clone()))
            .collect();
        if let Some(header) = self.auth.header() {
            let taken = headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(&header.0));
            if !taken {
                headers.push(header);
            }
        }
        let has_content_type = headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("content-type"));
        if let (false, Some(content_type)) = (has_content_type, self.body.default_content_type()) {
            headers.push(("Content-Type".to_string(), content_type.to_string()));
        }
        headers
    }

    /// URL with an API key added to the query when the auth asks for it.
    pub fn effective_url(&self) -> String {
        match self.auth.query_param() {
            None => self.url.clone(),
            Some((name, value)) => {
                let (base, fragment) = match self.url.split_once('#') {
                    Some((base, fragment)) => (base, Some(fragment)),
                    None => (self.url.as_str(), None),
                };
                let separator = if !base.contains('?') {
                    "?"
                } else if base.ends_with('?') || base.ends_with('&') {
                    ""
                } else {
                    "&"
                };
                let mut url = format!(
                    "{base}{separator}{}={}",
                    encode_query_component(&name),
                    encode_query_component(&value)
                );
                if let Some(fragment) = fragment {
                    url.push('#');
                    url.push_str(fragment);
                }
                url
            }
        }
    }
}

pub(crate) fn encode_query_component(raw: &str) -> String {
    let mut encoded = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// A node of a collection tree. Collections are folders on disk; this is their in-memory shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Item {
    Folder { name: String, items: Vec<Item> },
    Request(Request),
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Collection {
    pub name: String,
    pub items: Vec<Item>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ApiKeyLocation, Auth};

    #[test]
    fn method_parse_round_trips_and_keeps_custom_verbs() {
        for method in Method::COMMON {
            assert_eq!(Method::parse(method.as_str()), method);
        }
        assert_eq!(Method::parse(" post "), Method::Post);
        assert_eq!(Method::parse("purge"), Method::Other("PURGE".into()));
    }

    #[test]
    fn effective_headers_skip_disabled_and_blank_and_add_auth_and_content_type() {
        let request = Request {
            headers: vec![
                KeyValue::new("Accept", "*/*"),
                KeyValue {
                    enabled: false,
                    ..KeyValue::new("X-Off", "1")
                },
                KeyValue::new(" ", "blank"),
            ],
            auth: Auth::Bearer { token: "t".into() },
            body: Body::Raw {
                text: "{}".into(),
                content_type: "application/json".into(),
            },
            ..Request::default()
        };
        assert_eq!(
            request.effective_headers(),
            vec![
                ("Accept".into(), "*/*".into()),
                ("Authorization".into(), "Bearer t".into()),
                ("Content-Type".into(), "application/json".into()),
            ]
        );
    }

    #[test]
    fn user_headers_win_over_auth_and_body_defaults() {
        let request = Request {
            headers: vec![
                KeyValue::new("authorization", "Custom x"),
                KeyValue::new("content-type", "text/plain"),
            ],
            auth: Auth::Bearer { token: "t".into() },
            body: Body::Form(vec![]),
            ..Request::default()
        };
        assert_eq!(request.effective_headers().len(), 2);
    }

    #[test]
    fn multipart_leaves_content_type_to_the_client() {
        let request = Request {
            body: Body::Multipart(vec![]),
            ..Request::default()
        };
        assert!(request.effective_headers().is_empty());
    }

    #[test]
    fn query_api_key_is_appended_before_the_fragment() {
        let auth = Auth::ApiKey {
            name: "api key".into(),
            value: "a&b".into(),
            location: ApiKeyLocation::Query,
        };
        let cases = [
            ("https://x.io/p", "https://x.io/p?api%20key=a%26b"),
            ("https://x.io/p?a=1", "https://x.io/p?a=1&api%20key=a%26b"),
            ("https://x.io/p?", "https://x.io/p?api%20key=a%26b"),
            ("https://x.io/p#top", "https://x.io/p?api%20key=a%26b#top"),
        ];
        for (url, expected) in cases {
            let request = Request {
                url: url.into(),
                auth: auth.clone(),
                ..Request::default()
            };
            assert_eq!(request.effective_url(), expected);
        }
    }
}
