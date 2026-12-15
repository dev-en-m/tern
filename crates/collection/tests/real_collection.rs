use std::fs;
use std::path::{Path, PathBuf};

use collection::{
    Auth, AuthField, AuthSource, Environment, InfoFile, RequestFile, load_collection,
};
use serde_json::Value;

fn kumo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/collections/kumo")
}

fn round_trip<T: serde::de::DeserializeOwned + serde::Serialize>(path: &Path) {
    let text = fs::read_to_string(path).unwrap();
    let original: Value = serde_saphyr::from_str(&text).unwrap();
    let typed: T = serde_saphyr::from_str(&text).unwrap();
    let saved: Value = serde_saphyr::from_str(&serde_saphyr::to_string(&typed).unwrap()).unwrap();
    assert_eq!(original, saved, "{}", path.display());
}

#[test]
fn real_bruno_collection_loads_without_errors() {
    let collection = load_collection(&kumo()).unwrap();
    assert!(collection.errors.is_empty(), "{:?}", collection.errors);
    assert_eq!(collection.name(), "Kumo");
    let local = collection.environment("Localhost").unwrap();
    let path = kumo().join("Users/Get current user.yml");
    let file = collection.find(&path).unwrap();
    let variables = collection.variables(&path, Some(local), file);
    assert_eq!(variables["url"], "http://localhost:3001/api");
    let (auth, source) = collection.auth(&path, file.http.as_ref().unwrap().auth.as_ref());
    assert_eq!(source, AuthSource::Folder("Users".into()));
    assert_eq!(
        auth,
        Some(AuthField::Known(Auth::Bearer {
            token: Some("{{token}}".into())
        }))
    );
    let login = kumo().join("Auth/Login.yml");
    let (auth, source) = collection.auth(&login, Some(&AuthField::Keyword("inherit".into())));
    assert_eq!((auth, source), (None, AuthSource::Collection));
}

#[test]
fn every_file_of_the_real_collection_saves_back_with_no_change() {
    fn walk(dir: &Path, count: &mut usize) {
        for path in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            if path.is_dir() {
                walk(&path, count);
                continue;
            }
            if path.extension().is_none_or(|e| e != "yml") {
                continue;
            }
            match path.file_name().unwrap().to_str().unwrap() {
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
    walk(&kumo(), &mut count);
    assert_eq!(count, 34);
}
