use std::fs;
use std::path::{Path, PathBuf};

use apix_core::{
    ApiKeyLocation, Auth, Body, Collection, Item, KeyValue, Method, Part, PartValue, Request,
};
use tempfile::TempDir;

use crate::*;

fn request(name: &str) -> Request {
    Request {
        name: name.into(),
        method: Method::Post,
        url: "https://x.io/a?b=1".into(),
        ..Request::default()
    }
}

fn names(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item {
            Item::Folder { name, .. } => format!("{name}/"),
            Item::Request(request) => request.name.clone(),
        })
        .collect()
}

fn round_trip(request: Request) {
    let dir = TempDir::new().unwrap();
    save_request(dir.path(), Path::new("r.toml"), &request).unwrap();
    let loaded = load_collection(dir.path()).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.collection.items, vec![Item::Request(request)]);
}

#[test]
fn round_trips_every_body_variant() {
    let json = "{\n  \"a\": [1, 2],\n  \"quote\": \"it's\"\n}\n";
    let bodies = vec![
        Body::None,
        Body::Raw {
            text: json.into(),
            content_type: "application/json".into(),
        },
        Body::Raw {
            text: "one line".into(),
            content_type: String::new(),
        },
        Body::Raw {
            text: "tricky '''\\ \"\"\" \t end\r\nwin".into(),
            content_type: "text/plain".into(),
        },
        Body::Raw {
            text: "\nleading newline".into(),
            content_type: "text/plain".into(),
        },
        Body::Form(vec![
            KeyValue::new("a", "1"),
            KeyValue {
                enabled: false,
                ..KeyValue::new("b", "x y")
            },
        ]),
        Body::Multipart(vec![
            Part {
                name: "t".into(),
                value: PartValue::Text("hello".into()),
                enabled: true,
            },
            Part {
                name: "f".into(),
                value: PartValue::File {
                    path: "/tmp/a.png".into(),
                    filename: Some("pic.png".into()),
                    content_type: Some("image/png".into()),
                },
                enabled: false,
            },
            Part {
                name: "g".into(),
                value: PartValue::File {
                    path: "b.bin".into(),
                    filename: None,
                    content_type: None,
                },
                enabled: true,
            },
        ]),
        Body::Binary {
            path: "/tmp/blob".into(),
            content_type: Some("application/zip".into()),
        },
        Body::Binary {
            path: "blob".into(),
            content_type: None,
        },
    ];
    for body in bodies {
        round_trip(Request {
            body,
            ..request("Body")
        });
    }
}

#[test]
fn round_trips_every_auth_variant_and_headers() {
    let auths = vec![
        Auth::None,
        Auth::Bearer {
            token: "{{token}}".into(),
        },
        Auth::Basic {
            username: "u".into(),
            password: "p\"w".into(),
        },
        Auth::ApiKey {
            name: "X-Key".into(),
            value: "v".into(),
            location: ApiKeyLocation::Header,
        },
        Auth::ApiKey {
            name: "key".into(),
            value: "v".into(),
            location: ApiKeyLocation::Query,
        },
    ];
    for auth in auths {
        round_trip(Request {
            auth,
            headers: vec![
                KeyValue::new("Accept", "*/*"),
                KeyValue {
                    enabled: false,
                    ..KeyValue::new("X", "y")
                },
            ],
            method: Method::Other("PURGE".into()),
            ..request("Auth")
        });
    }
}

#[test]
fn raw_json_body_is_a_readable_multiline_literal() {
    let dir = TempDir::new().unwrap();
    let body = Body::Raw {
        text: "{\n  \"a\": 1\n}\n".into(),
        content_type: "application/json".into(),
    };
    save_request(
        dir.path(),
        Path::new("r.toml"),
        &Request {
            body,
            ..request("R")
        },
    )
    .unwrap();
    let text = fs::read_to_string(dir.path().join("r.toml")).unwrap();
    assert!(text.contains("text = '''\n{\n  \"a\": 1\n}\n'''"), "{text}");
    assert!(text.contains("[[headers]]") || !text.contains("headers"));
}

#[test]
fn missing_optional_fields_use_defaults() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("bare.toml"), "url = \"http://x\"\n").unwrap();
    let loaded = load_collection(dir.path()).unwrap();
    let Item::Request(request) = &loaded.collection.items[0] else {
        panic!()
    };
    assert_eq!(
        (request.name.as_str(), &request.method),
        ("bare", &Method::Get)
    );
}

