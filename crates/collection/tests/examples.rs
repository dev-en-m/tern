use std::fs;
use std::path::PathBuf;

use collection::{Item, ItemKind, load_collection};

fn walk(items: &[Item], requests: &mut Vec<PathBuf>) {
    for item in items {
        match &item.kind {
            ItemKind::Folder(children) => walk(children, requests),
            ItemKind::Request(file) => {
                let text = fs::read_to_string(&item.path).unwrap();
                assert!(
                    !text.contains("{{"),
                    "{} uses variables",
                    item.path.display()
                );
                let original: serde_json::Value = serde_saphyr::from_str(&text).unwrap();
                let saved: serde_json::Value =
                    serde_saphyr::from_str(&serde_saphyr::to_string(file.as_ref()).unwrap())
                        .unwrap();
                assert_eq!(original, saved, "{}", item.path.display());
                requests.push(item.path.clone());
            }
        }
    }
}

#[test]
fn demo_example_loads_cleanly() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/demo");
    let collection = load_collection(&root).unwrap();
    assert!(collection.errors.is_empty(), "{:?}", collection.errors);
    assert_eq!(collection.name(), "Tern Demo");
    let folders: Vec<_> = collection.items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(folders, ["Basics", "Bodies", "Auth", "Responses"]);
    let mut requests = Vec::new();
    walk(&collection.items, &mut requests);
    assert_eq!(requests.len(), 15);
}
