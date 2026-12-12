use std::path::PathBuf;

use apix_core::{
    ApiKeyLocation, Auth, Body, Collection, Item, KeyValue, Method, Part, PartValue, Request,
};
use apix_postman::{ImportError, Imported, import};

const V21: &str = include_str!("fixtures/v21.json");
const V20: &str = include_str!("fixtures/v20.json");

fn find<'a>(collection: &'a Collection, path: &[&str]) -> &'a Request {
    let mut items = &collection.items;
    for (depth, name) in path.iter().enumerate() {
        let last = depth == path.len() - 1;
        let found = items
            .iter()
            .find(|item| match item {
                Item::Folder { name: n, .. } => n == name && !last,
                Item::Request(r) => r.name == *name && last,
            })
            .unwrap_or_else(|| panic!("{name} not found in {path:?}"));
        match found {
            Item::Folder {
                items: children, ..
            } => items = children,
            Item::Request(request) => return request,
        }
    }
    panic!("path {path:?} ends at a folder")
}

fn v21() -> Imported {
    import(V21).unwrap()
}

fn has_warning(imported: &Imported, needle: &str) -> bool {
    imported.warnings.iter().any(|w| w.contains(needle))
}

#[test]
fn collection_name_variables_and_structure() {
    let imported = v21();
    assert_eq!(imported.collection.name, "Acme Shop API");
    assert_eq!(
        imported.variables,
        vec![
            ("baseUrl".to_string(), "https://api.acme.test".to_string()),
            ("token".to_string(), "abc123".to_string()),
            ("retries".to_string(), "3".to_string()),
        ]
    );
    let names: Vec<_> = imported
        .collection
        .items
        .iter()
        .map(|item| match item {
            Item::Folder { name, .. } => format!("{name}/"),
            Item::Request(r) => r.name.clone(),
        })
        .collect();
    assert_eq!(
        names,
        ["Health", "Catalog/", "Admin/", "Public/", "Bodies/"]
    );
}

#[test]
fn urls_string_raw_and_rebuilt_keep_vars_and_path_variables() {
    let c = v21().collection;
    assert_eq!(find(&c, &["Health"]).url, "{{baseUrl}}/health");
    assert_eq!(
        find(&c, &["Catalog", "List products"]).url,
        "{{baseUrl}}/products?page=1&limit=20"
    );
    assert_eq!(
        find(&c, &["Catalog", "Get product"]).url,
        "https://api.acme.test:8443/products/:id/details?expand=reviews&flag"
    );
}

#[test]
fn headers_keep_disabled_flag() {
    let c = v21().collection;
    assert_eq!(
        find(&c, &["Catalog", "List products"]).headers,
        vec![
            KeyValue::new("Accept", "application/json"),
            KeyValue {
                enabled: false,
                ..KeyValue::new("X-Debug", "1")
            }
        ]
    );
    assert_eq!(find(&c, &["Catalog", "List products"]).method, Method::Get);
}

#[test]
fn raw_body_language_maps_to_content_type() {
    let c = v21().collection;
    let content_type = |path: &[&str]| match &find(&c, path).body {
        Body::Raw { content_type, .. } => content_type.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        content_type(&["Catalog", "Create product"]),
        "application/json"
    );
    assert_eq!(content_type(&["Catalog", "Import XML"]), "application/xml");
    assert_eq!(content_type(&["Catalog", "Raw HTML"]), "text/html");
    assert_eq!(
        content_type(&["Catalog", "Raw JS"]),
        "application/javascript"
    );
    assert_eq!(content_type(&["Catalog", "Raw text"]), "text/plain");
    let Body::Raw { text, .. } = &find(&c, &["Catalog", "Create product"]).body else {
        panic!()
    };
    assert_eq!(text, "{\n  \"name\": \"Widget\",\n  \"price\": 9.99\n}");
    assert_eq!(find(&c, &["Catalog", "Raw text"]).method, Method::Patch);
}

