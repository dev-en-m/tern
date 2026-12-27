use std::fs;
use std::path::Path;

use collection::{InfoFile, RequestFile, ScriptLevel, load_collection};
use serde_json::Value;

fn write(root: &Path, name: &str, text: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn scripts(kind_code: &[(&str, &str)]) -> String {
    kind_code
        .iter()
        .map(|(kind, code)| format!("    - type: {kind}\n      code: {code}\n"))
        .collect()
}

fn collection(flow: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let extensions = flow
        .map(|f| format!("extensions:\n  bruno:\n    scripts:\n      flow: {f}\n"))
        .unwrap_or_default();
    write(
        root,
        "opencollection.yml",
        &format!(
            "info:\n  name: T\nrequest:\n  scripts:\n{}{extensions}",
            scripts(&[
                ("before-request", "c1"),
                ("after-response", "c2"),
                ("tests", "c3")
            ])
        ),
    );
    write(
        root,
        "outer/folder.yml",
        &format!(
            "info:\n  name: Outer\nrequest:\n  scripts:\n{}",
            scripts(&[("before-request", "o1"), ("after-response", "o2")])
        ),
    );
    write(
        root,
        "outer/inner/folder.yml",
        &format!(
            "info:\n  name: Inner\nrequest:\n  scripts:\n{}",
            scripts(&[("after-response", "i2"), ("hooks", "i4"), ("tests", "i3")])
        ),
    );
    write(
        root,
        "outer/inner/r.yml",
        &format!(
            "info:\n  name: r\nhttp:\n  url: http://x\nruntime:\n  scripts:\n{}",
            scripts(&[
                ("before-request", "r1"),
                ("after-response", "r2"),
                ("tests", "r3")
            ])
        ),
    );
    dir
}

type Steps = Vec<(ScriptLevel, String)>;

fn plan(flow: Option<&str>) -> (Steps, Steps) {
    let dir = collection(flow);
    let collection = load_collection(dir.path()).unwrap();
    let path = dir.path().join("outer/inner/r.yml");
    let plan = collection.scripts(&path, collection.find(&path).unwrap());
    (plan.before, plan.after)
}

fn level(name: &str) -> ScriptLevel {
    match name {
        "c" => ScriptLevel::Collection,
        "r" => ScriptLevel::Request,
        folder => ScriptLevel::Folder(folder.into()),
    }
}

fn expected(list: &[(&str, &str)]) -> Vec<(ScriptLevel, String)> {
    list.iter()
        .map(|(l, code)| (level(l), code.to_string()))
        .collect()
}

#[test]
fn sandwich_is_the_default_order() {
    let (before, after) = plan(None);
    assert_eq!(
        before,
        expected(&[("c", "c1"), ("Outer", "o1"), ("r", "r1")])
    );
    assert_eq!(
        after,
        expected(&[("r", "r2"), ("Inner", "i2"), ("Outer", "o2"), ("c", "c2")])
    );
    assert_eq!(plan(Some("sandwich")).1, after);
}

#[test]
fn sequential_order() {
    let (before, after) = plan(Some("sequential"));
    assert_eq!(
        before,
        expected(&[("c", "c1"), ("Outer", "o1"), ("r", "r1")])
    );
    assert_eq!(
        after,
        expected(&[("c", "c2"), ("Outer", "o2"), ("Inner", "i2"), ("r", "r2")])
    );
}

#[test]
fn test_script_order() {
    let tests = |flow| {
        let dir = collection(flow);
        let collection = load_collection(dir.path()).unwrap();
        let path = dir.path().join("outer/inner/r.yml");
        collection
            .scripts(&path, collection.find(&path).unwrap())
            .tests
    };
    assert_eq!(
        tests(None),
        expected(&[("r", "r3"), ("Inner", "i3"), ("c", "c3")])
    );
    assert_eq!(
        tests(Some("sequential")),
        expected(&[("c", "c3"), ("Inner", "i3"), ("r", "r3")])
    );
}

#[test]
fn levels_have_readable_names() {
    assert_eq!(ScriptLevel::Collection.to_string(), "collection");
    assert_eq!(
        ScriptLevel::Folder("Users".into()).to_string(),
        "folder Users"
    );
    assert_eq!(ScriptLevel::Request.to_string(), "request");
}

fn round_trip<T: serde::de::DeserializeOwned + serde::Serialize>(path: &Path) {
    let text = fs::read_to_string(path).unwrap();
    let original: Value = serde_saphyr::from_str(&text).unwrap();
    let typed: T = serde_saphyr::from_str(&text).unwrap();
    let saved: Value = serde_saphyr::from_str(&serde_saphyr::to_string(&typed).unwrap()).unwrap();
    assert_eq!(original, saved, "{}", path.display());
}

#[test]
fn scripts_round_trip() {
    let dir = collection(Some("sequential"));
    round_trip::<InfoFile>(&dir.path().join("opencollection.yml"));
    round_trip::<InfoFile>(&dir.path().join("outer/inner/folder.yml"));
    round_trip::<RequestFile>(&dir.path().join("outer/inner/r.yml"));
    let file: RequestFile = serde_saphyr::from_str(
        "info:\n  name: r\nruntime:\n  scripts:\n    - type: after-response\n      code: x\n      extra: 1\n    - type: before-request\n  actions:\n    - type: set-variable\n",
    )
    .unwrap();
    let runtime = file.runtime.as_ref().unwrap();
    assert_eq!(runtime.scripts[0].kind, "after-response");
    assert_eq!(runtime.scripts[1].code, "");
    assert!(runtime.other.contains_key("actions"));
    let saved: Value = serde_saphyr::from_str(&serde_saphyr::to_string(&file).unwrap()).unwrap();
    assert_eq!(
        saved["runtime"]["scripts"][1],
        serde_json::json!({"type": "before-request"})
    );
    assert_eq!(
        saved["runtime"]["scripts"][0]["extra"],
        serde_json::json!(1)
    );
}

#[test]
fn snapshot_copies_everything_but_errors() {
    let dir = collection(None);
    write(dir.path(), "broken.yml", "info: [");
    let collection = load_collection(dir.path()).unwrap();
    assert_eq!(collection.errors.len(), 1);
    let copy = collection.snapshot();
    assert!(copy.errors.is_empty());
    assert_eq!(copy.root, collection.root);
    let path = dir.path().join("outer/inner/r.yml");
    assert_eq!(copy.find(&path), collection.find(&path));
}
