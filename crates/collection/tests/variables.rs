use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use collection::{
    Collection, Environment, InfoFile, LoadError, RequestFile, Variable, load_collection,
};
use serde_json::{Value, json};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/collections")
        .join(name)
}

fn shop() -> Collection {
    load_collection(&fixture("bruno-env")).unwrap()
}

fn round_trip<T: serde::de::DeserializeOwned + serde::Serialize>(path: &Path) {
    let text = fs::read_to_string(path).unwrap();
    let original: Value = serde_saphyr::from_str(&text).unwrap();
    let typed: T = serde_saphyr::from_str(&text).unwrap();
    let saved: Value = serde_saphyr::from_str(&serde_saphyr::to_string(&typed).unwrap()).unwrap();
    assert_eq!(original, saved, "{}", path.display());
}

#[test]
fn environment_round_trip() {
    round_trip::<Environment>(&fixture("bruno-env/environments/local.yml"));
    round_trip::<Environment>(&fixture("bruno-env/environments/production.yml"));
}

#[test]
fn every_fixture_file_round_trips() {
    fn walk(dir: &Path, count: &mut usize) {
        for path in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            let name = path.file_name().unwrap().to_str().unwrap();
            if path.is_dir() {
                walk(&path, count);
                continue;
            }
            match name {
                "broken.yml" => continue,
                "folder.yml" | "opencollection.yml" => round_trip::<InfoFile>(&path),
                _ if path.parent().unwrap().ends_with("environments") => {
                    round_trip::<Environment>(&path)
                }
                _ => round_trip::<RequestFile>(&path),
            }
            *count += 1;
        }
    }
    let mut count = 0;
    walk(&fixture("bruno-env"), &mut count);
    assert_eq!(count, 10);
}

#[test]
fn loads_environments_and_reports_bad_files() {
    let collection = shop();
    let names: Vec<&str> = collection
        .environments
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(names, ["local", "production"]);
    assert!(matches!(
        &collection.errors[..],
        [LoadError::Parse { path, .. }] if *path == fixture("bruno-env/environments/broken.yml")
    ));
    assert!(collection.environment("production").is_some());
    assert!(collection.environment("staging").is_none());
}

#[test]
fn collection_without_environments_folder_has_none() {
    assert!(
        load_collection(&fixture("minimal"))
            .unwrap()
            .environments
            .is_empty()
    );
}

fn variables_of(env: Option<&str>) -> BTreeMap<String, String> {
    let collection = shop();
    let path = fixture("bruno-env/users/get-user.yml");
    let request = collection.find(&path).unwrap().clone();
    collection.variables(&path, env.and_then(|n| collection.environment(n)), &request)
}

#[test]
fn variable_precedence_is_request_folder_environment_collection() {
    let vars = variables_of(Some("local"));
    assert_eq!(vars["user"], "request-user");
    assert_eq!(vars["resource"], "users");
    assert_eq!(vars["baseUrl"], "http://localhost:3000");
    assert_eq!(vars["apiVersion"], "v1");
    let vars = variables_of(None);
    assert_eq!(vars["baseUrl"], "https://collection.example.com");
}

#[test]
fn disabled_and_secret_variables_are_not_used() {
    let vars = variables_of(Some("local"));
    assert!(!vars.contains_key("limit"));
    assert!(!vars.contains_key("token"));
    assert!(!vars.contains_key("unused"));
}

#[test]
fn typed_and_variant_values() {
    let vars = variables_of(Some("production"));
    assert_eq!(vars["limit"], "50");
    assert_eq!(vars["region"], "us");
}

fn variable(value: Value) -> Variable {
    serde_json::from_value(json!({ "name": "v", "value": value })).unwrap()
}

#[test]
fn variable_text_of_each_value_shape() {
    assert_eq!(variable(json!("a")).text().as_deref(), Some("a"));
    assert_eq!(variable(json!(5)).text().as_deref(), Some("5"));
    assert_eq!(variable(json!(true)).text().as_deref(), Some("true"));
    assert_eq!(variable(json!(null)).text(), None);
    assert_eq!(
        variable(json!({ "type": "boolean", "data": "false" }))
            .text()
            .as_deref(),
        Some("false")
    );
    assert_eq!(variable(json!({ "type": "number" })).text(), None);
    assert_eq!(
        variable(json!({ "type": "null", "data": null })).text(),
        None
    );
    assert_eq!(
        variable(json!([{ "title": "A", "value": "a" }, { "title": "B", "value": "b" }]))
            .text()
            .as_deref(),
        Some("a")
    );
    assert_eq!(variable(json!([])).text(), None);
    let unnamed: Variable = serde_json::from_value(json!({ "secret": true })).unwrap();
    assert_eq!(unnamed.text(), None);
}

#[test]
fn request_outside_any_folder_uses_collection_and_environment() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("opencollection.yml"),
        "info:\n  name: T\nrequest:\n  variables:\n    - name: a\n      value: root\n",
    )
    .unwrap();
    fs::write(dir.path().join("r.yml"), "info:\n  name: r\n").unwrap();
    let collection = load_collection(dir.path()).unwrap();
    let path = dir.path().join("r.yml");
    let request = collection.find(&path).unwrap().clone();
    let vars = collection.variables(&path, None, &request);
    assert_eq!(vars["a"], "root");
    assert!(collection.folders(&path).is_empty());
}

#[test]
fn set_text_keeps_the_type_and_the_variants() {
    for (old, new) in [
        (json!(null), json!("x")),
        (json!(5), json!("x")),
        (json!([]), json!("x")),
        (json!({"other": 1}), json!("x")),
        (
            json!({"type": "number", "data": "5"}),
            json!({"type": "number", "data": "x"}),
        ),
        (
            json!([{"title": "a", "value": "1"}, {"title": "b", "value": {"type": "number", "data": "2"}, "selected": true}]),
            json!([{"title": "a", "value": "1"}, {"title": "b", "value": {"type": "number", "data": "x"}, "selected": true}]),
        ),
        (
            json!([{"value": "1"}, {"value": "2"}]),
            json!([{"value": "x"}, {"value": "2"}]),
        ),
    ] {
        let mut variable: Variable = serde_json::from_value(json!({ "name": "v" })).unwrap();
        variable.value = Some(old);
        variable.set_text("x".into());
        assert_eq!(variable.value, Some(new));
        assert_eq!(variable.text().as_deref(), Some("x"));
    }
}
