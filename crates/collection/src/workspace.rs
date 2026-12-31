use std::path::{Path, PathBuf};

use crate::{Environment, SecretStore, load_environments, resolve_environment, secret_key};

#[derive(Debug, Clone, Default)]
pub struct Workspace {
    pub root: PathBuf,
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
    let environments = load_environments(&root.join("environments"), &mut errors);
    Some(Workspace {
        root: root.to_path_buf(),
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
