use std::fs;
use std::path::Path;

use collection::{
    ItemKind, SaveError, create_collection, create_folder, create_request, load_collection,
    load_request, slug,
};

fn yaml(path: &Path) -> serde_json::Value {
    serde_saphyr::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn new_collection() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = create_collection(dir.path(), "My API").unwrap();
    (dir, root)
}

#[test]
fn slugs() {
    assert_eq!(slug("Create User"), "create-user");
    assert_eq!(slug("  Hello, World!! "), "hello-world");
    assert_eq!(slug("v2 / Über"), "v2-über");
    assert_eq!(slug("***"), "untitled");
}

#[test]
fn new_collection_has_bruno_fields() {
    let (dir, root) = new_collection();
    assert_eq!(root, dir.path().join("my-api"));
    assert_eq!(
        yaml(&root.join("opencollection.yml")),
        serde_json::json!({
            "opencollection": "1.0.0",
            "info": { "name": "My API" },
            "bundled": false,
            "extensions": { "bruno": { "ignore": ["node_modules", ".git"] } }
        })
    );
    let collection = load_collection(&root).unwrap();
    assert_eq!(collection.name(), "My API");
    assert!(collection.items.is_empty());
    assert_eq!(
        create_collection(dir.path(), "My API").unwrap(),
        dir.path().join("my-api-2")
    );
}

#[test]
fn slug_and_duplicate_names() {
    let (_dir, root) = new_collection();
    let first = create_request(&root, "Create User").unwrap();
    let second = create_request(&root, "Create User").unwrap();
    let third = create_request(&root, "Create User").unwrap();
    assert_eq!(first, root.join("create-user.yml"));
    assert_eq!(second, root.join("create-user-2.yml"));
    assert_eq!(third, root.join("create-user-3.yml"));
}

#[test]
fn new_request_loads_with_next_seq() {
    let (_dir, root) = new_collection();
    create_folder(&root, "Users").unwrap();
    let path = create_request(&root, "Health").unwrap();
    let file = load_request(&path).unwrap();
    let info = file.info.as_ref().unwrap();
    assert_eq!(info.name.as_deref(), Some("Health"));
    assert_eq!(info.seq, Some(2));
    assert_eq!(info.other["type"], "http");
    let http = file.http.unwrap();
    assert_eq!(http.method.as_deref(), Some("GET"));
    assert_eq!(http.url.as_deref(), Some(""));
}

#[test]
fn new_folder_loads_with_next_seq() {
    let (_dir, root) = new_collection();
    create_request(&root, "One").unwrap();
    let folder = create_folder(&root, "Admin Tools").unwrap();
    assert_eq!(folder, root.join("admin-tools"));
    assert_eq!(
        yaml(&folder.join("folder.yml")),
        serde_json::json!({ "info": { "name": "Admin Tools", "type": "folder", "seq": 2 } })
    );
    let inner = create_request(&folder, "Stats").unwrap();
    assert_eq!(load_request(&inner).unwrap().info.unwrap().seq, Some(1));
    let collection = load_collection(&root).unwrap();
    let names: Vec<_> = collection.items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["One", "Admin Tools"]);
    assert!(matches!(&collection.items[1].kind, ItemKind::Folder(c, _) if c.len() == 1));
}

#[test]
fn environments_folder_does_not_count_for_seq() {
    let (_dir, root) = new_collection();
    fs::create_dir(root.join("environments")).unwrap();
    fs::write(root.join("environments/dev.yml"), "info:\n  seq: 50\n").unwrap();
    let path = create_request(&root, "A").unwrap();
    assert_eq!(load_request(&path).unwrap().info.unwrap().seq, Some(1));
}

#[test]
fn create_in_missing_folder_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    for result in [
        create_collection(&missing.join("x"), "C"),
        create_folder(&missing, "F"),
        create_request(&missing, "R"),
    ] {
        assert!(matches!(result, Err(SaveError::Io { .. })), "{result:?}");
    }
}
