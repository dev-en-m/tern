use std::fs;
use std::path::Path;

use collection::{
    Changes, Collection, MemoryStore, SecretStore, load_collection, load_workspace, secret_key,
};
use serde_json::json;

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn texts(collection: &Collection, root: &Path) -> Vec<Option<String>> {
    let path = root.join("r.yml");
    let request = collection.find(&path).unwrap();
    let values = collection.scopes(&path, None, request).texts();
    ["a", "b", "c", "key"]
        .map(|name| values.get(name).cloned())
        .to_vec()
}

#[test]
fn a_collection_finds_its_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let place = dir.path();
    let root = place.join("collections/shop");
    write(
        &root.join("opencollection.yml"),
        "info:\n  name: T\nrequest:\n  variables:\n    - name: a\n      value: collection\n",
    );
    write(&root.join("r.yml"), "info:\n  name: r\nhttp:\n  url: x\n");
    assert!(load_collection(&root).unwrap().workspace.is_none());
    assert!(load_workspace(place).is_none());

    write(&place.join("workspace.yml"), "info:\n  name: W\n");
    write(
        &place.join("environments/base.yml"),
        "name: base\nvariables:\n  - name: a\n    value: global\n  - name: b\n    value: base\n  - name: c\n    value: base\n",
    );
    write(
        &place.join("environments/top.yml"),
        "name: top\nextends: base\nvariables:\n  - name: c\n    value: top\n  - name: key\n    secret: true\n",
    );
    write(&place.join("environments/bad.yml"), "name: [");
    let store = MemoryStore::default();
    store.set(&secret_key(place, "top", "key"), "s").unwrap();
    let mut collection = load_collection(&root).unwrap();
    collection.load_secrets(&store);
    assert!(collection.errors.is_empty());
    let own = |name: &str| Some(name.to_string());
    assert_eq!(
        texts(&collection, &root),
        [own("collection"), None, None, None]
    );
    let workspace = collection.workspace.as_mut().unwrap();
    assert_eq!(workspace.root, place);
    assert_eq!(workspace.errors.len(), 1);
    workspace.selected = own("top");
    let expected = [own("collection"), own("base"), own("top"), own("s")];
    assert_eq!(texts(&collection, &root), expected);
    assert_eq!(texts(&collection.snapshot(), &root), expected);

    let path = root.join("r.yml");
    let mut scopes = collection.scopes(&path, None, collection.find(&path).unwrap());
    let changes = Changes {
        global: [("b".to_string(), Some(json!(5)))].into(),
        ..Default::default()
    };
    let mut all = Changes::default();
    all.extend(changes);
    all.apply(&mut scopes);
    assert_eq!(scopes.texts()["b"], "5");
    scopes.global = None;
    all.apply(&mut scopes);
    assert_eq!(scopes.global, None);
}