#[test]
fn collection_name_comes_from_folder_file_or_directory() {
    let dir = TempDir::new().unwrap();
    let named = dir.path().join("my-dir");
    fs::create_dir(&named).unwrap();
    assert_eq!(load_collection(&named).unwrap().collection.name, "my-dir");
    fs::write(named.join("_folder.toml"), "name = \"Pretty Name\"\n").unwrap();
    assert_eq!(
        load_collection(&named).unwrap().collection.name,
        "Pretty Name"
    );
}

#[test]
fn save_collection_round_trips_nested_tree_with_order() {
    let dir = TempDir::new().unwrap();
    let collection = Collection {
        name: "API".into(),
        items: vec![
            Item::Request(request("Zeta")),
            Item::Folder {
                name: "Users & Roles".into(),
                items: vec![
                    Item::Request(request("List")),
                    Item::Folder {
                        name: "Deep".into(),
                        items: vec![],
                    },
                ],
            },
            Item::Request(request("Alpha")),
        ],
    };
    save_collection(dir.path(), &collection).unwrap();
    assert!(dir.path().join("users-roles/list.toml").exists());
    let loaded = load_collection(dir.path()).unwrap();
    assert_eq!(loaded.collection, collection);
    assert_eq!(
        loaded.path_at(&[1, 0]),
        Some(Path::new("users-roles/list.toml"))
    );
    assert_eq!(loaded.path_at(&[2]), Some(Path::new("alpha.toml")));
    assert_eq!(loaded.path_at(&[9]), None);
}

#[test]
fn save_collection_disambiguates_same_names() {
    let dir = TempDir::new().unwrap();
    let collection = Collection {
        name: "C".into(),
        items: vec![
            Item::Request(request("Dup")),
            Item::Request(request("dup")),
            Item::Folder {
                name: "Dup".into(),
                items: vec![],
            },
        ],
    };
    save_collection(dir.path(), &collection).unwrap();
    let loaded = load_collection(dir.path()).unwrap();
    assert_eq!(names(&loaded.collection.items), ["Dup", "dup", "Dup/"]);
}

#[test]
fn unlisted_files_are_appended_alphabetically_after_ordered_ones() {
    let dir = TempDir::new().unwrap();
    for name in ["a", "b", "c", "d"] {
        save_request(
            dir.path(),
            &PathBuf::from(format!("{name}.toml")),
            &request(name),
        )
        .unwrap();
    }
    fs::write(
        dir.path().join("_folder.toml"),
        "order = [\"c\", \"gone\", \"a\"]\n",
    )
    .unwrap();
    let loaded = load_collection(dir.path()).unwrap();
    assert_eq!(names(&loaded.collection.items), ["c", "a", "b", "d"]);
}

#[test]
fn reorder_persists_and_new_requests_join_existing_order() {
    let dir = TempDir::new().unwrap();
    for name in ["a", "b"] {
        create_request(dir.path(), Path::new(""), &request(name)).unwrap();
    }
    reorder(dir.path(), Path::new(""), vec!["b".into(), "a".into()]).unwrap();
    create_request(dir.path(), Path::new(""), &request("Aardvark")).unwrap();
    let loaded = load_collection(dir.path()).unwrap();
    assert_eq!(names(&loaded.collection.items), ["b", "a", "Aardvark"]);
}

#[test]
fn mixed_requests_and_folders_share_one_order_list() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    create_folder(root, Path::new(""), "Users").unwrap();
    create_request(root, Path::new(""), &request("Ping")).unwrap();
    create_folder(root, Path::new(""), "Archive").unwrap();

    reorder(
        root,
        Path::new(""),
        vec!["archive".into(), "ping".into(), "users".into()],
    )
    .unwrap();

    let loaded = load_collection(root).unwrap();
    assert_eq!(
        names(&loaded.collection.items),
        ["Archive/", "Ping", "Users/"]
    );
    assert_eq!(read_order(root), ["archive", "ping", "users"]);
}

#[test]
fn collection_order_defaults_to_the_visible_listing_and_appends_new_ones() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    for name in ["Beta", "Alpha"] {
        fs::create_dir_all(root.join(name)).unwrap();
    }
    assert_eq!(
        collection_order(root).unwrap(),
        ["Alpha", "Beta"],
        "no stored order yet: the alphabetical listing is the visible order"
    );

    set_collection_order(root, vec!["Beta".into(), "Alpha".into()]).unwrap();
    assert_eq!(collection_order(root).unwrap(), ["Beta", "Alpha"]);

    fs::create_dir_all(root.join("Gamma")).unwrap();
    assert_eq!(
        collection_order(root).unwrap(),
        ["Beta", "Alpha", "Gamma"],
        "a new collection lands last"
    );
}

