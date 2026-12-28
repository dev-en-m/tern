use std::fs;

use collection::{AuthSource, Collection, KeyValue, load_collection, rename_item};

fn setup() -> (tempfile::TempDir, Collection) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("f/g")).unwrap();
    for (name, text) in [
        (
            "opencollection.yml",
            "info:\n  name: c\nrequest:\n  headers:\n    - name: X-Case\n      value: col\n    - name: x-all\n      value: col\n    - name: x-off\n      value: col\n      disabled: true\n    - name: x-two\n      value: one\n    - name: x-two\n      value: two\n    - name: x-none\n",
        ),
        (
            "f/folder.yml",
            "info:\n  name: Outer\nrequest:\n  headers:\n    - name: x-all\n      value: f\n    - name: x-f\n      value: f\n",
        ),
        (
            "f/g/folder.yml",
            "info:\n  name: Inner\nrequest:\n  headers:\n    - name: x-all\n      value: g\n",
        ),
        ("f/g/r.yml", "info:\n  name: r\nhttp:\n  url: u\n"),
    ] {
        fs::write(root.join(name), text).unwrap();
    }
    let collection = load_collection(root).unwrap();
    assert!(collection.errors.is_empty(), "{:?}", collection.errors);
    (dir, collection)
}

fn header(name: &str, value: &str, disabled: bool) -> KeyValue {
    KeyValue {
        name: name.into(),
        value: value.into(),
        disabled: disabled.then_some(true),
        other: Default::default(),
    }
}

#[test]
fn the_nearest_level_wins() {
    let (dir, collection) = setup();
    let list = collection.inherited_headers(&dir.path().join("f/g/r.yml"));
    let list: Vec<_> = list
        .iter()
        .map(|(h, source)| (h.name.as_str(), h.value.as_str(), source.clone()))
        .collect();
    assert_eq!(
        list,
        [
            ("X-Case", "col", AuthSource::Collection),
            ("x-all", "g", AuthSource::Folder("Inner".into())),
            ("x-two", "two", AuthSource::Collection),
            ("x-none", "", AuthSource::Collection),
            ("x-f", "f", AuthSource::Folder("Outer".into())),
        ]
    );
}

#[test]
fn the_request_replaces_inherited_headers() {
    let (dir, collection) = setup();
    let own = [
        header("x-case", "req", false),
        header("x-all", "req", true),
        header("x-own", "a", false),
        header("x-own", "b", false),
    ];
    let list = collection.headers(&dir.path().join("f/g/r.yml"), &own);
    let list: Vec<_> = list
        .iter()
        .map(|h| (h.name.as_str(), h.value.as_str()))
        .collect();
    assert_eq!(
        list,
        [
            ("x-case", "req"),
            ("x-all", "g"),
            ("x-two", "two"),
            ("x-none", ""),
            ("x-f", "f"),
            ("x-own", "b"),
        ]
    );
}

#[test]
fn a_folder_keeps_its_headers_after_a_rename() {
    let (dir, _) = setup();
    let folder = rename_item(&dir.path().join("f"), "New").unwrap();
    let text = fs::read_to_string(folder.join("folder.yml")).unwrap();
    assert!(text.contains("x-all") && text.contains("x-f"), "{text}");
}
