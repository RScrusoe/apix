use std::path::Path;

use apix_core::{Auth, Body, Collection, Item, KeyValue, PartValue, Request};
use serde_json::{Value, json};

const SCHEMA: &str = "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";

pub(crate) fn collection(collection: &Collection) -> Value {
    document(&collection.name, &collection.items)
}

/// One Postman collection document: any item tree under a name. A folder export, a
/// multi-collection workspace and a flat selection are all this same shape.
pub(crate) fn document(name: &str, entries: &[Item]) -> Value {
    json!({
        "info": {
            "name": name,
            "schema": SCHEMA,
        },
        "item": items(entries),
    })
}

pub(crate) fn requests(name: &str, requests: &[Request]) -> Value {
    let entries: Vec<Item> = requests.iter().cloned().map(Item::Request).collect();
    document(name, &entries)
}

fn items(items: &[Item]) -> Vec<Value> {
    items.iter().map(item).collect()
}

fn item(item: &Item) -> Value {
    match item {
        Item::Folder {
            name,
            items: children,
        } => json!({
            "name": name,
            "item": items(children),
        }),
        Item::Request(request) => json!({
            "name": request.name,
            "request": request_value(request),
        }),
    }
}

fn request_value(request: &Request) -> Value {
    let mut value = json!({
        "method": request.method.as_str(),
        "header": headers(&request.headers),
        "url": request.url,
        "auth": auth(&request.auth),
    });
    if let Some(body) = body(&request.body) {
        value["body"] = body;
    }
    value
}

fn headers(headers: &[KeyValue]) -> Vec<Value> {
    headers
        .iter()
        .map(|header| {
            let mut value = json!({
                "key": header.name,
                "value": header.value,
                "type": "text",
            });
            if !header.enabled {
                value["disabled"] = Value::Bool(true);
            }
            value
        })
        .collect()
}

fn auth(auth: &Auth) -> Value {
    match auth {
        Auth::None => json!({ "type": "noauth" }),
        Auth::Bearer { token } => json!({
            "type": "bearer",
            "bearer": [{ "key": "token", "value": token, "type": "string" }],
        }),
        Auth::Basic { username, password } => json!({
            "type": "basic",
            "basic": [
                { "key": "username", "value": username, "type": "string" },
                { "key": "password", "value": password, "type": "string" },
            ],
        }),
        Auth::ApiKey {
            name,
            value,
            location,
        } => json!({
            "type": "apikey",
            "apikey": [
                { "key": "key", "value": name, "type": "string" },
                { "key": "value", "value": value, "type": "string" },
                {
                    "key": "in",
                    "value": match location {
                        apix_core::ApiKeyLocation::Header => "header",
                        apix_core::ApiKeyLocation::Query => "query",
                    },
                    "type": "string",
                },
            ],
        }),
        // Postman has no cookie or JWT auth type: a JWT is exported as the bearer token it is.
        Auth::Jwt(_) => match auth.header() {
            Some((_, value)) => json!({
                "type": "bearer",
                "bearer": [{
                    "key": "token",
                    "value": value.strip_prefix("Bearer ").unwrap_or(&value),
                    "type": "string",
                }],
            }),
            None => json!({ "type": "noauth" }),
        },
        Auth::Cookie { .. } => json!({ "type": "noauth" }),
        Auth::Digest { username, password } => json!({
            "type": "digest",
            "digest": [
                { "key": "username", "value": username, "type": "string" },
                { "key": "password", "value": password, "type": "string" },
            ],
        }),
    }
}

fn body(body: &Body) -> Option<Value> {
    match body {
        Body::None => None,
        Body::Raw { text, content_type } => Some(json!({
            "mode": "raw",
            "raw": text,
            "options": { "raw": { "language": raw_language(content_type) } },
        })),
        Body::Form(entries) => Some(json!({
            "mode": "urlencoded",
            "urlencoded": key_values(entries),
        })),
        Body::Multipart(parts) => Some(json!({
            "mode": "formdata",
            "formdata": parts.iter().map(|part| {
                let mut entry = match &part.value {
                    PartValue::Text(text) => json!({
                        "key": part.name,
                        "value": text,
                        "type": "text",
                    }),
                    PartValue::File { path, content_type, .. } => {
                        let mut file = json!({
                            "key": part.name,
                            "src": path_text(path),
                            "type": "file",
                        });
                        if let Some(content_type) = content_type {
                            file["contentType"] = Value::String(content_type.clone());
                        }
                        file
                    }
                };
                if !part.enabled {
                    entry["disabled"] = Value::Bool(true);
                }
                entry
            }).collect::<Vec<_>>(),
        })),
        Body::Binary { path, .. } => Some(json!({
            "mode": "file",
            "file": { "src": path_text(path) },
        })),
    }
}

