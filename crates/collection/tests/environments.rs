use std::fs;
use std::path::{Path, PathBuf};

use collection::{
    MemoryStore, SaveError, SecretStore, copy_environment, create_environment, delete_environment,
    load_collection, rename_environment, secret_key,
};

const LOCAL: &str = "name: local\nvariables:\n  - name: host\n    value: h\n  - secret: true\n    name: token\n  - secret: true\n    name: unset\n  - secret: true\ncolor: red\n";

struct Setup {
    dir: tempfile::TempDir,
    store: MemoryStore,
}

impl Setup {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("opencollection.yml"),
            "opencollection: 1.0.0\ninfo:\n  name: c\n",
        )
        .unwrap();
        fs::create_dir(dir.path().join("environments")).unwrap();
        fs::write(dir.path().join("environments/local.yml"), LOCAL).unwrap();
        let store = MemoryStore::default();
        store
            .set(&secret_key(dir.path(), "local", "token"), "s3cret")
            .unwrap();
        Self { dir, store }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.root().join("environments").join(name)
    }

    fn secret(&self, environment: &str) -> Option<String> {
        self.store
            .get(&secret_key(self.root(), environment, "token"))
    }

    fn names(&self) -> Vec<String> {
        let collection = load_collection(self.root()).unwrap();
        assert!(collection.errors.is_empty());
        collection
            .environments
            .into_iter()
            .map(|e| e.name)
            .collect()
    }
}

struct LockedStore(MemoryStore);

impl SecretStore for LockedStore {
    fn get(&self, key: &str) -> Option<String> {
        self.0.get(key)
    }

    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Err("locked".into())
    }

    fn delete(&self, _: &str) -> Result<(), String> {
        Err("locked".into())
    }
}

#[test]
fn create_makes_the_folder_and_the_file() {
    let setup = Setup::new();
    fs::remove_dir_all(setup.root().join("environments")).unwrap();
    let path = create_environment(setup.root(), " My env ").unwrap();
    assert_eq!(path, setup.file("My env.yml"));
    assert_eq!(setup.names(), ["My env"]);
}

#[test]
fn bad_names_are_refused() {
    let setup = Setup::new();
    for name in ["", "  ", "a/b", "..", ".x", "x.", "a:b", "a\nb"] {
        let error = create_environment(setup.root(), name).unwrap_err();
        assert!(matches!(error, SaveError::Name(_)), "{name:?}: {error}");
    }
    assert_eq!(setup.names(), ["local"]);
}

#[test]
fn a_name_can_be_used_one_time() {
    let setup = Setup::new();
    let error = create_environment(setup.root(), "LOCAL").unwrap_err();
    assert_eq!(
        error.to_string(),
        "An environment with the name LOCAL exists."
    );
    fs::rename(setup.file("local.yml"), setup.file("other.yml")).unwrap();
    for name in ["local", "other"] {
        assert!(create_environment(setup.root(), name).is_err(), "{name}");
    }
    assert_eq!(setup.names(), ["local"]);
}

#[test]
fn copy_keeps_fields_and_secret_values() {
    let setup = Setup::new();
    let path = copy_environment(
        setup.root(),
        &setup.file("local.yml"),
        "staging",
        &setup.store,
    )
    .unwrap();
    assert_eq!(path, setup.file("staging.yml"));
    assert_eq!(setup.names(), ["local", "staging"]);
    let text = fs::read_to_string(path).unwrap();
    assert!(text.contains("color: red"));
    assert!(!text.contains("s3cret"));
    assert_eq!(setup.secret("staging").as_deref(), Some("s3cret"));
    assert_eq!(setup.secret("local").as_deref(), Some("s3cret"));
}

#[test]
fn rename_moves_the_file_and_the_secret_values() {
    let setup = Setup::new();
    let path = rename_environment(setup.root(), &setup.file("local.yml"), "dev", &setup.store);
    assert_eq!(path.unwrap(), setup.file("dev.yml"));
    assert_eq!(setup.names(), ["dev"]);
    assert!(!setup.file("local.yml").exists());
    let text = fs::read_to_string(setup.file("dev.yml")).unwrap();
    assert!(text.contains("color: red"));
    assert!(!text.contains("s3cret"));
    assert_eq!(setup.secret("dev").as_deref(), Some("s3cret"));
    assert_eq!(setup.secret("local"), None);
}

#[test]
fn rename_can_change_only_the_case() {
    let setup = Setup::new();
    let path = rename_environment(
        setup.root(),
        &setup.file("local.yml"),
        "Local",
        &setup.store,
    )
    .unwrap();
    assert_eq!(path, setup.file("Local.yml"));
    let files: Vec<_> = fs::read_dir(setup.root().join("environments"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(files, ["Local.yml"]);
    assert_eq!(setup.secret("Local").as_deref(), Some("s3cret"));
}

#[test]
fn rename_to_the_same_name_changes_nothing() {
    let setup = Setup::new();
    let file = setup.file("local.yml");
    let path = rename_environment(setup.root(), &file, "local", &setup.store).unwrap();
    assert_eq!(path, file);
    assert_eq!(fs::read_to_string(file).unwrap(), LOCAL);
    assert_eq!(setup.secret("local").as_deref(), Some("s3cret"));
}

#[test]
fn rename_to_a_used_name_changes_nothing() {
    let setup = Setup::new();
    create_environment(setup.root(), "dev").unwrap();
    let file = setup.file("local.yml");
    assert!(rename_environment(setup.root(), &file, "Dev", &setup.store).is_err());
    assert_eq!(setup.names(), ["dev", "local"]);
    assert_eq!(setup.secret("local").as_deref(), Some("s3cret"));
}

#[test]
fn delete_removes_the_file_and_the_secret_values() {
    let setup = Setup::new();
    delete_environment(setup.root(), &setup.file("local.yml"), &setup.store).unwrap();
    assert!(setup.names().is_empty());
    assert_eq!(setup.secret("local"), None);
}

#[test]
fn a_locked_store_stops_the_change() {
    let setup = Setup::new();
    let file = setup.file("local.yml");
    let locked = LockedStore(setup.store.clone());
    for result in [
        rename_environment(setup.root(), &file, "dev", &locked).map(|_| ()),
        copy_environment(setup.root(), &file, "dev", &locked).map(|_| ()),
        delete_environment(setup.root(), &file, &locked),
    ] {
        assert!(matches!(result, Err(SaveError::Secret(_))), "{result:?}");
    }
    assert_eq!(fs::read_to_string(file).unwrap(), LOCAL);
    assert_eq!(setup.names(), ["local"]);
}

#[test]
fn a_missing_file_is_an_error() {
    let setup = Setup::new();
    let file = setup.file("gone.yml");
    assert!(rename_environment(setup.root(), &file, "a", &setup.store).is_err());
    assert!(copy_environment(setup.root(), &file, "a", &setup.store).is_err());
    assert!(delete_environment(setup.root(), &file, &setup.store).is_err());
}
