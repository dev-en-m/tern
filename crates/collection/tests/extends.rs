use std::fs;

use collection::{Collection, MemoryStore, SecretStore, load_collection, rename_environment};

fn setup(files: &[(&str, &str)]) -> (tempfile::TempDir, Collection) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("opencollection.yml"), "info: {name: T}\n").unwrap();
    fs::create_dir(dir.path().join("environments")).unwrap();
    for (name, text) in files {
        fs::write(
            dir.path().join(format!("environments/{name}.yml")),
            format!("name: {name}\n{text}"),
        )
        .unwrap();
    }
    let collection = load_collection(dir.path()).unwrap();
    assert!(collection.errors.is_empty(), "{:?}", collection.errors);
    (dir, collection)
}

#[test]
fn extends_merges_the_chain() {
    let (_dir, mut collection) = setup(&[
        (
            "base",
            "variables:\n  - {name: a, value: base}\n  - {name: b, value: base}\n  - {name: c, value: base}\n  - {name: off, value: base, disabled: true}\n  - {name: key, secret: true}\n",
        ),
        (
            "mid",
            "extends: base\nvariables:\n  - {name: b, value: mid}\n",
        ),
        (
            "top",
            "extends: mid\nvariables:\n  - {name: c, value: top}\n  - {name: a, value: top, disabled: true}\n",
        ),
    ]);
    let store = MemoryStore::default();
    store
        .set(
            &collection::secret_key(&collection.root, "base", "key"),
            "k1",
        )
        .unwrap();
    collection.load_secrets(&store);
    assert_eq!(collection.environment_chain("top").1, None);
    let top = collection.resolved_environment("top").unwrap();
    let mut variables: Vec<_> = top
        .variables
        .iter()
        .filter(|v| v.disabled != Some(true))
        .map(|v| (v.name.clone().unwrap(), v.text().unwrap()))
        .collect();
    variables.sort();
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(
        variables,
        [
            pair("a", "base"),
            pair("b", "mid"),
            pair("c", "top"),
            pair("key", "k1")
        ]
    );
    assert!(top.path.ends_with("top.yml"));
    assert_eq!(collection.environment("top").unwrap().variables.len(), 2);
    assert!(collection.resolved_environment("none").is_none());
    assert_eq!(collection.environment_chain("none"), (Vec::new(), None));
}

#[test]
fn a_broken_chain_gives_a_warning() {
    let (_dir, collection) = setup(&[
        ("a", "extends: b\n"),
        ("b", "extends: a\nvariables:\n  - {name: x, value: b}\n"),
        ("c", "extends: gone\nvariables:\n  - {name: x, value: c}\n"),
    ]);
    let value = |name: &str| {
        let environment = collection.resolved_environment(name).unwrap();
        environment.variables[0].text().unwrap()
    };
    assert_eq!(
        collection.environment_chain("a").1.unwrap(),
        "The environments extend each other: a, b, a."
    );
    assert_eq!(value("a"), "b");
    assert_eq!(
        collection.environment_chain("c").1.unwrap(),
        "The parent environment \"gone\" was not found."
    );
    assert_eq!(value("c"), "c");
}

#[test]
fn rename_updates_the_children() {
    let (dir, collection) = setup(&[("base", ""), ("child", "extends: base\n"), ("other", "")]);
    let path = &collection.environment("base").unwrap().path;
    rename_environment(dir.path(), path, "root", &MemoryStore::default()).unwrap();
    let collection = load_collection(dir.path()).unwrap();
    assert_eq!(collection.environment_chain("child").1, None);
    assert_eq!(collection.environment_chain("child").0.len(), 2);
    let other = fs::read_to_string(dir.path().join("environments/other.yml")).unwrap();
    assert_eq!(other, "name: other\n");
}

#[test]
fn possible_parents_make_no_circle() {
    let environment = |name: &str, parent: Option<&str>| {
        let mut environment: collection::Environment =
            serde_json::from_value(serde_json::json!({ "name": name })).unwrap();
        environment.path = format!("{name}.yml").into();
        environment.set_parent(parent);
        environment
    };
    let environments = [
        environment("base", None),
        environment("dev", Some("base")),
        environment("local", Some("dev")),
        environment("x", Some("y")),
        environment("y", Some("x")),
    ];
    let parents = |name: &str| {
        collection::possible_parents(&environments, std::path::Path::new(&format!("{name}.yml")))
    };
    assert_eq!(parents("base"), ["x", "y"]);
    assert_eq!(parents("dev"), ["base", "x", "y"]);
    assert_eq!(parents("local"), ["base", "dev", "x", "y"]);
    assert_eq!(parents("x"), ["base", "dev", "local"]);
}
