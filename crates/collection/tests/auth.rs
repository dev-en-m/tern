use std::fs;
use std::path::PathBuf;

use collection::{Auth, AuthField, AuthSource, Collection, load_collection};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/collections")
        .join(name)
}

fn shop() -> Collection {
    load_collection(&fixture("bruno-env")).unwrap()
}

fn resolve(collection: &Collection, request: &str) -> (Option<AuthField>, AuthSource) {
    let path = fixture("bruno-env").join(request);
    let file = collection.find(&path).unwrap();
    collection.auth(&path, file.http.as_ref().unwrap().auth.as_ref())
}

#[test]
fn inherits_from_the_collection_and_skips_inherit_folders() {
    let (auth, source) = resolve(&shop(), "users/get-user.yml");
    assert_eq!(source, AuthSource::Collection);
    assert_eq!(
        auth,
        Some(AuthField::Known(Auth::Bearer {
            token: Some("{{token}}".into())
        }))
    );
}

#[test]
fn inherits_from_the_nearest_folder() {
    let collection = shop();
    for request in ["admin/stats.yml", "admin/reports/daily.yml"] {
        let (auth, source) = resolve(&collection, request);
        assert_eq!(source, AuthSource::Folder("Admin".into()));
        assert!(matches!(auth, Some(AuthField::Known(Auth::Basic { .. }))));
    }
}

#[test]
fn inherits_an_unsupported_type_as_it_is() {
    let (auth, source) = resolve(&shop(), "legacy/old-orders.yml");
    assert_eq!(source, AuthSource::Folder("Legacy".into()));
    assert!(matches!(auth, Some(AuthField::Unsupported(_))));
}

#[test]
fn own_auth_and_no_auth_come_from_the_request() {
    let collection = shop();
    let path = fixture("bruno-env/users/get-user.yml");
    let own = AuthField::Known(Auth::Bearer { token: None });
    assert_eq!(
        collection.auth(&path, Some(&own)),
        (Some(own), AuthSource::Request)
    );
    assert_eq!(collection.auth(&path, None), (None, AuthSource::Request));
}

#[test]
fn inherit_without_any_auth_gives_none() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("opencollection.yml"),
        "info:\n  name: T\nrequest:\n  auth: inherit\n",
    )
    .unwrap();
    let collection = load_collection(dir.path()).unwrap();
    let inherit = AuthField::Keyword("inherit".into());
    assert_eq!(
        collection.auth(&dir.path().join("r.yml"), Some(&inherit)),
        (None, AuthSource::Collection)
    );
    let minimal = load_collection(&fixture("minimal")).unwrap();
    assert_eq!(
        minimal.auth(&fixture("minimal/ping.yml"), Some(&inherit)).0,
        None
    );
}
