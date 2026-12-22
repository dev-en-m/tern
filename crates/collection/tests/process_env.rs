use std::fs;

use collection::{RequestFile, load_collection};

fn collection_with(dot_env: Option<&str>) -> (tempfile::TempDir, collection::Collection) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
    if let Some(text) = dot_env {
        fs::write(dir.path().join(".env"), text).unwrap();
    }
    let collection = load_collection(dir.path()).unwrap();
    (dir, collection)
}

#[test]
fn loads_dot_env() {
    let (_dir, collection) = collection_with(Some(
        "# comment\nA=1\nB=\"x # y\"\nexport C=3\nD='single'\nE=\"line1\\nline2\"\n",
    ));
    let env = &collection.process_env;
    assert_eq!(env.get("A").map(String::as_str), Some("1"));
    assert_eq!(env.get("B").map(String::as_str), Some("x # y"));
    assert_eq!(env.get("C").map(String::as_str), Some("3"));
    assert_eq!(env.get("D").map(String::as_str), Some("single"));
    assert_eq!(env.get("E").map(String::as_str), Some("line1\nline2"));
    assert!(collection.errors.is_empty());
}

#[test]
fn no_dot_env_is_not_an_error() {
    let (_dir, collection) = collection_with(None);
    assert!(collection.process_env.is_empty());
    assert!(collection.errors.is_empty());
}

#[test]
fn bad_dot_env_is_reported() {
    let (_dir, collection) = collection_with(Some("A=1\nB=\"open\n"));
    assert_eq!(collection.errors.len(), 1);
    assert!(
        collection.errors[0].to_string().contains(".env"),
        "{}",
        collection.errors[0]
    );
}

#[test]
fn process_env_is_in_the_variables() {
    let (dir, collection) = collection_with(Some("TOKEN=t\n"));
    let request: RequestFile = serde_saphyr::from_str("info:\n  name: r\n").unwrap();
    let variables = collection.variables(&dir.path().join("r.yml"), None, &request);
    assert_eq!(
        variables.get("process.env.TOKEN").map(String::as_str),
        Some("t")
    );
}
