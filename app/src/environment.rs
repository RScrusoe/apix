//! Named variable sets stored beside, but separately from, saved collections.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::Path;

use apix_core::{Auth, Body, PartValue, Request};
use rune::TextEdit;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvironmentSet {
    pub active: Option<String>,
    pub environments: Vec<Environment>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Environment {
    pub name: String,
    pub variables: Vec<Variable>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variable {
    pub name: String,
    pub value: String,
    /// A switched-off variable keeps its row but is not expanded into requests.
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    /// A secret is masked in the editor until revealed, and never shown in snapshots.
    #[serde(default)]
    pub secret: bool,
}

fn enabled_by_default() -> bool {
    true
}

impl Default for Variable {
    fn default() -> Self {
        Self {
            name: String::new(),
            value: String::new(),
            enabled: true,
            secret: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpandedRequest {
    pub request: Request,
    pub unresolved: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct VariableEdit {
    pub name: TextEdit,
    pub value: TextEdit,
    pub enabled: bool,
    pub secret: bool,
    /// UI only: a secret shown in the clear while toggled. Never persisted.
    pub revealed: bool,
}

impl VariableEdit {
    pub fn from_variable(variable: &Variable) -> Self {
        Self {
            name: TextEdit::new(&variable.name),
            value: TextEdit::new(&variable.value),
            enabled: variable.enabled,
            secret: variable.secret,
            revealed: false,
        }
    }

    pub fn to_variable(&self) -> Variable {
        Variable {
            name: self.name.text.clone(),
            value: self.value.text.clone(),
            enabled: self.enabled,
            secret: self.secret,
        }
    }
}

impl EnvironmentSet {
    /// A missing file is an empty workspace environment set; malformed data is reported.
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let serialized = toml::to_string_pretty(self).map_err(io::Error::other)?;
        fs::write(path, serialized)
    }

    pub fn active_variables(&self) -> BTreeMap<String, String> {
        self.active
            .as_deref()
            .and_then(|active| self.environments.iter().find(|env| env.name == active))
            .map(|environment| {
                environment
                    .variables
                    .iter()
                    .filter(|variable| variable.enabled)
                    .map(|variable| (variable.name.clone(), variable.value.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Values of the active environment's enabled secret variables, for redaction.
    pub fn secret_values(&self) -> Vec<String> {
        self.active
            .as_deref()
            .and_then(|active| self.environments.iter().find(|env| env.name == active))
            .map(|environment| {
                environment
                    .variables
                    .iter()
                    .filter(|variable| {
                        variable.enabled && variable.secret && !variable.value.is_empty()
                    })
                    .map(|variable| variable.value.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
}

pub fn expand_request(request: &Request, variables: &BTreeMap<String, String>) -> ExpandedRequest {
    let mut expanded = request.clone();
    let mut unresolved = BTreeSet::new();
    expand_request_fields(&mut expanded, variables, &mut unresolved);
    ExpandedRequest {
        request: expanded,
        unresolved: unresolved.into_iter().collect(),
    }
}

fn expand_request_fields(
    request: &mut Request,
    variables: &BTreeMap<String, String>,
    unresolved: &mut BTreeSet<String>,
) {
    expand_in_place(&mut request.url, variables, unresolved);
    for header in &mut request.headers {
        expand_in_place(&mut header.name, variables, unresolved);
        expand_in_place(&mut header.value, variables, unresolved);
    }
    match &mut request.auth {
        Auth::None => {}
        Auth::Bearer { token } => expand_in_place(token, variables, unresolved),
        Auth::Basic { username, password } => {
            expand_in_place(username, variables, unresolved);
            expand_in_place(password, variables, unresolved);
        }
        Auth::ApiKey { name, value, .. } => {
            expand_in_place(name, variables, unresolved);
            expand_in_place(value, variables, unresolved);
        }
        Auth::Jwt(spec) => {
            expand_in_place(&mut spec.secret, variables, unresolved);
            expand_in_place(&mut spec.header_json, variables, unresolved);
            expand_in_place(&mut spec.payload_json, variables, unresolved);
        }
        Auth::Cookie { value } => expand_in_place(value, variables, unresolved),
        Auth::Digest { username, password } => {
            expand_in_place(username, variables, unresolved);
            expand_in_place(password, variables, unresolved);
        }
    }
    match &mut request.body {
        Body::None => {}
        Body::Raw { text, content_type } => {
            expand_in_place(text, variables, unresolved);
            expand_in_place(content_type, variables, unresolved);
        }
        Body::Form(fields) => {
            for field in fields {
                expand_in_place(&mut field.name, variables, unresolved);
                expand_in_place(&mut field.value, variables, unresolved);
            }
        }
        Body::Multipart(parts) => {
            for part in parts {
                expand_in_place(&mut part.name, variables, unresolved);
                match &mut part.value {
                    PartValue::Text(text) => expand_in_place(text, variables, unresolved),
                    PartValue::File {
                        path,
                        filename,
                        content_type,
                    } => {
                        let mut path_text = path.to_string_lossy().into_owned();
                        expand_in_place(&mut path_text, variables, unresolved);
                        *path = path_text.into();
                        if let Some(filename) = filename {
                            expand_in_place(filename, variables, unresolved);
                        }
                        if let Some(content_type) = content_type {
                            expand_in_place(content_type, variables, unresolved);
                        }
                    }
                }
            }
        }
        Body::Binary { path, content_type } => {
            let mut path_text = path.to_string_lossy().into_owned();
            expand_in_place(&mut path_text, variables, unresolved);
            *path = path_text.into();
            if let Some(content_type) = content_type {
                expand_in_place(content_type, variables, unresolved);
            }
        }
    }
}

fn expand_in_place(
    text: &mut String,
    variables: &BTreeMap<String, String>,
    unresolved: &mut BTreeSet<String>,
) {
    if !text.contains("{{") {
        return;
    }
    let source = std::mem::take(text);
    let mut output = String::with_capacity(source.len());
    let mut cursor = 0;
    while let Some(open_offset) = source[cursor..].find("{{") {
        let open = cursor + open_offset;
        output.push_str(&source[cursor..open]);
        let name_start = open + 2;
        let Some(close_offset) = source[name_start..].find("}}") else {
            output.push_str(&source[open..]);
            cursor = source.len();
            break;
        };
        let close = name_start + close_offset;
        let name = &source[name_start..close];
        if name.is_empty() {
            output.push_str("{{}}");
        } else if let Some(value) = variables.get(name) {
            output.push_str(value);
        } else {
            output.push_str(&source[open..close + 2]);
            unresolved.insert(name.to_string());
        }
        cursor = close + 2;
    }
    output.push_str(&source[cursor..]);
    *text = output;
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use apix_core::{ApiKeyLocation, KeyValue, Part, Request};

    use super::*;

    fn variables() -> BTreeMap<String, String> {
        BTreeMap::from([
            ("base".into(), "https://api.example.test".into()),
            ("id".into(), "42".into()),
            ("token".into(), "secret".into()),
            ("user".into(), "ada".into()),
            ("password".into(), "pw".into()),
            ("api_key".into(), "key-1".into()),
            ("value".into(), "v1".into()),
            ("json".into(), "application/json".into()),
            ("form_key".into(), "email".into()),
            ("form_value".into(), "a@example.test".into()),
            ("part".into(), "caption".into()),
            ("caption".into(), "hello".into()),
            ("file".into(), "/tmp/payload.bin".into()),
            ("filename".into(), "payload.bin".into()),
        ])
    }

    #[test]
    fn environment_sets_round_trip_and_missing_files_are_empty() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("environments.toml");
        assert_eq!(
            EnvironmentSet::load(&path).unwrap(),
            EnvironmentSet::default()
        );
        let set = EnvironmentSet {
            active: Some("Local".into()),
            environments: vec![Environment {
                name: "Local".into(),
                variables: vec![Variable {
                    name: "baseUrl".into(),
                    value: "http://127.0.0.1:8080".into(),
                    ..Variable::default()
                }],
            }],
        };
        set.save(&path).unwrap();
        assert_eq!(EnvironmentSet::load(&path).unwrap(), set);
        assert_eq!(set.active_variables()["baseUrl"], "http://127.0.0.1:8080");
    }

    #[test]
    fn secret_values_come_only_from_enabled_secret_variables_of_the_active_environment() {
        let set = EnvironmentSet {
            active: Some("Local".into()),
            environments: vec![
                Environment {
                    name: "Local".into(),
                    variables: vec![
                        Variable {
                            name: "apiKey".into(),
                            value: "secret-token-123".into(),
                            secret: true,
                            enabled: true,
                        },
                        Variable {
                            name: "off".into(),
                            value: "disabled-secret".into(),
                            secret: true,
                            enabled: false,
                        },
                        Variable {
                            name: "base".into(),
                            value: "http://127.0.0.1".into(),
                            secret: false,
                            enabled: true,
                        },
                    ],
                },
                Environment {
                    name: "Other".into(),
                    variables: vec![Variable {
                        name: "other".into(),
                        value: "other-secret".into(),
                        secret: true,
                        enabled: true,
                    }],
                },
            ],
        };
        assert_eq!(set.secret_values(), vec!["secret-token-123".to_string()]);
    }

    #[test]
    fn expands_every_string_request_field_without_mutating_the_saved_request() {
        let request = Request {
            url: "{{base}}/users/{{id}}".into(),
            headers: vec![KeyValue::new("X-{{id}}", "{{value}}")],
            auth: Auth::ApiKey {
                name: "{{api_key}}".into(),
                value: "{{value}}".into(),
                location: ApiKeyLocation::Header,
            },
            body: Body::Multipart(vec![Part {
                name: "{{part}}".into(),
                value: PartValue::File {
                    path: PathBuf::from("{{file}}"),
                    filename: Some("{{filename}}".into()),
                    content_type: Some("{{json}}".into()),
                },
                enabled: true,
            }]),
            ..Request::default()
        };
        let before = request.clone();
        let expanded = expand_request(&request, &variables());
        assert_eq!(request, before);
        assert_eq!(expanded.request.url, "https://api.example.test/users/42");
        assert_eq!(expanded.request.headers[0].name, "X-42");
        assert_eq!(expanded.request.headers[0].value, "v1");
        assert_eq!(
            expanded.request.auth,
            Auth::ApiKey {
                name: "key-1".into(),
                value: "v1".into(),
                location: ApiKeyLocation::Header,
            }
        );
        let Body::Multipart(parts) = expanded.request.body else {
            panic!("multipart should remain multipart")
        };
        assert_eq!(parts[0].name, "caption");
        assert_eq!(
            parts[0].value,
            PartValue::File {
                path: PathBuf::from("/tmp/payload.bin"),
                filename: Some("payload.bin".into()),
                content_type: Some("application/json".into()),
            }
        );
        assert!(expanded.unresolved.is_empty());
    }

    #[test]
    fn expands_bearer_basic_raw_form_and_binary_bodies() {
        let cases = [
            Request {
                auth: Auth::Bearer {
                    token: "{{token}}".into(),
                },
                body: Body::Raw {
                    text: r#"{"id":"{{id}}"}"#.into(),
                    content_type: "{{json}}".into(),
                },
                ..Request::default()
            },
            Request {
                auth: Auth::Basic {
                    username: "{{user}}".into(),
                    password: "{{password}}".into(),
                },
                body: Body::Form(vec![KeyValue::new("{{form_key}}", "{{form_value}}")]),
                ..Request::default()
            },
            Request {
                body: Body::Binary {
                    path: PathBuf::from("{{file}}"),
                    content_type: Some("{{json}}".into()),
                },
                ..Request::default()
            },
        ];
        let raw = expand_request(&cases[0], &variables());
        assert_eq!(
            raw.request.auth,
            Auth::Bearer {
                token: "secret".into()
            }
        );
        assert!(
            matches!(raw.request.body, Body::Raw { ref text, ref content_type }
            if text.contains("42") && content_type == "application/json")
        );
        let form = expand_request(&cases[1], &variables());
        assert_eq!(
            form.request.auth,
            Auth::Basic {
                username: "ada".into(),
                password: "pw".into()
            }
        );
        assert_eq!(
            form.request.body,
            Body::Form(vec![KeyValue::new("email", "a@example.test")])
        );
        let binary = expand_request(&cases[2], &variables());
        assert_eq!(
            binary.request.body,
            Body::Binary {
                path: PathBuf::from("/tmp/payload.bin"),
                content_type: Some("application/json".into()),
            }
        );
    }

    #[test]
    fn unresolved_names_are_reported_once_and_placeholders_remain() {
        let request = Request {
            url: "{{missing}}/{{missing}}/{{other".into(),
            ..Request::default()
        };
        let expanded = expand_request(&request, &BTreeMap::new());
        assert_eq!(expanded.request.url, request.url);
        assert_eq!(expanded.unresolved, vec!["missing"]);
    }

    #[test]
    fn expansion_is_a_single_pass_and_never_re_expands_values() {
        let variables = BTreeMap::from([
            ("outer".into(), "{{inner}}".into()),
            ("inner".into(), "resolved".into()),
        ]);
        let expanded = expand_request(
            &Request {
                url: "{{outer}}".into(),
                ..Request::default()
            },
            &variables,
        );
        assert_eq!(expanded.request.url, "{{inner}}");
        assert!(
            expanded.unresolved.is_empty(),
            "the literal value came from a known variable"
        );
    }

    #[test]
    fn expansion_handles_adjacent_empty_and_unterminated_placeholders() {
        let variables = BTreeMap::from([("a".into(), "1".into()), ("b".into(), "2".into())]);
        let expanded = expand_request(
            &Request {
                url: "{{a}}{{b}}/{{}}/{{open".into(),
                ..Request::default()
            },
            &variables,
        );
        assert_eq!(expanded.request.url, "12/{{}}/{{open");
        assert!(expanded.unresolved.is_empty());
    }

    #[test]
    fn variable_names_are_exact_match_including_spaces_and_case() {
        let variables = BTreeMap::from([("Base".into(), "upper".into())]);
        let expanded = expand_request(
            &Request {
                url: "{{base}}/{{ Base }}/{{Base}}".into(),
                ..Request::default()
            },
            &variables,
        );
        assert_eq!(expanded.request.url, "{{base}}/{{ Base }}/upper");
        assert_eq!(expanded.unresolved, vec![" Base ", "base"]);
    }

    #[test]
    fn a_variable_value_may_be_empty() {
        let variables = BTreeMap::from([("prefix".into(), "".into())]);
        let expanded = expand_request(
            &Request {
                url: "{{prefix}}/users".into(),
                ..Request::default()
            },
            &variables,
        );
        assert_eq!(expanded.request.url, "/users");
        assert!(expanded.unresolved.is_empty());
    }

    #[test]
    fn duplicate_variable_names_resolve_to_the_last_one() {
        let set = EnvironmentSet {
            active: Some("Local".into()),
            environments: vec![Environment {
                name: "Local".into(),
                variables: vec![
                    Variable {
                        name: "host".into(),
                        value: "first".into(),
                        ..Variable::default()
                    },
                    Variable {
                        name: "host".into(),
                        value: "second".into(),
                        ..Variable::default()
                    },
                ],
            }],
        };
        assert_eq!(set.active_variables()["host"], "second");
    }

    #[test]
    fn an_unknown_active_environment_yields_no_variables() {
        let set = EnvironmentSet {
            active: Some("Deleted".into()),
            environments: vec![Environment {
                name: "Local".into(),
                variables: vec![Variable {
                    name: "x".into(),
                    value: "1".into(),
                    ..Variable::default()
                }],
            }],
        };
        assert!(set.active_variables().is_empty());
        assert!(EnvironmentSet::default().active_variables().is_empty());
    }

    #[test]
    fn malformed_environment_files_are_invalid_data_and_save_creates_directories() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("nested/environments.toml");
        EnvironmentSet::default().save(&path).unwrap();
        assert!(path.exists());
        std::fs::write(&path, "not toml [").unwrap();
        let error = EnvironmentSet::load(&path).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn variable_edits_round_trip_text() {
        let variable = Variable {
            name: "base".into(),
            value: "https://x.test".into(),
            ..Variable::default()
        };
        let edit = VariableEdit::from_variable(&variable);
        assert_eq!(edit.to_variable(), variable);
    }
}