#[test]
fn urlencoded_formdata_and_file_bodies() {
    let c = v21().collection;
    assert_eq!(
        find(&c, &["Bodies", "Login form"]).body,
        Body::Form(vec![
            KeyValue::new("user", "me"),
            KeyValue::new("pass", "{{pw}}"),
            KeyValue {
                enabled: false,
                ..KeyValue::new("remember", "1")
            },
        ])
    );
    assert_eq!(
        find(&c, &["Bodies", "Upload"]).body,
        Body::Multipart(vec![
            Part {
                name: "title".into(),
                value: PartValue::Text("Cat".into()),
                enabled: true
            },
            Part {
                name: "image".into(),
                value: PartValue::File {
                    path: PathBuf::from("/tmp/cat.png"),
                    filename: None,
                    content_type: Some("image/png".into())
                },
                enabled: true
            },
            Part {
                name: "extra".into(),
                value: PartValue::File {
                    path: PathBuf::from("/tmp/a.bin"),
                    filename: None,
                    content_type: None
                },
                enabled: true
            },
            Part {
                name: "draft".into(),
                value: PartValue::Text("yes".into()),
                enabled: false
            },
        ])
    );
    assert_eq!(
        find(&c, &["Bodies", "Binary upload"]).body,
        Body::Binary {
            path: PathBuf::from("/tmp/blob.bin"),
            content_type: None
        }
    );
}

#[test]
fn graphql_becomes_raw_json() {
    let imported = v21();
    let Body::Raw { text, content_type } = &find(&imported.collection, &["Bodies", "GraphQL"]).body
    else {
        panic!()
    };
    assert_eq!(content_type, "application/json");
    let parsed: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(
        parsed["query"],
        "query($id: ID!) {\n  product(id: $id) { name }\n}"
    );
    assert_eq!(parsed["variables"]["id"], "42");

    let Body::Raw { text, .. } = &find(&imported.collection, &["Bodies", "GraphQL bad vars"]).body
    else {
        panic!()
    };
    let parsed: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(parsed["variables"], serde_json::json!({}));
    assert!(has_warning(&imported, "GraphQL variables"));
}

#[test]
fn collection_auth_is_inherited_by_top_level_requests() {
    let c = v21().collection;
    assert_eq!(
        find(&c, &["Health"]).auth,
        Auth::Bearer {
            token: "{{token}}".into()
        }
    );
    assert_eq!(
        find(&c, &["Catalog", "Create product"]).auth,
        Auth::Bearer {
            token: "{{token}}".into()
        }
    );
}

#[test]
fn folder_auth_overrides_and_null_or_missing_request_auth_inherits_it() {
    let c = v21().collection;
    let basic = Auth::Basic {
        username: "admin".into(),
        password: "{{adminPassword}}".into(),
    };
    assert_eq!(find(&c, &["Admin", "Inherits folder basic"]).auth, basic);
    assert_eq!(
        find(&c, &["Admin", "Missing auth also inherits"]).auth,
        basic
    );
    assert_eq!(
        find(&c, &["Admin", "Deeper", "Deep inherits basic"]).auth,
        basic
    );
}

#[test]
fn request_auth_overrides_every_level() {
    let c = v21().collection;
    assert_eq!(find(&c, &["Admin", "Opts out"]).auth, Auth::None);
    assert_eq!(
        find(&c, &["Admin", "Deeper", "Own bearer"]).auth,
        Auth::Bearer {
            token: "own".into()
        }
    );
    assert_eq!(
        find(&c, &["Admin", "Header API key"]).auth,
        Auth::ApiKey {
            name: "X-Api-Key".into(),
            value: "k-1".into(),
            location: ApiKeyLocation::Header
        }
    );
    assert_eq!(
        find(&c, &["Admin", "Query API key"]).auth,
        Auth::ApiKey {
            name: "api_key".into(),
            value: "k-2".into(),
            location: ApiKeyLocation::Query
        }
    );
}

