//! On-disk shapes. Independent of core's serde derives so the file format stays stable.

use std::path::PathBuf;

use apix_core::{ApiKeyLocation, Auth, Body, JwtAuth, KeyValue, Method, Part, PartValue, Request};
use serde::{Deserialize, Serialize};

fn enabled_by_default() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

#[derive(Serialize, Deserialize, Default)]
pub(crate) struct FolderFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct RequestFile {
    #[serde(default)]
    name: String,
    #[serde(default = "default_method")]
    method: String,
    #[serde(default)]
    url: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    headers: Vec<KeyValueFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    auth: Option<AuthFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    body: Option<BodyFile>,
}

fn default_method() -> String {
    "GET".to_string()
}

#[derive(Serialize, Deserialize)]
struct KeyValueFile {
    name: String,
    value: String,
    #[serde(default = "enabled_by_default", skip_serializing_if = "is_true")]
    enabled: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum AuthFile {
    None,
    Bearer {
        token: String,
    },
    Basic {
        username: String,
        password: String,
    },
    ApiKey {
        name: String,
        value: String,
        location: LocationFile,
    },
    Jwt {
        algorithm: String,
        secret: String,
        header_json: String,
        payload_json: String,
    },
    Cookie {
        value: String,
    },
    Digest {
        username: String,
        password: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum LocationFile {
    Header,
    Query,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum BodyFile {
    None,
    Raw {
        content_type: String,
        text: String,
    },
    Form {
        fields: Vec<KeyValueFile>,
    },
    Multipart {
        parts: Vec<PartFile>,
    },
    Binary {
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content_type: Option<String>,
    },
}

#[derive(Serialize, Deserialize)]
struct PartFile {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    filename: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    content_type: Option<String>,
    #[serde(default = "enabled_by_default", skip_serializing_if = "is_true")]
    enabled: bool,
}

impl From<&KeyValue> for KeyValueFile {
    fn from(kv: &KeyValue) -> Self {
        Self {
            name: kv.name.clone(),
            value: kv.value.clone(),
            enabled: kv.enabled,
        }
    }
}

impl From<KeyValueFile> for KeyValue {
    fn from(kv: KeyValueFile) -> Self {
        Self {
            name: kv.name,
            value: kv.value,
            enabled: kv.enabled,
        }
    }
}

impl From<&Part> for PartFile {
    fn from(part: &Part) -> Self {
        let base = Self {
            name: part.name.clone(),
            text: None,
            file: None,
            filename: None,
            content_type: None,
            enabled: part.enabled,
        };
        match &part.value {
            PartValue::Text(text) => Self {
                text: Some(text.clone()),
                ..base
            },
            PartValue::File {
                path,
                filename,
                content_type,
            } => Self {
                file: Some(path.clone()),
                filename: filename.clone(),
                content_type: content_type.clone(),
                ..base
            },
        }
    }
}

fn part_from_file(part: PartFile) -> Result<Part, String> {
    let value = match (part.text, part.file) {
        (Some(text), None) => PartValue::Text(text),
        (None, Some(path)) => PartValue::File {
            path,
            filename: part.filename,
            content_type: part.content_type,
        },
        _ => {
            return Err(format!(
                "multipart part '{}' needs exactly one of text or file",
                part.name
            ));
        }
    };
    Ok(Part {
        name: part.name,
        value,
        enabled: part.enabled,
    })
}

fn auth_to_file(auth: &Auth) -> Option<AuthFile> {
    Some(match auth {
        Auth::None => return None,
        Auth::Bearer { token } => AuthFile::Bearer {
            token: token.clone(),
        },
        Auth::Basic { username, password } => AuthFile::Basic {
            username: username.clone(),
            password: password.clone(),
        },
        Auth::ApiKey {
            name,
            value,
            location,
        } => AuthFile::ApiKey {
            name: name.clone(),
            value: value.clone(),
            location: match location {
                ApiKeyLocation::Header => LocationFile::Header,
                ApiKeyLocation::Query => LocationFile::Query,
            },
        },
        Auth::Jwt(spec) => AuthFile::Jwt {
            algorithm: spec.algorithm.clone(),
            secret: spec.secret.clone(),
            header_json: spec.header_json.clone(),
            payload_json: spec.payload_json.clone(),
        },
        Auth::Cookie { value } => AuthFile::Cookie {
            value: value.clone(),
        },
        Auth::Digest { username, password } => AuthFile::Digest {
            username: username.clone(),
            password: password.clone(),
        },
    })
}

impl From<AuthFile> for Auth {
    fn from(auth: AuthFile) -> Self {
        match auth {
            AuthFile::None => Auth::None,
            AuthFile::Bearer { token } => Auth::Bearer { token },
            AuthFile::Basic { username, password } => Auth::Basic { username, password },
            AuthFile::ApiKey {
                name,
                value,
                location,
            } => Auth::ApiKey {
                name,
                value,
                location: match location {
                    LocationFile::Header => ApiKeyLocation::Header,
                    LocationFile::Query => ApiKeyLocation::Query,
                },
            },
            AuthFile::Jwt {
                algorithm,
                secret,
                header_json,
                payload_json,
            } => Auth::Jwt(Box::new(JwtAuth {
                algorithm,
                secret,
                header_json,
                payload_json,
            })),
            AuthFile::Cookie { value } => Auth::Cookie { value },
            AuthFile::Digest { username, password } => Auth::Digest { username, password },
        }
    }
}

fn body_to_file(body: &Body) -> Option<BodyFile> {
    Some(match body {
        Body::None => return None,
        Body::Raw { text, content_type } => BodyFile::Raw {
            content_type: content_type.clone(),
            text: text.clone(),
        },
        Body::Form(fields) => BodyFile::Form {
            fields: fields.iter().map(Into::into).collect(),
        },
        Body::Multipart(parts) => BodyFile::Multipart {
            parts: parts.iter().map(Into::into).collect(),
        },
        Body::Binary { path, content_type } => BodyFile::Binary {
            path: path.clone(),
            content_type: content_type.clone(),
        },
    })
}

fn body_from_file(body: BodyFile) -> Result<Body, String> {
    Ok(match body {
        BodyFile::None => Body::None,
        BodyFile::Raw { content_type, text } => Body::Raw { text, content_type },
        BodyFile::Form { fields } => Body::Form(fields.into_iter().map(Into::into).collect()),
        BodyFile::Multipart { parts } => Body::Multipart(
            parts
                .into_iter()
                .map(part_from_file)
                .collect::<Result<_, _>>()?,
        ),
        BodyFile::Binary { path, content_type } => Body::Binary { path, content_type },
    })
}

impl From<&Request> for RequestFile {
    fn from(request: &Request) -> Self {
        Self {
            name: request.name.clone(),
            method: request.method.as_str().to_string(),
            url: request.url.clone(),
            headers: request.headers.iter().map(Into::into).collect(),
            auth: auth_to_file(&request.auth),
            body: body_to_file(&request.body),
        }
    }
}

impl RequestFile {
    pub(crate) fn into_request(self, fallback_name: &str) -> Result<Request, String> {
        let name = if self.name.trim().is_empty() {
            fallback_name.to_string()
        } else {
            self.name
        };
        Ok(Request {
            name,
            method: Method::parse(&self.method),
            url: self.url,
            headers: self.headers.into_iter().map(Into::into).collect(),
            auth: self.auth.map(Into::into).unwrap_or_default(),
            body: self
                .body
                .map(body_from_file)
                .transpose()?
                .unwrap_or_default(),
        })
    }
}
