use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use collection::{
    Changes, Collection, Environment, InfoFile, LoadError, RequestFile, Scopes, Variable,
    change_variables, load_collection, variable_values,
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

fn list(text: &str) -> Vec<Variable> {
    serde_saphyr::from_str(text).unwrap()
}

#[test]
fn typed_values_have_their_type() {
    for (value, expected, text) in [
        (json!("5"), json!("5"), "5"),
        (json!(5), json!("5"), "5"),
        (json!({"type": "number", "data": "5"}), json!(5), "5"),
        (json!({"type": "number", "data": "1.0"}), json!(1.0), "1"),
        (json!({"type": "number", "data": "x"}), json!("x"), "x"),
        (
            json!({"type": "boolean", "data": "true"}),
            json!(true),
            "true",
        ),
        (json!({"type": "boolean", "data": "1"}), json!("1"), "1"),
        (
            json!({"type": "object", "data": "{ \"b\": 1, \"a\": [] }"}),
            json!({"b": 1, "a": []}),
            r#"{"b":1,"a":[]}"#,
        ),
        (json!({"type": "object", "data": "[1]"}), json!([1]), "[1]"),
        (json!({"type": "object", "data": ""}), json!(""), ""),
        (
            json!([{"value": "1"}, {"value": {"type": "number", "data": "2"}, "selected": true}]),
            json!(2),
            "2",
        ),
    ] {
        let variable = serde_json::from_value(json!({"name": "v", "value": value})).unwrap();
        let values = variable_values(&[variable]);
        assert_eq!(values["v"], expected);
        let scopes = Scopes {
            runtime: values,
            ..Default::default()
        };
        assert_eq!(scopes.texts()["v"], text);
    }
}

#[test]
fn changes_go_into_the_list_of_variables() {
    let mut variables = list(
        "- {name: a, value: old, description: kept}\n- {name: off, value: x, disabled: true}\n- {name: gone, value: x}\n- {name: gone, disabled: true}\n",
    );
    let changes = [
        ("a", Some(json!(1.5))),
        ("off", Some(json!("on"))),
        ("gone", None),
        ("list", Some(json!([1]))),
        ("no", Some(json!(false))),
        ("nothing", Some(json!(null))),
        ("token", Some(json!("s"))),
    ];
    let changes = changes.map(|(k, v)| (k.to_string(), v)).into();
    change_variables(&mut variables, &changes, &["token".into()].into());
    assert_eq!(
        serde_json::to_value(&variables).unwrap(),
        json!([
            {"name": "a", "value": {"type": "number", "data": "1.5"}, "description": "kept"},
            {"name": "off", "value": "x", "disabled": true},
            {"name": "gone", "disabled": true},
            {"name": "list", "value": {"type": "object", "data": "[\n  1\n]"}},
            {"name": "no", "value": {"type": "boolean", "data": "false"}},
            {"name": "nothing", "value": ""},
            {"name": "off", "value": "on"},
            {"secret": true, "name": "token", "value": "s"},
        ])
    );
}

#[test]
fn collection_variables_are_saved() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("opencollection.yml");
    fs::write(&file, "info:\n  name: T\nextra: kept\n").unwrap();
    let mut collection = load_collection(dir.path()).unwrap();
    let before = fs::metadata(&file).unwrap().modified().unwrap();
    collection.change_variables(&Default::default()).unwrap();
    assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), before);
    assert!(collection.root_file.request.is_none());
    let set = [("n".to_string(), Some(json!(5)))].into();
    collection.change_variables(&set).unwrap();
    let loaded = load_collection(dir.path()).unwrap();
    assert_eq!(loaded.root_file, collection.root_file);
    assert_eq!(loaded.root_file.other["extra"], "kept");
    let scopes = loaded.scopes(&file, None, &RequestFile::default());
    assert_eq!(scopes.collection["n"], 5);
}

#[test]
fn later_changes_replace_earlier_changes() {
    let one = |name: &str, value: Option<Value>| [(name.to_string(), value)].into();
    let mut changes = Changes {
        global: Default::default(),
        runtime: one("a", Some(json!(1))),
        environment: one("a", None),
        collection: one("a", Some(json!(1))),
        iteration: Default::default(),
    };
    changes.extend(Changes {
        global: Default::default(),
        runtime: one("a", None),
        environment: one("a", Some(json!(2))),
        collection: one("b", Some(json!(3))),
        iteration: Default::default(),
    });
    let start = Scopes {
        runtime: [("a".into(), json!(0))].into(),
        ..Default::default()
    };
    let mut scopes = start.clone();
    changes.apply(&mut scopes);
    assert!(scopes.runtime.is_empty());
    assert_eq!(scopes.environment, None);
    assert_eq!(scopes.collection.len(), 2);
    let mut scopes = Scopes {
        environment: Some(Default::default()),
        ..start
    };
    changes.apply(&mut scopes);
    assert_eq!(scopes.environment.unwrap()["a"], 2);
}
