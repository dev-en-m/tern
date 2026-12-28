use std::fs;

use collection::{load_collection, load_request};

fn action(name: &str, expression: &str, more: &str) -> String {
    format!(
        "    - type: set-variable\n      phase: after-response\n      selector: {{expression: {expression}, method: jsonq}}\n      variable: {{name: {name}, scope: runtime}}\n{more}"
    )
}

#[test]
fn actions_merge_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, text: String| fs::write(dir.path().join(name), text).unwrap();
    fs::create_dir(dir.path().join("f")).unwrap();
    write(
        "opencollection.yml",
        format!(
            "info: {{name: T}}\nrequest:\n  actions:\n{}{}",
            action("a", "root", ""),
            action("b", "root", "")
        ),
    );
    write(
        "f/folder.yml",
        format!(
            "info: {{name: f}}\nrequest:\n  actions:\n{}{}",
            action("b", "folder", ""),
            action("c", "folder", "")
        ),
    );
    write(
        "f/r.yml",
        format!(
            "info: {{name: r}}\nhttp: {{url: u}}\nruntime:\n  actions:\n{}{}{}{}    - type: set-variable\n      phase: before-request\n    - type: other\n      phase: after-response\n",
            action("c", "42", ""),
            action("a", "off", "      disabled: true\n"),
            action("\"\"", "res.body", ""),
            action("d", "res.status", ""),
        ),
    );
    let collection = load_collection(dir.path()).unwrap();
    assert!(collection.errors.is_empty(), "{:?}", collection.errors);
    let path = dir.path().join("f/r.yml");
    let request = load_request(&path).unwrap();
    let pair = |name: &str, expression: &str| (name.to_string(), expression.to_string());
    assert_eq!(
        collection.actions(&path, &request),
        [
            pair("a", "root"),
            pair("b", "folder"),
            pair("c", "42"),
            pair("d", "res.status"),
        ]
    );
}
