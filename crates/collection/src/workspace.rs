use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    Environment, LoadError, Other, RequestInfo, SaveError, SecretStore, free_path, io_error,
    load_environments, load_yaml, name_of, resolve_environment, save_file, secret_key, slug,
    write_new,
};

const MAX_UPS: usize = 2;

#[derive(Default, Serialize, Deserialize)]
struct WorkspaceFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    info: Option<RequestInfo>,
    #[serde(default)]
    collections: Option<Vec<Entry>>,
    #[serde(flatten)]
    other: Other,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    path: String,
    #[serde(flatten)]
    other: Other,
}

#[derive(Debug, Clone, Default)]
pub struct Workspace {
    pub root: PathBuf,
    pub name: String,
    pub environments: Vec<Environment>,
    pub selected: Option<String>,
    pub errors: Vec<String>,
}

impl Workspace {
    pub fn environment(&self) -> Option<Environment> {
        resolve_environment(&self.environments, self.selected.as_deref()?)
    }

    pub fn load_secrets(&mut self, store: &dyn SecretStore) {
        load_secrets(&self.root, &mut self.environments, store);
    }
}

pub fn load_workspace(root: &Path) -> Option<Workspace> {
    if !root.join("workspace.yml").is_file() {
        return None;
    }
    let mut errors = Vec::new();
    let file = load_file(root).map_err(|e| errors.push(e));
    let environments = load_environments(&root.join("environments"), &mut errors);
    Some(Workspace {
        root: root.to_path_buf(),
        name: name_of(file.unwrap_or_default().info.as_ref(), root),
        environments,
        selected: None,
        errors: errors.iter().map(ToString::to_string).collect(),
    })
}

pub(crate) fn load_secrets(root: &Path, environments: &mut [Environment], store: &dyn SecretStore) {
    for environment in environments {
        for variable in environment.variables.iter_mut().filter(|v| v.is_secret()) {
            let name = variable.name.as_deref().unwrap_or_default();
            let key = secret_key(root, &environment.name, name);
            variable.value = store.get(&key).map(Into::into);
        }
    }
}

fn file_path(root: &Path) -> PathBuf {
    root.join("workspace.yml")
}

fn load_file(root: &Path) -> Result<WorkspaceFile, LoadError> {
    load_yaml(&file_path(root))
}

fn resolve(root: &Path, path: impl AsRef<Path>) -> PathBuf {
    let mut plain = root.to_path_buf();
    for part in path.as_ref().components() {
        match part {
            Component::ParentDir => _ = plain.pop(),
            part => plain.push(part),
        }
    }
    plain.canonicalize().unwrap_or(plain)
}

fn entry_path(root: &Path, folder: &Path) -> String {
    let bases = root.ancestors().take(MAX_UPS + 1).enumerate();
    let mut relative = bases.filter_map(|(ups, base)| {
        let rest = folder.strip_prefix(base).ok()?;
        Some("../".repeat(ups) + &rest.to_string_lossy())
    });
    let relative = relative.next();
    relative.unwrap_or_else(|| folder.to_string_lossy().into_owned())
}

pub fn workspace_collections(root: &Path) -> Result<Vec<PathBuf>, LoadError> {
    let entries = load_file(root)?.collections.unwrap_or_default();
    Ok(entries.iter().map(|e| resolve(root, &e.path)).collect())
}

pub fn add_to_workspace(root: &Path, name: &str, folder: &Path) -> Result<(), SaveError> {
    let mut file = load_file(root)?;
    let entries = file.collections.get_or_insert_default();
    let folder = resolve(root, folder);
    let path = entry_path(&resolve(root, ""), &folder);
    let is_same = |e: &Entry| e.path == path || resolve(root, &e.path) == folder;
    if entries.iter().any(is_same) {
        return Ok(());
    }
    entries.push(Entry {
        path,
        other: [("name".to_string(), name.into())].into(),
    });
    save_file(&file_path(root), &file)
}

pub fn remove_from_workspace(root: &Path, folder: &Path) -> Result<(), SaveError> {
    let mut file = load_file(root)?;
    let folder = resolve(root, folder);
    let path = entry_path(&resolve(root, ""), &folder);
    let entries = file.collections.get_or_insert_default();
    entries.retain(|e| e.path != path && resolve(root, &e.path) != folder);
    save_file(&file_path(root), &file)
}

pub fn create_workspace(parent: &Path, name: &str) -> Result<PathBuf, SaveError> {
    let root = free_path(parent, &slug(name), "");
    for folder in [
        root.clone(),
        root.join("collections"),
        root.join("environments"),
    ] {
        fs::create_dir(&folder).map_err(io_error(&folder))?;
    }
    write_new(
        &file_path(&root),
        &serde_json::json!({
            "opencollection": "1.0.0",
            "info": { "name": name, "type": "workspace" },
            "collections": [],
            "specs": [],
            "docs": ""
        }),
    )?;
    Ok(root)
}
