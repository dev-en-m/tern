use std::fs;
use std::path::PathBuf;

use collection::{SaveError, load_collection, load_request, save_request};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn yaml_value(path: &std::path::Path) -> serde_json::Value {
    serde_saphyr::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn save_keeps_every_fixture_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let mut count = 0;
    for entry in fs::read_dir(fixtures().join("requests")).unwrap() {
        let source = entry.unwrap().path();
        let target = dir.path().join(source.file_name().unwrap());
        save_request(&target, &load_request(&source).unwrap()).unwrap();
        assert_eq!(
            yaml_value(&source),
            yaml_value(&target),
            "{}",
            source.display()
        );
        count += 1;
    }
    assert_eq!(count, 9);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 9);
}

#[test]
fn save_writes_an_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("r.yml");
    fs::copy(fixtures().join("requests/json-body.yml"), &path).unwrap();
    let mut file = load_request(&path).unwrap();
    file.http.as_mut().unwrap().url = Some("https://changed.example.com".into());
    save_request(&path, &file).unwrap();
    let again = load_request(&path).unwrap();
    assert_eq!(again, file);
    assert_eq!(
        again.http.unwrap().url.as_deref(),
        Some("https://changed.example.com")
    );
    assert!(again.runtime.unwrap().other.contains_key("scripts"));
}

#[test]
fn save_to_missing_folder_is_an_error_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = load_request(&fixtures().join("requests/info-only.yml")).unwrap();
    let path = dir.path().join("missing/r.yml");
    let err = save_request(&path, &file).unwrap_err();
    assert!(
        matches!(&err, SaveError::Io { path: p, .. } if *p == path),
        "{err:?}"
    );
    assert!(err.to_string().contains("r.yml"));
}

#[test]
fn find_mut_changes_the_tree() {
    let mut collection = load_collection(&fixtures().join("collections/sample")).unwrap();
    let path = fixtures().join("collections/sample/users/get-user.yml");
    collection.find_mut(&path).unwrap().http = None;
    assert!(collection.find(&path).unwrap().http.is_none());
    assert!(collection.find_mut(&fixtures().join("nope.yml")).is_none());
}

#[test]
fn failed_rename_removes_the_temporary_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("r.yml");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("inside"), "x").unwrap();
    let file = load_request(&fixtures().join("requests/info-only.yml")).unwrap();
    assert!(save_request(&path, &file).is_err());
    let names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["r.yml"]);
}
