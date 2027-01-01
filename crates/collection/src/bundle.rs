use std::fs;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{
    Environment, InfoFile, LoadError, NAME_LIMIT, RequestFile, RequestInfo, SaveError, SecretStore,
    create_collection, environment_path, free_path, io_error, is_invalid, load_info, named_info,
    save_environment, save_info, save_request, slug,
};

pub fn import_collection(
    parent: &Path,
    document: &Value,
    environments: &[Environment],
    store: &dyn SecretStore,
) -> Result<PathBuf, SaveError> {
    let name = document.pointer("/info/name").and_then(Value::as_str);
    let root = create_collection(parent, name.unwrap_or("Untitled Collection"))?;
    fill(&root, document, environments, store).inspect_err(|_| {
        let _ = fs::remove_dir_all(&root);
    })?;
    Ok(root)
}

pub fn import_environment(
    root: &Path,
    environment: &Environment,
    store: &dyn SecretStore,
) -> Result<PathBuf, SaveError> {
    let name = environment.name.replace(is_invalid, "-");
    let name = name.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let name: String = name.chars().take(NAME_LIMIT).collect();
    let name = match name.trim_end_matches(|c: char| c == '.' || c.is_whitespace()) {
        "" => "Environment",
        name => name,
    };
    let mut number = 1;
    let mut free = name.to_string();
    let path = loop {
        match environment_path(root, &free, None) {
            Ok(path) => break path,
            Err(_) => number += 1,
        }
        free = format!("{name} {number}");
    };
    let dir = root.join("environments");
    fs::create_dir_all(&dir).map_err(io_error(&dir))?;
    let environment = Environment {
        name: free,
        path: path.clone(),
        ..environment.clone()
    };
    save_environment(root, &environment, store)?;
    Ok(path)
}

fn read<T: DeserializeOwned>(path: &Path, value: &Value) -> Result<T, LoadError> {
    T::deserialize(value).map_err(|e| LoadError::Parse {
        path: path.to_path_buf(),
        message: e.to_string(),
    })
}

fn fill(
    root: &Path,
    document: &Value,
    environments: &[Environment],
    store: &dyn SecretStore,
) -> Result<(), SaveError> {
    let path = root.join("opencollection.yml");
    let mut file = load_info(&path)?;
    let mut given: InfoFile = read(&path, document)?;
    let items = given.other.remove("items").unwrap_or_default();
    file.info = given.info.or(file.info);
    file.request = given.request;
    for (key, value) in given.other {
        file.other.entry(key).or_insert(value);
    }
    save_info(&path, &file)?;
    write_items(root, &items)?;
    for environment in environments {
        import_environment(root, environment, store)?;
    }
    Ok(())
}

fn write_items(dir: &Path, items: &Value) -> Result<(), SaveError> {
    let items: Vec<&Value> = items.as_array().into_iter().flatten().collect();
    let in_order = items.iter().all(|i| i.pointer("/info/seq").is_some());
    for (seq, item) in (1..).zip(items) {
        let complete = |info: &mut Option<RequestInfo>, kind: &str| {
            let name = info.as_ref().and_then(|info| info.name.clone());
            let name = name.unwrap_or_else(|| "Untitled".into());
            named_info(info, &name, kind);
            if let Some(info) = info.as_mut().filter(|_| !in_order) {
                info.seq = Some(seq);
            }
            slug(&name)
        };
        if item.pointer("/info/type").is_some_and(|t| t == "folder") {
            let mut file: InfoFile = read(dir, item)?;
            let children = file.other.remove("items").unwrap_or_default();
            let folder = free_path(dir, &complete(&mut file.info, "folder"), "");
            fs::create_dir(&folder).map_err(io_error(&folder))?;
            save_info(&folder.join("folder.yml"), &file)?;
            write_items(&folder, &children)?;
        } else {
            let mut file: RequestFile = read(dir, item)?;
            let name = complete(&mut file.info, "http");
            save_request(&free_path(dir, &name, ".yml"), &file)?;
        }
    }
    Ok(())
}
