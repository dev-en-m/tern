use std::fs;
use std::path::PathBuf;

use collection::{Collection, Item, ItemKind, load_collection};

fn walk(collection: &Collection, items: &[Item], requests: &mut Vec<PathBuf>) {
    for item in items {
        match &item.kind {
            ItemKind::Folder(children, _) => walk(collection, children, requests),
            ItemKind::Request(file) => {
                let text = fs::read_to_string(&item.path).unwrap();
                for environment in &collection.environments {
                    let variables = collection.variables(&item.path, Some(environment), file);
                    for used in text.split("{{").skip(1) {
                        let name = used.split("}}").next().unwrap();
                        let secret = environment
                            .variables
                            .iter()
                            .any(|v| v.secret == Some(true) && v.name.as_deref() == Some(name));
                        assert!(
                            secret || variables.contains_key(name),
                            "{name} in {} has no value in {}",
                            item.path.display(),
                            environment.name
                        );
                    }
                }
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
    assert_eq!(
        folders,
        ["Basics", "Bodies", "Auth", "Responses", "Scripts"]
    );
    let environments: Vec<_> = collection
        .environments
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(environments, ["httpbin", "local"]);
    let mut requests = Vec::new();
    walk(&collection, &collection.items, &mut requests);
    assert_eq!(requests.len(), 17);
}