#[test]
fn a_duplicated_collection_sits_after_its_original() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    for name in ["Alpha", "Beta"] {
        save_collection(
            &root.join(name),
            &Collection {
                name: name.into(),
                items: vec![],
            },
        )
        .unwrap();
    }
    set_collection_order(root, vec!["Beta".into(), "Alpha".into()]).unwrap();

    let copy = duplicate_collection(root, "Alpha").unwrap();
    assert_eq!(copy, Path::new("alpha-copy"));
    assert_eq!(
        collection_order(root).unwrap(),
        ["Beta", "Alpha", "alpha-copy"]
    );
}

#[test]
fn renaming_a_collection_keeps_its_place_in_the_workspace_order() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    for name in ["Alpha", "Beta"] {
        save_collection(
            &root.join(name),
            &Collection {
                name: name.into(),
                items: vec![],
            },
        )
        .unwrap();
    }
    set_collection_order(root, vec!["Beta".into(), "Alpha".into()]).unwrap();

    let renamed = rename_collection(root, "Alpha", "Zulu").unwrap();
    assert_eq!(renamed, Path::new("zulu"));
    assert_eq!(collection_order(root).unwrap(), ["Beta", "zulu"]);
}

#[test]
fn create_request_and_folder_handle_collisions() {
    let dir = TempDir::new().unwrap();
    let first = create_request(dir.path(), Path::new(""), &request("Same")).unwrap();
    let second = create_request(dir.path(), Path::new(""), &request("Same")).unwrap();
    let folder = create_folder(dir.path(), Path::new(""), "Same").unwrap();
    let nested = create_request(dir.path(), &folder, &request("Inner")).unwrap();
    assert_eq!(first, Path::new("same.toml"));
    assert_eq!(second, Path::new("same-2.toml"));
    assert_eq!(folder, Path::new("same-3"));
    assert_eq!(nested, Path::new("same-3/inner.toml"));
    let loaded = load_collection(dir.path()).unwrap();
    assert_eq!(names(&loaded.collection.items), ["Same", "Same", "Same/"]);
}

#[test]
fn duplicate_request_preserves_content_and_creates_a_unique_sibling() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let folder = create_folder(root, Path::new(""), "Folder").unwrap();
    let mut original = request("Original");
    original.headers = vec![KeyValue::new("X-Test", "value")];
    original.body = Body::Raw {
        text: r#"{"ok":true}"#.into(),
        content_type: "application/json".into(),
    };
    let source = create_request(root, &folder, &original).unwrap();

    let duplicate = duplicate_request(root, &source).unwrap();
    let second_duplicate = duplicate_request(root, &source).unwrap();

    assert_eq!(duplicate, Path::new("folder/original-copy.toml"));
    assert_eq!(second_duplicate, Path::new("folder/original-copy-2.toml"));
    let loaded = load_collection(root).unwrap();
    let Item::Folder { items, .. } = &loaded.collection.items[0] else {
        panic!()
    };
    let requests: Vec<_> = items
        .iter()
        .map(|item| match item {
            Item::Request(request) => request,
            Item::Folder { .. } => panic!(),
        })
        .collect();
    assert_eq!(requests[0], &original);
    let mut expected_copy = original.clone();
    expected_copy.name = "Original copy".into();
    assert_eq!(requests[1], &expected_copy);
    expected_copy.name = "Original copy 2".into();
    assert_eq!(requests[2], &expected_copy);
}

#[test]
fn duplicate_folder_copies_the_whole_subtree_with_a_unique_name() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let source = create_folder(root, Path::new(""), "Users").unwrap();
    create_request(root, &source, &request("List")).unwrap();
    let nested = create_folder(root, &source, "Admin").unwrap();
    create_request(root, &nested, &request("Ban")).unwrap();

    let copy = duplicate_folder(root, &source).unwrap();
    assert_eq!(copy, Path::new("users-copy"));

    let loaded = load_collection(root).unwrap();
    let names = names(&loaded.collection.items);
    assert_eq!(names, ["Users/", "Users copy/"]);
    let Item::Folder { items, .. } = &loaded.collection.items[1] else {
        panic!()
    };
    let mut inside: Vec<_> = items
        .iter()
        .map(|item| match item {
            Item::Folder { name, .. } => format!("{name}/"),
            Item::Request(request) => request.name.clone(),
        })
        .collect();
    inside.sort();
    assert_eq!(inside, ["Admin/", "List"]);

    let second = duplicate_folder(root, &source).unwrap();
    assert_eq!(second, Path::new("users-copy-2"));
}