#[test]
fn noauth_folder_stops_inheritance_and_unsupported_auth_warns() {
    let imported = v21();
    assert_eq!(
        find(&imported.collection, &["Public", "Open endpoint"]).auth,
        Auth::None
    );
    assert_eq!(
        find(&imported.collection, &["Public", "OAuth endpoint"]).auth,
        Auth::None
    );
    assert!(has_warning(&imported, "unsupported auth type 'oauth2'"));
}

#[test]
fn scripts_and_dropped_parts_produce_warnings() {
    let imported = v21();
    assert!(has_warning(
        &imported,
        "collection 'Acme Shop API': scripts skipped"
    ));
    assert!(has_warning(&imported, "Create product: scripts skipped"));
    assert!(has_warning(&imported, "List products: disabled query"));
    assert!(has_warning(&imported, "file part 'empty'"));
}

#[test]
fn v20_collection_with_object_style_auth_params_and_string_headers() {
    let imported = import(V20).unwrap();
    let c = &imported.collection;
    assert_eq!(c.name, "Legacy API");
    assert!(imported.variables.is_empty());
    let user = find(c, &["Users", "Get user"]);
    assert_eq!(user.url, "https://legacy.test/users/:id");
    assert_eq!(
        user.auth,
        Auth::Bearer {
            token: "legacy-token".into()
        }
    );
    assert_eq!(
        user.headers,
        vec![
            KeyValue::new("Accept", "application/json"),
            KeyValue::new("X-Trace", "1")
        ]
    );
    assert_eq!(
        find(c, &["Users", "Basic user"]).auth,
        Auth::Basic {
            username: "u".into(),
            password: "p".into()
        }
    );
    assert_eq!(
        find(c, &["Users", "Basic user"]).body,
        Body::Form(vec![KeyValue::new("a", "1")])
    );
    assert_eq!(
        find(c, &["Users", "Basic user"]).url,
        "https://legacy.test/basic"
    );
    assert_eq!(find(c, &["Users", "Digest user"]).auth, Auth::None);
    assert!(has_warning(&imported, "unsupported auth type 'digest'"));
    assert_eq!(
        find(c, &["String request"]).url,
        "https://legacy.test/plain"
    );
    assert_eq!(
        find(c, &["String request"]).auth,
        Auth::Bearer {
            token: "legacy-token".into()
        }
    );
    assert_eq!(
        find(c, &["Query key"]).auth,
        Auth::ApiKey {
            name: "token".into(),
            value: "{{k}}".into(),
            location: ApiKeyLocation::Query
        }
    );
}

#[test]
fn empty_raw_body_is_kept_as_empty_text() {
    let c = import(V20).unwrap().collection;
    assert_eq!(
        find(&c, &["Users", "Get user"]).body,
        Body::Raw {
            text: String::new(),
            content_type: "text/plain".into()
        }
    );
}

#[test]
fn non_postman_json_is_rejected() {
    for json in [
        "{}",
        "[]",
        r#"{"openapi":"3.0.0","info":{"title":"x"},"paths":{}}"#,
        r#"{"info":{"name":"x"}}"#,
    ] {
        assert!(
            matches!(import(json), Err(ImportError::NotPostman(_))),
            "{json}"
        );
    }
}

#[test]
fn invalid_json_and_old_schema_are_errors() {
    assert!(matches!(import("not json"), Err(ImportError::Json(_))));
    let v1 = r#"{"info":{"name":"x","schema":"https://schema.getpostman.com/json/collection/v1.0.0/collection.json"},"item":[]}"#;
    assert!(matches!(
        import(v1),
        Err(ImportError::UnsupportedVersion(_))
    ));
}

#[test]
fn schema_free_minimal_collection_imports() {
    let imported = import(r#"{"info":{"name":"Mini"},"item":[{"name":"x"}]}"#).unwrap();
    assert!(imported.collection.items.is_empty());
    assert!(has_warning(&imported, "neither folder nor request"));
}
