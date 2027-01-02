use std::fs;
use std::path::Path;

use collection::{
    Changes, Collection, MemoryStore, SecretStore, add_to_workspace, create_workspace,
    load_collection, load_workspace, remove_from_workspace, secret_key, workspace_collections,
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
    assert_eq!(scopes.global, Some([("b".to_string(), json!(5))].into()));
}

#[test]
fn a_workspace_file_lists_its_collections() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().canonicalize().unwrap();
    let root = create_workspace(&parent, "My Work").unwrap();
    assert_eq!(root, parent.join("my-work"));
    assert!(root.join("collections").is_dir() && root.join("environments").is_dir());
    let workspace = load_workspace(&root).unwrap();
    assert_eq!(workspace.name, "My Work");
    assert!(workspace_collections(&root).unwrap().is_empty());
    assert!(create_workspace(&parent.join("none"), "X").is_err());

    let folders = [
        root.join("collections/a"),
        parent.join("b"),
        parent.parent().unwrap().join("c"),
        Path::new("/other/d").to_path_buf(),
    ];
    let file = root.join("workspace.yml");
    fs::write(
        &file,
        "opencollection: 1.0.0\ninfo:\n  name: W\n  type: workspace\ncollections:\n  - name: far\n    path: ../far\n    remote: https://h/far.git\nspecs:\ndocs: hello\n",
    )
    .unwrap();
    for folder in folders.iter().chain(&folders) {
        add_to_workspace(&root, "n", folder).unwrap();
    }
    let text = fs::read_to_string(&file).unwrap();
    let value: serde_json::Value = serde_saphyr::from_str(&text).unwrap();
    let paths = value["collections"].as_array().unwrap().iter();
    let paths: Vec<_> = paths.map(|c| c["path"].as_str().unwrap()).collect();
    let expected = ["../far", "collections/a", "../b", "../../c", "/other/d"];
    assert_eq!(paths, expected);
    assert_eq!(value["collections"][0]["remote"], "https://h/far.git");
    assert_eq!(value["docs"], "hello");
    assert_eq!(value["info"]["type"], "workspace");
    let listed = workspace_collections(&root).unwrap();
    assert_eq!(listed[2], folders[1]);

    remove_from_workspace(&root, &folders[1]).unwrap();
    assert_eq!(workspace_collections(&root).unwrap().len(), 4);
    fs::write(&file, "collections: 5").unwrap();
    assert!(workspace_collections(&root).is_err());
    assert!(add_to_workspace(&root, "n", &folders[0]).is_err());
    assert!(remove_from_workspace(&root, &folders[0]).is_err());
    assert_eq!(load_workspace(&root).unwrap().name, "my-work");
}
