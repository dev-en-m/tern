use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{
    Collection, Environment, InfoFile, Item, ItemKind, LoadError, NAME_LIMIT, RequestFile,
    RequestInfo, SaveError, SecretStore, create_collection, environment_path, free_path, io_error,
    is_invalid, load_info, named_info, save_environment, save_info, save_request, slug,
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
    let name = clean_name(&environment.name, "Environment");
    let mut number = 1;
    let mut free = name.clone();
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

fn clean_name(name: &str, default: &str) -> String {
    let edge = |c: char| c == '.' || c.is_whitespace();
    let name = name.replace(is_invalid, "-");
    let name: String = name.trim_matches(edge).chars().take(NAME_LIMIT).collect();
    match name.trim_end_matches(edge) {
        "" => default.into(),
        name => name.into(),
    }
}

pub fn export_collection(collection: &Collection) -> Result<Value, LoadError> {
    let root = &collection.root;
    let mut document = json(&collection.root_file);
    document["bundled"] = true.into();
    document["items"] = read_items(root, &collection.items, &collection.errors)?;
    if !collection.environments.is_empty() {
        let mut environments = collection.environments.clone();
        let variables = environments.iter_mut().flat_map(|e| &mut e.variables);
        for variable in variables.filter(|v| v.secret == Some(true)) {
            variable.value = None;
        }
        if !document["config"].is_object() {
            document["config"] = json!({});
        }
        document["config"]["environments"] = json(&environments);
    }
    Ok(document)
}

fn json<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or_default()
}

fn kind(item: &Value) -> &str {
    const KEYS: [(&str, &str); 5] = [
        ("items", "folder"),
        ("script", "script"),
        ("graphql", "graphql"),
        ("grpc", "grpc"),
        ("websocket", "websocket"),
    ];
    let named = item.pointer("/info/type").and_then(Value::as_str);
    let found = KEYS.iter().find(|(key, _)| item.get(key).is_some());
    named.or(found.map(|(_, kind)| *kind)).unwrap_or("http")
}

fn read_items(dir: &Path, items: &[Item], known: &[LoadError]) -> Result<Value, LoadError> {
    let mut list = Vec::new();
    for item in items {
        list.push(match &item.kind {
            ItemKind::Folder(children, _) => {
                let path = item.path.join("folder.yml");
                let is_broken = |e: &LoadError| matches!(e, LoadError::Parse { path: broken, .. } if *broken == path);
                let mut file = match known.iter().any(is_broken) {
                    true => InfoFile::default(),
                    false => load_info(&path)?,
                };
                named_info(&mut file.info, &item.name, "folder");
                let mut folder = json(&file);
                folder["items"] = read_items(&item.path, children, known)?;
                folder
            }
            ItemKind::Request(file) => {
                let mut file = file.as_ref().clone();
                let given = json(&file);
                named_info(&mut file.info, &item.name, kind(&given));
                json(&file)
            }
        });
    }
    let error = |path: &Path| {
        let path = path.to_path_buf();
        move |source| LoadError::Io { path, source }
    };
    let entries = fs::read_dir(dir).map_err(error(dir))?.flatten();
    let mut scripts: Vec<PathBuf> = entries
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "js") && path.is_file())
        .filter(|path| {
            !path
                .file_name()
                .is_some_and(|n| n.as_encoded_bytes()[0] == b'.')
        })
        .collect();
    scripts.sort();
    for path in scripts {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let script = fs::read_to_string(&path).map_err(error(&path))?;
        list.push(json!({"info": {"name": name, "type": "script"}, "script": script}));
    }
    Ok(list.into())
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
    given.other.remove("bundled");
    file.other.extend(given.other);
    save_info(&path, &file)?;
    write_items(root, &items)?;
    for environment in environments {
        import_environment(root, environment, store)?;
    }
    Ok(())
}

fn write_items(dir: &Path, items: &Value) -> Result<(), SaveError> {
    let items: Vec<&Value> = items.as_array().into_iter().flatten().collect();
    let mut ordered = items.iter().filter(|item| kind(item) != "script");
    let in_order = ordered.all(|i| i.pointer("/info/seq").is_some());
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
        if kind(item) == "script" {
            let name = item.pointer("/info/name").and_then(Value::as_str);
            let name = name.unwrap_or_default();
            let name = clean_name(name.strip_suffix(".js").unwrap_or(name), "script");
            let path = free_path(dir, &name, ".js");
            let script = item["script"].as_str().unwrap_or_default();
            fs::write(&path, script).map_err(io_error(&path))?;
        } else if kind(item) == "folder" {
            let mut file: InfoFile = read(dir, item)?;
            let children = file.other.remove("items").unwrap_or_default();
            let folder = free_path(dir, &complete(&mut file.info, "folder"), "");
            fs::create_dir(&folder).map_err(io_error(&folder))?;
            save_info(&folder.join("folder.yml"), &file)?;
            write_items(&folder, &children)?;
        } else {
            let mut file: RequestFile = read(dir, item)?;
            let name = complete(&mut file.info, kind(item));
            save_request(&free_path(dir, &name, ".yml"), &file)?;
        }
    }
    Ok(())
}
