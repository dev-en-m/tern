use std::fs;
use std::path::{Path, PathBuf};

use collection::{
    Environment, MemoryStore, RequestFile, SaveError, SecretStore, Variable, load_collection,
    save_environment, secret_key,
};
use serde_json::{Value, json};

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().map(|e| e.unwrap()) {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn shop() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("shop");
    copy_dir(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/collections/bruno-env"),
        &root,
    );
    (dir, root)
}

fn read(path: &Path) -> Value {
    serde_saphyr::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn variable(name: &str, value: Option<&str>, secret: bool) -> Variable {
    Variable {
        name: Some(name.into()),
        value: value.map(|v| Value::String(v.into())),
        disabled: None,
        secret: secret.then_some(true),
        other: Default::default(),
    }
}

#[test]
fn memory_store_set_get_delete() {
    let store = MemoryStore::default();
    assert_eq!(store.get("a"), None);
    store.set("a", "1").unwrap();
    assert_eq!(store.clone().get("a").as_deref(), Some("1"));
    store.delete("a").unwrap();
    store.delete("a").unwrap();
    assert_eq!(store.get("a"), None);
}

#[test]
fn secret_key_names_collection_environment_and_variable() {
    assert_eq!(
        secret_key(Path::new("/c"), "local", "token"),
        "/c|local|token"
    );
}

#[test]
fn environments_know_their_file_and_secret_flag() {
    let (_dir, root) = shop();
    let collection = load_collection(&root).unwrap();
    let local = collection.environment("local").unwrap();
    assert_eq!(local.path, root.join("environments/local.yml"));
    let token = local
        .variables
        .iter()
        .find(|v| v.name.as_deref() == Some("token"));
    assert_eq!(token.unwrap().secret, Some(true));
}

#[test]
fn secret_values_come_from_store() {
    let (_dir, root) = shop();
    let mut collection = load_collection(&root).unwrap();
    let store = MemoryStore::default();
    store
        .set(&secret_key(&root, "local", "token"), "s3cret")
        .unwrap();
    collection.load_secrets(&store);
    let request: RequestFile = serde_saphyr::from_str("info:\n  name: r\n").unwrap();
    let variables = collection.variables(
        &root.join("r.yml"),
        collection.environment("local"),
        &request,
    );
    assert_eq!(variables.get("token").map(String::as_str), Some("s3cret"));
}

#[test]
fn save_environment_never_writes_secret_values() {
    let (_dir, root) = shop();
    let collection = load_collection(&root).unwrap();
    let mut local = collection.environment("local").unwrap().clone();
    for v in &mut local.variables {
        if v.name.as_deref() == Some("token") {
            v.value = Some(json!("s3cret"));
        }
    }
    local.variables.push(variable("apiKey", Some("k"), true));
    let store = MemoryStore::default();
    save_environment(&root, &local, &store).unwrap();
    let text = fs::read_to_string(&local.path).unwrap();
    assert!(
        !text.contains("s3cret") && !text.contains(": k\n"),
        "{text}"
    );
    assert_eq!(
        store.get(&secret_key(&root, "local", "token")).as_deref(),
        Some("s3cret")
    );
    assert_eq!(
        store.get(&secret_key(&root, "local", "apiKey")).as_deref(),
        Some("k")
    );
    let saved = read(&local.path);
    assert_eq!(saved["color"], json!("#22c55e"));
    assert_eq!(
        saved["variables"][3],
        json!({"secret": true, "name": "token"})
    );
}

#[test]
fn save_environment_round_trips_with_no_change() {
    let (_dir, root) = shop();
    let path = root.join("environments/local.yml");
    let before = read(&path);
    let collection = load_collection(&root).unwrap();
    save_environment(
        &root,
        collection.environment("local").unwrap(),
        &MemoryStore::default(),
    )
    .unwrap();
    assert_eq!(read(&path), before);
}

#[test]
fn removed_or_public_secrets_leave_the_store() {
    let (_dir, root) = shop();
    let collection = load_collection(&root).unwrap();
    let store = MemoryStore::default();
    let key = secret_key(&root, "local", "token");
    store.set(&key, "old").unwrap();
    let mut local = collection.environment("local").unwrap().clone();
    local
        .variables
        .retain(|v| v.name.as_deref() != Some("token"));
    local
        .variables
        .push(variable("token", Some("plain"), false));
    save_environment(&root, &local, &store).unwrap();
    assert_eq!(store.get(&key), None);
    assert!(fs::read_to_string(&local.path).unwrap().contains("plain"));
}

#[test]
fn store_errors_stop_the_save() {
    struct Broken;
    impl SecretStore for Broken {
        fn get(&self, _: &str) -> Option<String> {
            None
        }
        fn set(&self, _: &str, _: &str) -> Result<(), String> {
            Err("locked".into())
        }
        fn delete(&self, _: &str) -> Result<(), String> {
            Err("locked".into())
        }
    }
    let (_dir, root) = shop();
    let collection = load_collection(&root).unwrap();
    let mut local = collection.environment("local").unwrap().clone();
    local.variables.push(variable("apiKey", Some("k"), true));
    let error = save_environment(&root, &local, &Broken).unwrap_err();
    assert!(
        matches!(error, SaveError::Secret(ref m) if m == "locked"),
        "{error}"
    );
    local
        .variables
        .retain(|v| v.name.as_deref() != Some("token") && v.secret.is_none());
    let error = save_environment(&root, &local, &Broken).unwrap_err();
    assert_eq!(error.to_string(), "cannot save a secret value: locked");
}

#[test]
fn new_environment_file_has_no_previous_secrets() {
    let (_dir, root) = shop();
    let environment = Environment {
        name: "staging".into(),
        variables: vec![variable("token", Some("t"), true)],
        path: root.join("environments/staging.yml"),
        other: Default::default(),
    };
    let store = MemoryStore::default();
    save_environment(&root, &environment, &store).unwrap();
    assert_eq!(
        read(&environment.path),
        json!({"name": "staging", "variables": [{"name": "token", "secret": true}]})
    );
    assert_eq!(
        store.get(&secret_key(&root, "staging", "token")).as_deref(),
        Some("t")
    );
}
