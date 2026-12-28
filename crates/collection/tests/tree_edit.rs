use std::fs;
use std::path::Path;

use collection::{
    Collection, Item, ItemKind, duplicate_item, load_collection, load_info, load_request, move_item,
};

fn setup() -> (tempfile::TempDir, Collection) {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in [
        ("opencollection.yml", "info: {name: Shop}\n"),
        ("a.yml", "info: {name: A, seq: 2}\nnote: keep\n"),
        ("b.yml", "info: {name: B, seq: 5}\n"),
        (
            "users/folder.yml",
            "info: {name: Users, seq: 7, color: red}\n",
        ),
        ("users/a.yml", "http: {url: x}\n"),
        ("users/admin/list.yml", "info: {name: List}\n"),
        ("users/admin/data.txt", "data"),
    ] {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let collection = load_collection(dir.path()).unwrap();
    (dir, collection)
}

fn shape(items: &[Item]) -> String {
    let names: Vec<String> = items
        .iter()
        .map(|item| {
            let seq = item.seq.map_or("-".into(), |seq| seq.to_string());
            match &item.kind {
                ItemKind::Folder(children, _) => {
                    format!("{}:{seq}({})", item.name, shape(children))
                }
                ItemKind::Request(_) => format!("{}:{seq}", item.name),
            }
        })
        .collect();
    names.join(" ")
}

fn now(root: &Path) -> String {
    shape(&load_collection(root).unwrap().items)
}

#[test]
fn a_request_can_be_duplicated() {
    let (dir, _) = setup();
    let copy = duplicate_item(&dir.path().join("a.yml"), "A copy").unwrap();
    assert_eq!(copy, dir.path().join("a-copy.yml"));
    let file = load_request(&copy).unwrap();
    assert_eq!(file.other["note"], "keep");
    let info = file.info.unwrap();
    assert_eq!((info.name.as_deref(), info.seq), (Some("A copy"), Some(8)));
    let second = duplicate_item(&dir.path().join("a.yml"), "A copy").unwrap();
    assert_eq!(second, dir.path().join("a-copy-2.yml"));
}

#[test]
fn a_folder_can_be_duplicated() {
    let (dir, _) = setup();
    let copy = duplicate_item(&dir.path().join("users"), "Users copy").unwrap();
    assert_eq!(
        fs::read_to_string(copy.join("admin/data.txt")).unwrap(),
        "data"
    );
    let info = load_info(&copy.join("folder.yml")).unwrap().info.unwrap();
    assert_eq!(info.name.as_deref(), Some("Users copy"));
    assert_eq!(info.other["color"], "red");
    assert_eq!(
        now(dir.path()),
        "A:2 B:5 Users:7(a:- admin:-(List:-)) Users copy:8(a:- admin:-(List:-))"
    );
}

#[test]
fn a_failed_copy_leaves_nothing() {
    let (dir, _) = setup();
    assert!(duplicate_item(&dir.path().join("gone.yml"), "x").is_err());
    fs::write(dir.path().join("users/folder.yml"), "info: [").unwrap();
    assert!(duplicate_item(&dir.path().join("users"), "x").is_err());
    assert!(!dir.path().join("x").exists());
    assert!(!dir.path().join("x.yml").exists());
}

#[test]
fn items_change_places() {
    let (dir, collection) = setup();
    let path = |name: &str| dir.path().join(name);
    let users = fs::read_to_string(path("users/folder.yml")).unwrap();
    collection.shift_item(&path("a.yml"), true).unwrap();
    assert!(now(dir.path()).starts_with("B:2 A:5 Users:7"));
    assert_eq!(fs::read_to_string(path("users/folder.yml")).unwrap(), users);

    let collection = load_collection(dir.path()).unwrap();
    let before = now(dir.path());
    collection.shift_item(&path("b.yml"), false).unwrap();
    collection.shift_item(&path("users"), true).unwrap();
    collection.shift_item(&path("gone.yml"), true).unwrap();
    assert_eq!(now(dir.path()), before);

    collection.shift_item(&path("users"), false).unwrap();
    collection.shift_item(&path("users/admin"), false).unwrap();
    assert_eq!(now(dir.path()), "B:2 Users:5(admin:1(List:-) a:2) A:7");
}

#[test]
fn an_item_moves_to_a_folder() {
    let (dir, collection) = setup();
    let names: Vec<String> = collection
        .folder_paths()
        .into_iter()
        .map(|(_, n)| n)
        .collect();
    assert_eq!(names, ["Shop", "Users", "Users / admin"]);
    let path = |name: &str| dir.path().join(name);
    let moved = move_item(&path("a.yml"), &path("users")).unwrap();
    assert_eq!(moved, path("users/a-2.yml"));
    let moved = move_item(&path("users/admin"), dir.path()).unwrap();
    assert_eq!(moved, path("admin"));
    assert_eq!(now(dir.path()), "B:5 Users:7(A:1 a:-) admin:8(List:-)");
    let error = move_item(&path("users"), &path("users")).unwrap_err();
    assert_eq!(error.to_string(), "A folder cannot move into itself.");
    assert!(move_item(&path("gone.yml"), &path("users")).is_err());
}