#[test]
fn rename_collection_moves_the_directory_and_keeps_its_contents() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let scratch = root.join("Scratch");
    save_collection(
        &scratch,
        &Collection {
            name: "Scratch".into(),
            items: vec![Item::Request(request("Ping"))],
        },
    )
    .unwrap();

    let renamed = rename_collection(root, "Scratch", "Playground").unwrap();
    assert_eq!(renamed, Path::new("playground"));
    assert!(!scratch.exists());
    let loaded = load_collection(&root.join("playground")).unwrap();
    assert_eq!(loaded.collection.name, "Playground");
    assert_eq!(names(&loaded.collection.items), ["Ping"]);
}

#[test]
fn duplicate_collection_copies_the_tree_under_a_unique_copy_name() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let scratch = root.join("Scratch");
    save_collection(
        &scratch,
        &Collection {
            name: "Scratch".into(),
            items: vec![
                Item::Request(request("Ping")),
                Item::Folder {
                    name: "Users".into(),
                    items: vec![Item::Request(request("List"))],
                },
            ],
        },
    )
    .unwrap();

    let first = duplicate_collection(root, "Scratch").unwrap();
    let second = duplicate_collection(root, "Scratch").unwrap();
    assert_eq!(first, Path::new("scratch-copy"));
    assert_eq!(second, Path::new("scratch-copy-2"));

    let loaded = load_collection(&root.join("scratch-copy")).unwrap();
    assert_eq!(loaded.collection.name, "Scratch copy");
    assert_eq!(names(&loaded.collection.items), ["Ping", "Users/"]);
    let Item::Folder { items, .. } = &loaded.collection.items[1] else {
        panic!()
    };
    assert_eq!(names(items), ["List"]);
    assert!(
        load_collection(&scratch).is_ok(),
        "the source collection stays"
    );
}

#[test]
fn duplicate_folder_rejects_request_sources() {
    let dir = TempDir::new().unwrap();
    let file = create_request(dir.path(), Path::new(""), &request("Ping")).unwrap();
    assert!(matches!(
        duplicate_folder(dir.path(), &file),
        Err(StoreError::InvalidPath(_))
    ));
}

