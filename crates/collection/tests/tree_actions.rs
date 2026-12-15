use std::fs;
use std::path::Path;

use collection::{SaveError, delete_item, load_collection, load_request, rename_item};
use serde_json::Value;

fn yaml(path: &Path) -> Value {
    serde_saphyr::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn setup() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("opencollection.yml"), "info:\n  name: T\n").unwrap();
    fs::create_dir(root.join("users")).unwrap();
    fs::write(
        root.join("users/folder.yml"),
        "info:\n  name: Users\n  type: folder\n  seq: 3\nrequest:\n  auth: inherit\ndocs: keep\n",
    )
    .unwrap();
    fs::write(
        root.join("users/get-user.yml"),
        "info:\n  name: Get user\n  type: http\n  seq: 2\nhttp:\n  method: GET\n  url: http://x\nruntime:\n  scripts:\n    - type: before-request\n      code: x\n",
    )
    .unwrap();
    fs::write(root.join("users/list.yml"), "info:\n  name: List\n").unwrap();
    fs::create_dir(root.join("plain")).unwrap();
    fs::write(root.join("plain/no-info.yml"), "http:\n  url: http://y\n").unwrap();
    dir
}

#[test]
fn rename_request_writes_name_and_moves_file() {
    let dir = setup();
    let old = dir.path().join("users/get-user.yml");
    let before = yaml(&old);
    let new = rename_item(&old, "Find User").unwrap();
    assert_eq!(new, dir.path().join("users/find-user.yml"));
    assert!(!old.exists());
    let mut after = yaml(&new);
    assert_eq!(after["info"]["name"], "Find User");
    after["info"]["name"] = before["info"]["name"].clone();
    assert_eq!(after, before);
}

#[test]
fn rename_to_the_same_slug_keeps_the_path() {
    let dir = setup();
    let old = dir.path().join("users/get-user.yml");
    assert_eq!(rename_item(&old, "Get User").unwrap(), old);
    assert_eq!(yaml(&old)["info"]["name"], "Get User");
}

#[test]
fn rename_to_a_taken_slug_adds_a_number() {
    let dir = setup();
    let old = dir.path().join("users/get-user.yml");
    let new = rename_item(&old, "List").unwrap();
    assert_eq!(new, dir.path().join("users/list-2.yml"));
}

#[test]
fn rename_request_without_info_adds_it() {
    let dir = setup();
    let new = rename_item(&dir.path().join("plain/no-info.yml"), "Ping").unwrap();
    let file = load_request(&new).unwrap();
    let info = file.info.unwrap();
    assert_eq!(info.name.as_deref(), Some("Ping"));
    assert_eq!(info.other["type"], "http");
}

#[test]
fn rename_folder_updates_folder_yml_and_moves_folder() {
    let dir = setup();
    let old = dir.path().join("users");
    let before = yaml(&old.join("folder.yml"));
    let new = rename_item(&old, "Members").unwrap();
    assert_eq!(new, dir.path().join("members"));
    assert!(new.join("get-user.yml").exists());
    let mut after = yaml(&new.join("folder.yml"));
    assert_eq!(after["info"]["name"], "Members");
    after["info"]["name"] = before["info"]["name"].clone();
    assert_eq!(after, before);
    let collection = load_collection(dir.path()).unwrap();
    assert!(collection.items.iter().any(|i| i.name == "Members"));
}

#[test]
fn rename_folder_without_folder_yml_creates_it() {
    let dir = setup();
    let new = rename_item(&dir.path().join("plain"), "Misc").unwrap();
    let file = yaml(&new.join("folder.yml"));
    assert_eq!(file["info"]["name"], "Misc");
    assert_eq!(file["info"]["type"], "folder");
}

#[test]
fn rename_of_a_broken_file_is_an_error_and_changes_nothing() {
    let dir = setup();
    let broken = dir.path().join("broken.yml");
    fs::write(&broken, "info: [broken\n").unwrap();
    let err = rename_item(&broken, "X").unwrap_err();
    assert!(matches!(err, SaveError::Load(_)), "{err:?}");
    assert!(err.to_string().starts_with("cannot parse"));
    assert_eq!(fs::read_to_string(&broken).unwrap(), "info: [broken\n");
}

#[test]
fn rename_into_a_missing_folder_is_an_error() {
    let dir = setup();
    let gone = dir.path().join("gone");
    fs::create_dir(&gone).unwrap();
    let file = gone.join("r.yml");
    fs::write(&file, "info:\n  name: r\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&gone, fs::Permissions::from_mode(0o500)).unwrap();
    let result = rename_item(&file, "Other");
    fs::set_permissions(&gone, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(result, Err(SaveError::Io { .. })));
}

#[test]
fn delete_removes_files_and_folders() {
    let dir = setup();
    delete_item(&dir.path().join("users/list.yml")).unwrap();
    assert!(!dir.path().join("users/list.yml").exists());
    delete_item(&dir.path().join("users")).unwrap();
    assert!(!dir.path().join("users").exists());
    let err = delete_item(&dir.path().join("users")).unwrap_err();
    assert!(matches!(err, SaveError::Io { .. }));
}