fn key_values(entries: &[KeyValue]) -> Vec<Value> {
    entries
        .iter()
        .map(|entry| {
            let mut value = json!({
                "key": entry.name,
                "value": entry.value,
                "type": "text",
            });
            if !entry.enabled {
                value["disabled"] = Value::Bool(true);
            }
            value
        })
        .collect()
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn raw_language(content_type: &str) -> &'static str {
    let media_type = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match media_type.as_str() {
        "application/json" | "application/ld+json" | "application/problem+json" => "json",
        "application/xml" | "text/xml" => "xml",
        "text/html" => "html",
        "application/javascript" | "text/javascript" => "javascript",
        _ => "text",
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use apix_core::{
        ApiKeyLocation, Auth, Body, Collection, Item, KeyValue, Method, Part, PartValue, Request,
    };
    use serde_json::Value;

    use crate::{export, export_items, export_requests, import};

    #[test]
    fn exports_nested_collection_and_round_trips_supported_request_fields() {
        let collection = Collection {
            name: "Store {{stage}}".into(),
            items: vec![
                Item::Folder {
                    name: "Users".into(),
                    items: vec![
                        Item::Folder {
                            name: "Admin".into(),
                            items: vec![Item::Request(Request {
                                name: "Update {{userId}}".into(),
                                method: Method::Patch,
                                url: "{{baseUrl}}/users/{{userId}}".into(),
                                headers: vec![
                                    KeyValue::new("Content-Type", "application/json"),
                                    KeyValue {
                                        name: "X-Off".into(),
                                        value: "x".into(),
                                        enabled: false,
                                    },
                                ],
                                auth: Auth::Bearer {
                                    token: "{{token}}".into(),
                                },
                                body: Body::Raw {
                                    text: "{\"name\":\"{{name}}\"}".into(),
                                    content_type: "application/json".into(),
                                },
                            })],
                        },
                        Item::Request(Request {
                            name: "Search".into(),
                            method: Method::Get,
                            url: "{{baseUrl}}/search?q={{query}}".into(),
                            auth: Auth::ApiKey {
                                name: "api_key".into(),
                                value: "{{key}}".into(),
                                location: ApiKeyLocation::Query,
                            },
                            ..Request::default()
                        }),
                    ],
                },
                Item::Request(Request {
                    name: "Login".into(),
                    auth: Auth::Basic {
                        username: "{{user}}".into(),
                        password: "{{password}}".into(),
                    },
                    body: Body::Form(vec![
                        KeyValue::new("email", "{{email}}"),
                        KeyValue {
                            name: "disabled".into(),
                            value: "no".into(),
                            enabled: false,
                        },
                    ]),
                    ..Request::default()
                }),
            ],
        };

        let serialized = export(&collection).expect("export should serialize");
        let json: Value = serde_json::from_str(&serialized).expect("valid exported JSON");
        assert_eq!(
            json["info"]["schema"],
            "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
        );
        assert_eq!(
            json["item"][0]["item"][0]["item"][0]["request"]["method"],
            "PATCH"
        );
        assert_eq!(
            json["item"][0]["item"][0]["item"][0]["request"]["url"],
            "{{baseUrl}}/users/{{userId}}"
        );
        assert_eq!(
            json["item"][0]["item"][0]["item"][0]["request"]["auth"]["bearer"][0]["value"],
            "{{token}}"
        );
        assert_eq!(
            json["item"][0]["item"][0]["item"][0]["request"]["body"]["options"]["raw"]["language"],
            "json"
        );
        assert_eq!(
            json["item"][0]["item"][0]["item"][0]["request"]["header"][1]["disabled"],
            true
        );
        assert_eq!(json["item"][1]["request"]["body"]["mode"], "urlencoded");
        assert_eq!(
            json["item"][1]["request"]["body"]["urlencoded"][1]["disabled"],
            true
        );

        let imported = import(&serialized).expect("exported collection should import");
        assert_eq!(imported.collection, collection);
    }

    #[test]
    fn exports_multipart_and_binary_body_modes() {
        let collection = Collection {
            name: "Files".into(),
            items: vec![
                Item::Request(Request {
                    name: "Multipart".into(),
                    body: Body::Multipart(vec![
                        Part {
                            name: "caption".into(),
                            value: PartValue::Text("{{caption}}".into()),
                            enabled: true,
                        },
                        Part {
                            name: "upload".into(),
                            value: PartValue::File {
                                path: PathBuf::from("/tmp/upload.bin"),
                                filename: None,
                                content_type: Some("application/octet-stream".into()),
                            },
                            enabled: false,
                        },
                    ]),
                    ..Request::default()
                }),
                Item::Request(Request {
                    name: "Binary".into(),
                    body: Body::Binary {
                        path: PathBuf::from("/tmp/payload.bin"),
                        content_type: None,
                    },
                    ..Request::default()
                }),
            ],
        };
        let serialized = export(&collection).expect("export should serialize");
        let json: Value = serde_json::from_str(&serialized).expect("valid exported JSON");
        assert_eq!(json["item"][0]["request"]["body"]["mode"], "formdata");
        assert_eq!(
            json["item"][0]["request"]["body"]["formdata"][1]["src"],
            "/tmp/upload.bin"
        );
        assert_eq!(
            json["item"][0]["request"]["body"]["formdata"][1]["disabled"],
            true
        );
        assert_eq!(json["item"][1]["request"]["body"]["mode"], "file");
        assert_eq!(
            json["item"][1]["request"]["body"]["file"]["src"],
            "/tmp/payload.bin"
        );
        let imported = import(&serialized).expect("exported collection should import");
        assert_eq!(imported.collection, collection);
    }

    #[test]
    fn exporting_a_folder_keeps_its_name_and_nesting_on_import() {
        let items = vec![
            Item::Folder {
                name: "Nested".into(),
                items: vec![Item::Request(Request {
                    name: "List".into(),
                    method: Method::Get,
                    url: "{{baseUrl}}/users".into(),
                    headers: vec![KeyValue::new("Accept", "application/json")],
                    ..Request::default()
                })],
            },
            Item::Request(Request {
                name: "Create".into(),
                method: Method::Post,
                url: "{{baseUrl}}/users".into(),
                auth: Auth::Bearer {
                    token: "{{token}}".into(),
                },
                body: Body::Raw {
                    text: "{\"name\":\"{{name}}\"}".into(),
                    content_type: "application/json".into(),
                },
                ..Request::default()
            }),
        ];
        let serialized = export_items("Users", &items).expect("export should serialize");
        let json: Value = serde_json::from_str(&serialized).expect("valid exported JSON");
        assert_eq!(json["info"]["name"], "Users");
        let imported = import(&serialized).expect("exported folder should import");
        assert_eq!(imported.collection.name, "Users");
        assert_eq!(imported.collection.items, items);
    }

    #[test]
    fn exporting_a_selection_round_trips_requests_from_several_collections() {
        let requests = vec![
            Request {
                name: "From Store".into(),
                method: Method::Put,
                url: "{{shop}}/cart".into(),
                auth: Auth::Basic {
                    username: "{{user}}".into(),
                    password: "{{password}}".into(),
                },
                body: Body::Form(vec![KeyValue::new("sku", "{{sku}}")]),
                ..Request::default()
            },
            Request {
                name: "From Admin".into(),
                method: Method::Delete,
                url: "{{admin}}/users/{{userId}}".into(),
                headers: vec![KeyValue {
                    name: "X-Off".into(),
                    value: "x".into(),
                    enabled: false,
                }],
                ..Request::default()
            },
        ];
        let serialized = export_requests("Selection", &requests).expect("export should serialize");
        let imported = import(&serialized).expect("exported selection should import");
        assert_eq!(imported.collection.name, "Selection");
        assert_eq!(
            imported.collection.items,
            requests.into_iter().map(Item::Request).collect::<Vec<_>>()
        );
    }
}