#[test]
fn duplicate_request_rejects_non_request_sources() {
    let dir = TempDir::new().unwrap();
    let folder = create_folder(dir.path(), Path::new(""), "Folder").unwrap();
    fs::write(dir.path().join("notes.txt"), "not a request").unwrap();

    assert!(matches!(
        duplicate_request(dir.path(), &folder),
        Err(StoreError::NotARequest(_))
    ));
    assert!(matches!(
        duplicate_request(dir.path(), Path::new("notes.txt")),
        Err(StoreError::NotARequest(_))
    ));
    assert!(matches!(
        duplicate_request(dir.path(), Path::new("missing.toml")),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn malformed_files_become_warnings_and_the_rest_loads() {
    let dir = TempDir::new().unwrap();
    create_request(dir.path(), Path::new(""), &request("Good")).unwrap();
    fs::write(dir.path().join("bad.toml"), "url = [unclosed\n").unwrap();
    fs::write(
        dir.path().join("badpart.toml"),
        "[body]\ntype = \"multipart\"\n[[body.parts]]\nname = \"x\"\n",
    )
    .unwrap();
    fs::create_dir(dir.path().join("sub")).unwrap();
    fs::write(dir.path().join("sub/_folder.toml"), "order = 5\n").unwrap();
    fs::write(dir.path().join("sub/ok.toml"), "name = \"Ok\"\n").unwrap();
    fs::write(dir.path().join("notes.txt"), "ignored").unwrap();
    fs::write(dir.path().join(".hidden.toml"), "ignored").unwrap();
    let loaded = load_collection(dir.path()).unwrap();
    assert_eq!(names(&loaded.collection.items), ["Good", "sub/"]);
    let mut warned: Vec<_> = loaded.warnings.iter().map(|w| w.path.clone()).collect();
    warned.sort();
    assert_eq!(
        warned,
        [
            PathBuf::from("bad.toml"),
            "badpart.toml".into(),
            "sub/_folder.toml".into()
        ]
    );
    let Item::Folder { items, .. } = &loaded.collection.items[1] else {
        panic!()
    };
    assert_eq!(names(items), ["Ok"]);
}

#[test]
fn loading_a_missing_directory_is_an_error() {
    let dir = TempDir::new().unwrap();
    assert!(matches!(
        load_collection(&dir.path().join("nope")),
        Err(StoreError::Io { .. })
    ));
}

#[test]
fn rename_request_updates_name_file_and_order() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    create_request(root, Path::new(""), &request("a")).unwrap();
    create_request(root, Path::new(""), &request("b")).unwrap();
    reorder(root, Path::new(""), vec!["b".into(), "a".into()]).unwrap();
    let new_path = rename(root, Path::new("a.toml"), "Fresh Name").unwrap();
    assert_eq!(new_path, Path::new("fresh-name.toml"));
    assert!(!root.join("a.toml").exists());
    assert_eq!(
        names(&load_collection(root).unwrap().collection.items),
        ["b", "Fresh Name"]
    );
}

#[test]
fn rename_with_same_slug_only_changes_display_name() {
    let dir = TempDir::new().unwrap();
    create_request(dir.path(), Path::new(""), &request("note")).unwrap();
    let path = rename(dir.path(), Path::new("note.toml"), "Note!").unwrap();
    assert_eq!(path, Path::new("note.toml"));
    assert_eq!(
        names(&load_collection(dir.path()).unwrap().collection.items),
        ["Note!"]
    );
}

#[test]
fn rename_avoids_colliding_with_a_sibling() {
    let dir = TempDir::new().unwrap();
    create_request(dir.path(), Path::new(""), &request("one")).unwrap();
    create_request(dir.path(), Path::new(""), &request("two")).unwrap();
    let path = rename(dir.path(), Path::new("two.toml"), "One").unwrap();
    assert_eq!(path, Path::new("one-2.toml"));
}

#[test]
fn rename_folder_keeps_children() {
    let dir = TempDir::new().unwrap();
    let folder = create_folder(dir.path(), Path::new(""), "Old").unwrap();
    create_request(dir.path(), &folder, &request("Inner")).unwrap();
    let renamed = rename(dir.path(), &folder, "New Folder").unwrap();
    assert_eq!(renamed, Path::new("new-folder"));
    let loaded = load_collection(dir.path()).unwrap();
    assert_eq!(names(&loaded.collection.items), ["New Folder/"]);
    assert_eq!(
        loaded.path_at(&[0, 0]),
        Some(Path::new("new-folder/inner.toml"))
    );
}

#[test]
fn move_item_between_folders_updates_orders_and_resolves_collisions() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let folder = create_folder(root, Path::new(""), "F").unwrap();
    let inside = create_request(root, &folder, &request("x")).unwrap();
    let outside = create_request(root, Path::new(""), &request("x")).unwrap();
    reorder(root, &folder, vec!["x".into()]).unwrap();
    let moved = move_item(root, &outside, &folder).unwrap();
    assert_eq!(moved, Path::new("f/x-2.toml"));
    assert!(inside.exists_in(root));
    let back = move_item(root, &inside, Path::new("")).unwrap();
    assert_eq!(back, Path::new("x.toml"));
    let loaded = load_collection(root).unwrap();
    assert_eq!(names(&loaded.collection.items), ["F/", "x"]);
    let Item::Folder { items, .. } = &loaded.collection.items[0] else {
        panic!()
    };
    assert_eq!(names(items), ["x"]);
    assert_eq!(read_order(&root.join("f")), ["x-2"]);
}

trait ExistsIn {
    fn exists_in(&self, root: &Path) -> bool;
}
impl ExistsIn for PathBuf {
    fn exists_in(&self, root: &Path) -> bool {
        root.join(self).exists()
    }
}

fn read_order(dir: &Path) -> Vec<String> {
    let text = fs::read_to_string(dir.join("_folder.toml")).unwrap();
    let value: toml::Value = toml::from_str(&text).unwrap();
    value
        .get("order")
        .and_then(|order| order.as_array())
        .map(|order| {
            order
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn move_folder_into_itself_or_descendant_is_rejected() {
    let dir = TempDir::new().unwrap();
    let outer = create_folder(dir.path(), Path::new(""), "Outer").unwrap();
    let inner = create_folder(dir.path(), &outer, "Inner").unwrap();
    assert!(matches!(
        move_item(dir.path(), &outer, &outer),
        Err(StoreError::MoveIntoSelf(_))
    ));
    assert!(matches!(
        move_item(dir.path(), &outer, &inner),
        Err(StoreError::MoveIntoSelf(_))
    ));
}

#[test]
fn move_folder_moves_children_along() {
    let dir = TempDir::new().unwrap();
    let a = create_folder(dir.path(), Path::new(""), "A").unwrap();
    let b = create_folder(dir.path(), Path::new(""), "B").unwrap();
    create_request(dir.path(), &a, &request("r")).unwrap();
    let moved = move_item(dir.path(), &a, &b).unwrap();
    assert_eq!(moved, Path::new("b/a"));
    assert!(dir.path().join("b/a/r.toml").exists());
}

#[test]
fn move_folder_between_collections_moves_its_files_and_updates_both_orders() {
    let source = TempDir::new().unwrap();
    let dest = TempDir::new().unwrap();
    let a = create_folder(source.path(), Path::new(""), "A").unwrap();
    create_request(source.path(), &a, &request("r")).unwrap();
    let target = create_folder(dest.path(), Path::new(""), "Target").unwrap();
    create_request(dest.path(), &target, &request("keep")).unwrap();
    reorder(dest.path(), &target, vec!["keep".into()]).unwrap();
    reorder(source.path(), Path::new(""), vec!["a".into()]).unwrap();
    reorder(dest.path(), Path::new(""), vec!["target".into()]).unwrap();

    let moved = move_item_between(source.path(), &a, dest.path(), &target).unwrap();

    assert_eq!(moved, Path::new("target/a"));
    assert!(!source.path().join("a").exists());
    assert!(dest.path().join("target/a/r.toml").exists());
    assert!(read_order(source.path()).is_empty());
    assert_eq!(read_order(&dest.path().join("target")), ["keep", "a"]);
}

#[test]
fn moving_a_folder_to_a_sibling_with_the_same_slug_gets_a_counter() {
    let dir = TempDir::new().unwrap();
    let left = create_folder(dir.path(), Path::new(""), "Left").unwrap();
    let right = create_folder(dir.path(), Path::new(""), "Right").unwrap();
    let inside_left = create_folder(dir.path(), &left, "Shared").unwrap();
    create_folder(dir.path(), &right, "Shared").unwrap();

    let moved = move_item(dir.path(), &inside_left, &right).unwrap();

    assert_eq!(moved, Path::new("right/shared-2"));
    assert!(dir.path().join("right/shared").is_dir());
    assert!(dir.path().join("right/shared-2").is_dir());
}

#[test]
fn delete_removes_files_folders_and_order_entries() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let a = create_request(root, Path::new(""), &request("a")).unwrap();
    let folder = create_folder(root, Path::new(""), "f").unwrap();
    create_request(root, &folder, &request("child")).unwrap();
    reorder(root, Path::new(""), vec!["a".into(), "f".into()]).unwrap();
    delete(root, &a).unwrap();
    assert_eq!(read_order(root), ["f"]);
    delete(root, &folder).unwrap();
    assert!(!root.join("f").exists());
    assert!(load_collection(root).unwrap().collection.items.is_empty());
    assert!(matches!(
        delete(root, Path::new("a.toml")),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn paths_cannot_escape_the_collection() {
    let dir = TempDir::new().unwrap();
    assert!(matches!(
        save_request(dir.path(), Path::new("../evil.toml"), &request("x")),
        Err(StoreError::InvalidPath(_))
    ));
    assert!(matches!(
        delete(dir.path(), Path::new("/etc/passwd")),
        Err(StoreError::InvalidPath(_))
    ));
    assert!(matches!(
        delete(dir.path(), Path::new("")),
        Err(StoreError::InvalidPath(_))
    ));
    assert!(matches!(
        save_request(dir.path(), Path::new("noext"), &request("x")),
        Err(StoreError::InvalidPath(_))
    ));
}

#[test]
fn writes_leave_no_temp_files_behind() {
    let dir = TempDir::new().unwrap();
    create_request(dir.path(), Path::new(""), &request("a")).unwrap();
    save_request(dir.path(), Path::new("a.toml"), &request("a2")).unwrap();
    let files: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(files.len(), 1);
}
