use std::path::PathBuf;

use collection::{AuthSource, Collection, load_collection, load_request};

fn shop() -> Collection {
    load_collection(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/collections/bruno-env"),
    )
    .unwrap()
}

#[test]
fn inherited_settings() {
    let collection = shop();
    let path = collection.root.join("admin/reports/daily.yml");
    let request = load_request(&path).unwrap();
    let inherited = collection.settings(&path, request.settings.as_ref());
    assert_eq!(inherited.settings.timeout_ms(), Some(20000));
    assert_eq!(inherited.settings.max_redirects(), Some(4));
    assert_eq!(inherited.settings.follow_redirects(), Some(true));
    assert_eq!(inherited.settings.encode_url(), None);
    assert_eq!(
        inherited.sources.get("timeout"),
        Some(&AuthSource::Folder("Admin".into()))
    );
    assert_eq!(
        inherited.sources.get("maxRedirects"),
        Some(&AuthSource::Collection)
    );
    assert_eq!(
        inherited.sources.get("followRedirects"),
        Some(&AuthSource::Request)
    );
    assert_eq!(inherited.sources.get("encodeUrl"), None);
}

#[test]
fn request_without_settings_uses_the_collection() {
    let collection = shop();
    let path = collection.root.join("users/get-user.yml");
    let inherited = collection.settings(&path, None);
    assert_eq!(inherited.settings.timeout_ms(), Some(10000));
    assert_eq!(
        inherited.sources.get("timeout"),
        Some(&AuthSource::Collection)
    );
}
