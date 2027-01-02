use std::fs;
use std::path::PathBuf;

use collection::{Collection, Item, ItemKind, LoadError, load_collection};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/collections")
        .join(name)
}

fn sample() -> Collection {
    load_collection(&fixture("sample")).unwrap()
}

fn names(items: &[Item]) -> Vec<&str> {
    items.iter().map(|i| i.name.as_str()).collect()
}

fn children<'a>(items: &'a [Item], name: &str) -> &'a [Item] {
    match &items.iter().find(|i| i.name == name).unwrap().kind {
        ItemKind::Folder(children, _) => children,
        ItemKind::Request(_) => panic!("{name} is a request"),
    }
}

#[test]
fn reads_root_file() {
    let collection = sample();
    assert_eq!(collection.root, fixture("sample"));
    assert_eq!(collection.name(), "Sample API");
    assert!(collection.root_file.other.contains_key("extensions"));
}

#[test]
fn folders_come_first_and_then_requests() {
    let collection = sample();
    assert_eq!(
        names(&collection.items),
        ["admin", "Auth", "users", "root", "health"]
    );
    assert_eq!(
        names(children(&collection.items, "Auth")),
        ["register", "login"]
    );
}

#[test]
fn folder_without_folder_yml_uses_folder_name() {
    let collection = sample();
    let users = children(&collection.items, "users");
    assert_eq!(names(users), ["get-user"]);
    let item = &users[0];
    assert_eq!(item.seq, Some(1));
    assert_eq!(item.path, fixture("sample/users/get-user.yml"));
    match &item.kind {
        ItemKind::Request(file) => assert_eq!(
            file.http.as_ref().unwrap().url.as_deref(),
            Some("https://api.example.com/users/1")
        ),
        ItemKind::Folder(..) => panic!("get-user is a folder"),
    }
}

#[test]
fn bad_file_does_not_stop_load() {
    let collection = sample();
    let mut paths: Vec<PathBuf> = collection
        .errors
        .iter()
        .map(|e| match e {
            LoadError::Parse { path, .. } => path.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        [
            fixture("sample/admin/folder.yml"),
            fixture("sample/broken.yml")
        ]
    );
    assert_eq!(names(children(&collection.items, "admin")), ["stats"]);
}

#[test]
fn skips_hidden_ignored_environments_and_other_files() {
    let collection = sample();
    let all: Vec<&str> = names(&collection.items);
    for skipped in [
        "environments",
        "node_modules",
        ".hidden",
        "notes",
        "opencollection",
    ] {
        assert!(!all.contains(&skipped), "{skipped} is in {all:?}");
    }
}

#[test]
fn request_name_falls_back_to_file_name() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
    fs::write(dir.path().join("no-name.yml"), "http:\n  method: GET\n").unwrap();
    let collection = load_collection(dir.path()).unwrap();
    assert_eq!(names(&collection.items), ["no-name"]);
}

#[test]
fn collection_name_falls_back_to_folder_name() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("my-api");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("opencollection.yml"), "opencollection: 1.0.0\n").unwrap();
    assert_eq!(load_collection(&root).unwrap().name(), "my-api");
}

#[test]
fn unreadable_folder_goes_to_errors() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
    let locked = dir.path().join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let collection = load_collection(dir.path());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    let collection = collection.unwrap();
    assert!(matches!(&collection.errors[..], [LoadError::Io { path, .. }] if *path == locked));
    assert_eq!(names(&collection.items), ["locked"]);
}

#[test]
fn every_request_round_trips() {
    fn walk(items: &[Item], count: &mut usize) {
        for item in items {
            match &item.kind {
                ItemKind::Folder(children, _) => walk(children, count),
                ItemKind::Request(file) => {
                    let text = fs::read_to_string(&item.path).unwrap();
                    let original: serde_json::Value = serde_saphyr::from_str(&text).unwrap();
                    let yaml = serde_saphyr::to_string(file.as_ref()).unwrap();
                    let saved: serde_json::Value = serde_saphyr::from_str(&yaml).unwrap();
                    assert_eq!(original, saved, "{}", item.path.display());
                    *count += 1;
                }
            }
        }
    }
    let mut count = 0;
    walk(&sample().items, &mut count);
    assert_eq!(count, 6);
}

#[test]
fn detects_bru_collection() {
    let err = load_collection(&fixture("bru")).unwrap_err();
    assert!(matches!(err, LoadError::BruCollection { .. }));
    assert_eq!(
        err.to_string(),
        "This is a .bru collection. Convert it with Open collection, or with tern import bru."
    );
}

#[test]
fn folder_without_root_file_is_not_a_collection() {
    let path = fixture("sample/users");
    let err = load_collection(&path).unwrap_err();
    assert!(matches!(&err, LoadError::NotCollection { path: p } if *p == path));
    assert!(err.to_string().contains("opencollection.yml"));
}

#[test]
fn bad_root_file_gives_parse_error() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("opencollection.yml"), "info: [broken\n").unwrap();
    assert!(matches!(
        load_collection(dir.path()),
        Err(LoadError::Parse { .. })
    ));
}

#[test]
fn find_returns_request_by_path() {
    let collection = sample();
    let file = collection.find(&fixture("sample/auth/login.yml")).unwrap();
    assert_eq!(file.info.as_ref().unwrap().name.as_deref(), Some("login"));
    assert!(collection.find(&fixture("sample/auth")).is_none());
    assert!(collection.find(&fixture("sample/missing.yml")).is_none());
}

#[test]
fn items_have_their_tags() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("opencollection.yml"), "info: {name: T}\n").unwrap();
    let folder = dir.path().join("f");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("folder.yml"), "info: {name: f, tags: [a, 5]}\n").unwrap();
    fs::write(folder.join("r.yml"), "info: {name: r, tags: [b]}\n").unwrap();
    fs::write(folder.join("s.yml"), "http: {url: x}\n").unwrap();
    let collection = load_collection(dir.path()).unwrap();
    assert_eq!(collection.items[0].tags, ["a"]);
    let requests = children(&collection.items, "f");
    assert_eq!(requests[0].tags, ["b"]);
    assert!(requests[1].tags.is_empty());
}

#[test]
fn items_have_the_order_of_bruno() {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, seq: Option<u32>| {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let seq = seq.map(|seq| format!("seq: {seq}")).unwrap_or_default();
        std::fs::write(path, format!("info: {{{seq}}}\n")).unwrap();
    };
    write("opencollection.yml", None);
    for (name, seq) in [
        ("CM", None),
        ("central", None),
        ("[x]", None),
        ("2", None),
        ("EPM", Some(0)),
        ("Zed", Some(1)),
        ("third", Some(3)),
        ("Also third", Some(3)),
        ("fourth", Some(4)),
        ("last", Some(90)),
    ] {
        write(&format!("{name}/folder.yml"), seq);
    }
    for (name, seq) in [
        ("none", None),
        ("b", Some(2)),
        ("B2", Some(1)),
        ("a", Some(2)),
    ] {
        write(&format!("{name}.yml"), seq);
    }
    let collection = load_collection(dir.path()).unwrap();
    assert_eq!(
        names(&collection.items),
        [
            "Zed",
            "[x]",
            "Also third",
            "third",
            "fourth",
            "2",
            "central",
            "CM",
            "EPM",
            "last",
            "B2",
            "a",
            "b",
            "none",
        ]
    );
}
