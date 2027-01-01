use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use collection::{
    Environment, Item, ItemKind, MemoryStore, SecretStore, Variable, create_request,
    import_collection, import_environment, load_collection, secret_key,
};
use serde_json::{Value, json};

struct Broken;

impl SecretStore for Broken {
    fn get(&self, _: &str) -> Option<String> {
        None
    }

    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Err("locked".into())
    }

    fn delete(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

fn environment(name: &str) -> Environment {
    Environment {
        name: name.into(),
        variables: vec![Variable {
            secret: Some(true),
            name: Some("key".into()),
            value: Some("s3".into()),
            disabled: None,
            other: BTreeMap::new(),
        }],
        path: PathBuf::new(),
        other: BTreeMap::new(),
    }
}

fn request(name: &str) -> Value {
    json!({"info": {"name": name, "type": "http"}, "http": {"url": "http://x"}, "examples": [{"name": "E"}]})
}

fn names(items: &[Item]) -> Vec<(&str, &str)> {
    let file = |item: &Item| item.path.file_name().unwrap().to_str().unwrap().len();
    items
        .iter()
        .map(|i| {
            assert!(file(i) < 80);
            let path = i.path.file_name().unwrap().to_str().unwrap();
            (i.name.as_str(), path)
        })
        .collect()
}

#[test]
fn a_document_becomes_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let store = MemoryStore::default();
    let long = "https://example.com/".repeat(20);
    let document = json!({
        "opencollection": "1.0.0",
        "info": {"name": "My Shop"},
        "request": {"headers": [{"name": "A", "value": "b"}]},
        "docs": {"content": "About", "type": "text/markdown"},
        "bundled": true,
        "items": [
            {"info": {"name": "Environments", "type": "folder"}, "request": {"auth": "inherit"}, "items": [
                {"info": {"name": "B", "type": "http", "seq": 2}, "http": {}},
                {"info": {"name": "A", "type": "graphql", "seq": 1}, "graphql": {"url": "http://g"}},
            ]},
            request("Folder"),
            request("../Folder"),
            request(&long),
            {"http": {"url": "http://y"}},
        ],
    });
    let environments = [".Stage/1.", "stage-1", "..", &long].map(environment);
    let root = import_collection(dir.path(), &document, &environments, &store).unwrap();
    assert_eq!(root, dir.path().join("my-shop"));
    let text = fs::read_to_string(root.join("opencollection.yml")).unwrap();
    assert!(text.contains("bundled: false") && !text.contains("items"));
    assert!(text.contains("About") && text.contains("node_modules"));

    let collection = load_collection(&root).unwrap();
    assert!(collection.errors.is_empty());
    assert_eq!(collection.name(), "My Shop");
    let headers = collection.root_file.request.as_ref().unwrap();
    assert_eq!(headers.headers.len(), 1);
    assert_eq!(
        names(&collection.items)[..3],
        [
            ("Environments", "environments-2"),
            ("Folder", "folder-2.yml"),
            ("../Folder", "folder-3.yml"),
        ]
    );
    assert_eq!(collection.items[3].name, long);
    assert_eq!(names(&collection.items)[4], ("Untitled", "untitled.yml"));
    let ItemKind::Folder(children, _) = &collection.items[0].kind else {
        panic!()
    };
    assert_eq!(names(children), [("A", "a.yml"), ("B", "b.yml")]);
    let text = fs::read_to_string(root.join("folder-2.yml")).unwrap();
    assert!(text.contains("examples") && text.contains("seq: 2"));

    let found: Vec<_> = collection.environments.iter().map(|e| &e.name).collect();
    assert_eq!(found[2].len(), 60);
    assert_eq!(
        [found[0], found[1], found[3]],
        ["Environment", "Stage-1", "stage-1 2"]
    );
    let text = fs::read_to_string(&collection.environments[1].path).unwrap();
    assert!(text.contains("key") && !text.contains("s3"));
    let key = secret_key(&root, "Stage-1", "key");
    assert_eq!(store.get(&key).as_deref(), Some("s3"));

    let path = create_request(&root, "Folder").unwrap();
    assert_eq!(path, root.join("folder-4.yml"));
}

#[test]
fn an_error_leaves_no_folder() {
    let dir = tempfile::tempdir().unwrap();
    let store = MemoryStore::default();
    for document in [
        json!({"request": 1}),
        json!({"items": [{"info": 1}]}),
        json!({"items": [{"info": {"type": "folder", "name": 1}}]}),
        json!({"items": [{"info": {"type": "folder"}, "items": [7]}]}),
    ] {
        let result = import_collection(dir.path(), &document, &[], &store);
        assert!(result.is_err(), "{document}");
    }
    let environments = [environment("E")];
    let result = import_collection(dir.path(), &json!({}), &environments, &Broken);
    assert!(result.unwrap_err().to_string().contains("locked"));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    assert!(import_collection(&dir.path().join("none"), &json!({}), &[], &store).is_err());

    let file = dir.path().join("file");
    fs::write(&file, "").unwrap();
    assert!(import_environment(&file, &environment("E"), &store).is_err());
}
