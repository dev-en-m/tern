use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::de::{Error, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

pub type Other = BTreeMap<String, Value>;

mod bundle;
mod curl;
mod graphql;
mod scopes;
mod workspace;

pub use bundle::{export_collection, import_collection, import_environment};
pub use curl::from_curl;
use scopes::typed_value;
pub use scopes::{
    Changes, Scopes, ValueChanges, Values, change_values, change_variables, json_text,
};
pub use workspace::{
    Workspace, add_to_workspace, create_workspace, load_workspace, remove_from_workspace,
    workspace_collections,
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RequestFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<RequestInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<HttpDetails>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "graphql")]
    pub graphql: Option<HttpDetails>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<Runtime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Settings>,
    #[serde(flatten)]
    pub other: Other,
}

impl RequestFile {
    pub fn is_graphql(&self) -> bool {
        let kind = self.info.as_ref().and_then(|info| info.other.get("type"));
        kind.is_some_and(|kind| kind == "graphql")
    }

    pub fn request(&self) -> HttpDetails {
        if !self.is_graphql() {
            return self.http.clone().unwrap_or_default();
        }
        let mut request = self.graphql.clone().unwrap_or_default();
        request.method.get_or_insert_with(|| "POST".into());
        request
            .body
            .get_or_insert_with(|| BodyField::Known(Body::Graphql(GraphqlBody::default())));
        request
    }

    pub fn set_request(&mut self, request: HttpDetails) {
        if self.is_graphql() {
            self.graphql = Some(request);
        } else {
            self.http = Some(request);
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(rename = "encodeUrl", default, skip_serializing_if = "Option::is_none")]
    pub encode_url: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<Value>,
    #[serde(
        rename = "followRedirects",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub follow_redirects: Option<Value>,
    #[serde(
        rename = "maxRedirects",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub max_redirects: Option<Value>,
    #[serde(flatten)]
    pub other: Other,
}

impl Settings {
    pub fn encode_url(&self) -> Option<bool> {
        self.encode_url.as_ref()?.as_bool()
    }

    pub fn timeout_ms(&self) -> Option<u64> {
        self.timeout.as_ref()?.as_u64().filter(|ms| *ms > 0)
    }

    pub fn follow_redirects(&self) -> Option<bool> {
        self.follow_redirects.as_ref()?.as_bool()
    }

    pub fn max_redirects(&self) -> Option<u64> {
        self.max_redirects.as_ref()?.as_u64()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Runtime {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<Script>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assertions: Vec<Assertion>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assertion {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RequestDefaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthField>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<KeyValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<Script>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Box<DefaultSettings>>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DefaultSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<Settings>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct InheritedSettings {
    pub settings: Settings,
    pub sources: BTreeMap<&'static str, AuthSource>,
}

type SettingField = fn(&mut Settings) -> &mut Option<Value>;

const SETTING_FIELDS: [(&str, SettingField); 4] = [
    ("encodeUrl", |s| &mut s.encode_url),
    ("timeout", |s| &mut s.timeout),
    ("followRedirects", |s| &mut s.follow_redirects),
    ("maxRedirects", |s| &mut s.max_redirects),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Script {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub code: String,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptLevel {
    Collection,
    Folder(String),
    Request,
}

impl std::fmt::Display for ScriptLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScriptLevel::Collection => write!(f, "collection"),
            ScriptLevel::Folder(name) => write!(f, "folder {name}"),
            ScriptLevel::Request => write!(f, "request"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptPlan {
    pub before: Vec<(ScriptLevel, String)>,
    pub after: Vec<(ScriptLevel, String)>,
    pub tests: Vec<(ScriptLevel, String)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    #[serde(flatten)]
    pub other: Other,
}

pub fn is_supported_action(action: &Value) -> bool {
    action["type"] == "set-variable" && action["phase"] == "after-response"
}

fn chosen(variants: &[Value]) -> Option<&Value> {
    variants
        .iter()
        .find(|v| v.get("selected") == Some(&Value::Bool(true)))
        .or(variants.first())
        .and_then(|v| v.get("value"))
}

fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        Value::Array(variants) => chosen(variants).and_then(value_text),
        Value::Object(typed) => typed.get("data").and_then(value_text),
        other => Some(json_text(other)),
    }
}

fn set_value_text(value: &mut Value, text: String) {
    let inner = match value {
        Value::Array(variants) => {
            let selected = variants.iter().position(|v| v["selected"] == true);
            variants
                .get_mut(selected.unwrap_or(0))
                .and_then(|v| v.get_mut("value"))
        }
        Value::Object(typed) => typed.get_mut("data"),
        _ => None,
    };
    match inner {
        Some(inner) => set_value_text(inner, text),
        None => *value = text.into(),
    }
}

impl Variable {
    pub fn text(&self) -> Option<String> {
        self.value.as_ref().and_then(value_text)
    }

    pub fn set_text(&mut self, text: String) {
        set_value_text(self.value.get_or_insert_default(), text);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Environment {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
    #[serde(skip)]
    pub path: PathBuf,
    #[serde(flatten)]
    pub other: Other,
}

pub fn possible_parents<'a>(environments: &'a [Environment], path: &Path) -> Vec<&'a str> {
    let parent = |e: &&'a Environment| {
        let name = e.parent()?;
        environments.iter().find(|e| e.is_named(name))
    };
    environments
        .iter()
        .filter(|e| {
            std::iter::successors(Some(*e), parent)
                .take(environments.len())
                .all(|e| e.path != path)
        })
        .map(|e| e.name.as_str())
        .collect()
}

impl Environment {
    pub fn set_parent(&mut self, name: Option<&str>) {
        match name {
            Some(name) => self.other.insert("extends".into(), name.into()),
            None => self.other.remove("extends"),
        };
    }

    pub fn parent(&self) -> Option<&str> {
        self.other.get("extends")?.as_str()
    }

    fn is_named(&self, name: &str) -> bool {
        self.name == name || self.path.file_stem().is_some_and(|stem| stem == name)
    }
}

pub fn environment_chain<'a>(
    environments: &'a [Environment],
    name: &str,
) -> (Vec<&'a Environment>, Option<String>) {
    let mut chain: Vec<&Environment> = environments
        .iter()
        .find(|e| e.name == name)
        .into_iter()
        .collect();
    while let Some(parent) = chain.last().and_then(|e| e.parent()) {
        let Some(found) = environments.iter().find(|e| e.is_named(parent)) else {
            chain.reverse();
            let warning = format!("The parent environment \"{parent}\" was not found.");
            return (chain, Some(warning));
        };
        let start = chain.iter().position(|e| e.path == found.path);
        if let Some(start) = start {
            let mut names: Vec<&str> = chain[start..].iter().map(|e| e.name.as_str()).collect();
            names.push(&found.name);
            let warning = format!("The environments extend each other: {}.", names.join(", "));
            chain.reverse();
            return (chain, Some(warning));
        }
        chain.push(found);
    }
    chain.reverse();
    (chain, None)
}

pub fn resolve_environment(environments: &[Environment], name: &str) -> Option<Environment> {
    let (mut chain, _) = environment_chain(environments, name);
    let mut environment = chain.pop()?.clone();
    let own = std::mem::take(&mut environment.variables);
    for parent in chain {
        merge_variables(&mut environment.variables, &parent.variables);
    }
    merge_variables(&mut environment.variables, &own);
    Some(environment)
}

fn merge_variables(merged: &mut Vec<Variable>, variables: &[Variable]) {
    for variable in variables.iter().filter(|v| v.disabled != Some(true)) {
        merged.retain(|v| v.name != variable.name);
        merged.push(variable.clone());
    }
}

impl Variable {
    fn is_secret(&self) -> bool {
        self.secret == Some(true)
    }
}

pub trait SecretStore {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
}

#[derive(Debug, Clone, Default)]
pub struct MemoryStore(Arc<Mutex<BTreeMap<String, String>>>);

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Option<String> {
        self.0.lock().unwrap().get(key).cloned()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

pub fn secret_key(root: &Path, environment: &str, name: &str) -> String {
    format!("{}|{environment}|{name}", root.display())
}

pub fn save_environment(
    root: &Path,
    environment: &Environment,
    store: &dyn SecretStore,
) -> Result<(), SaveError> {
    let key = |name: &str| secret_key(root, &environment.name, name);
    let previous: Vec<String> = load_yaml::<Environment>(&environment.path)
        .map(|old| {
            old.variables
                .into_iter()
                .filter(Variable::is_secret)
                .filter_map(|v| v.name)
                .collect()
        })
        .unwrap_or_default();
    let mut file = environment.clone();
    for variable in file.variables.iter_mut().filter(|v| v.is_secret()) {
        if let (Some(name), Some(text)) = (&variable.name, variable.text()) {
            store.set(&key(name), &text).map_err(SaveError::Secret)?;
        }
        variable.value = None;
    }
    for name in previous {
        let still_secret = file
            .variables
            .iter()
            .any(|v| v.is_secret() && v.name.as_deref() == Some(name.as_str()));
        if !still_secret {
            store.delete(&key(&name)).map_err(SaveError::Secret)?;
        }
    }
    save_file(&environment.path, &file)
}

fn is_invalid(c: char) -> bool {
    c.is_control() || r#"/\:*?"<>|"#.contains(c)
}

fn environment_path(root: &Path, name: &str, current: Option<&Path>) -> Result<PathBuf, SaveError> {
    if name.is_empty() || name.starts_with('.') || name.ends_with('.') || name.contains(is_invalid)
    {
        return Err(SaveError::Name(
            r#"The name is not valid. Do not use / \ : * ? " < > | or a dot at the start or the end."#
                .into(),
        ));
    }
    let dir = root.join("environments");
    let path = dir.join(format!("{name}.yml"));
    let name_used = load_environments(&dir, &mut Vec::new())
        .iter()
        .any(|e| Some(e.path.as_path()) != current && e.name.to_lowercase() == name.to_lowercase());
    let same_file =
        current.is_some_and(|c| fs::canonicalize(c).ok() == fs::canonicalize(&path).ok());
    if name_used || (path.exists() && !same_file) {
        return Err(SaveError::Name(format!(
            "An environment with the name {name} exists."
        )));
    }
    Ok(path)
}

fn secret_names(environment: &Environment) -> Vec<String> {
    environment
        .variables
        .iter()
        .filter(|v| v.is_secret())
        .filter_map(|v| v.name.clone())
        .collect()
}

fn copy_secrets(
    root: &Path,
    environment: &Environment,
    name: &str,
    store: &dyn SecretStore,
) -> Result<(), SaveError> {
    for variable in secret_names(environment) {
        if let Some(value) = store.get(&secret_key(root, &environment.name, &variable)) {
            store
                .set(&secret_key(root, name, &variable), &value)
                .map_err(SaveError::Secret)?;
        }
    }
    Ok(())
}

fn delete_secrets(
    root: &Path,
    environment: &Environment,
    store: &dyn SecretStore,
) -> Result<(), SaveError> {
    for variable in secret_names(environment) {
        store
            .delete(&secret_key(root, &environment.name, &variable))
            .map_err(SaveError::Secret)?;
    }
    Ok(())
}

pub fn create_environment(root: &Path, name: &str) -> Result<PathBuf, SaveError> {
    let name = name.trim();
    let path = environment_path(root, name, None)?;
    let dir = root.join("environments");
    fs::create_dir_all(&dir).map_err(io_error(&dir))?;
    write_new(&path, &serde_json::json!({ "name": name, "variables": [] }))?;
    Ok(path)
}

pub fn copy_environment(
    root: &Path,
    source: &Path,
    name: &str,
    store: &dyn SecretStore,
) -> Result<PathBuf, SaveError> {
    let name = name.trim();
    let mut environment: Environment = load_yaml(source)?;
    let path = environment_path(root, name, None)?;
    copy_secrets(root, &environment, name, store)?;
    environment.name = name.into();
    save_file(&path, &environment)?;
    Ok(path)
}

pub fn rename_environment(
    root: &Path,
    source: &Path,
    name: &str,
    store: &dyn SecretStore,
) -> Result<PathBuf, SaveError> {
    let name = name.trim();
    let old = Environment {
        path: source.to_path_buf(),
        ..load_yaml(source)?
    };
    if old.name == name {
        return Ok(source.to_path_buf());
    }
    let path = environment_path(root, name, Some(source))?;
    copy_secrets(root, &old, name, store)?;
    let renamed = Environment {
        name: name.into(),
        ..old.clone()
    };
    save_file(source, &renamed)?;
    fs::rename(source, &path).map_err(io_error(source))?;
    for mut child in load_environments(&root.join("environments"), &mut Vec::new()) {
        if child.parent().is_some_and(|parent| old.is_named(parent)) {
            child.set_parent(Some(name));
            save_file(&child.path, &child)?;
        }
    }
    delete_secrets(root, &old, store)?;
    Ok(path)
}

pub fn delete_environment(
    root: &Path,
    path: &Path,
    store: &dyn SecretStore,
) -> Result<(), SaveError> {
    let environment: Environment = load_yaml(path)?;
    delete_secrets(root, &environment, store)?;
    delete_item(path)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequestInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u32>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HttpDetails {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<Param>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<KeyValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<BodyField>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthField>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParamKind {
    Query,
    Path,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    pub value: String,
    #[serde(rename = "type")]
    pub kind: ParamKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    #[serde(flatten)]
    pub other: Other,
}

fn plain_text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    match Value::deserialize(deserializer)? {
        Value::Null => Ok(String::new()),
        Value::String(text) => Ok(text),
        value @ (Value::Bool(_) | Value::Number(_)) => Ok(json_text(&value)),
        _ => Err(D::Error::custom("The value is not text.")),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyValue {
    #[serde(deserialize_with = "plain_text")]
    pub name: String,
    #[serde(default, deserialize_with = "plain_text")]
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BodyField {
    Known(Body),
    Variants(Vec<BodyVariant>),
    Unsupported(Value),
}

impl BodyField {
    pub fn selected(self) -> Option<BodyField> {
        let BodyField::Variants(mut variants) = self else {
            return Some(self);
        };
        let index = selected_variant(&variants);
        (index < variants.len()).then(|| BodyField::Known(variants.swap_remove(index).body))
    }
}

pub fn selected_variant(variants: &[BodyVariant]) -> usize {
    variants
        .iter()
        .position(|v| v.selected == Some(true))
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BodyVariant {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
    pub body: Body,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Body {
    Json {
        data: String,
    },
    Text {
        data: String,
    },
    Xml {
        data: String,
    },
    Sparql {
        data: String,
    },
    Graphql(GraphqlBody),
    FormUrlencoded {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        data: Vec<KeyValue>,
    },
    MultipartForm {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        data: Vec<MultipartEntry>,
    },
    File {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        data: Vec<FileEntry>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GraphqlBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variables: Option<String>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FileEntry {
    pub file_path: String,
    pub content_type: String,
    pub selected: bool,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MultipartKind {
    Text,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MultipartValue {
    One(#[serde(deserialize_with = "plain_text")] String),
    Many(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultipartEntry {
    #[serde(deserialize_with = "plain_text")]
    pub name: String,
    #[serde(rename = "type")]
    pub kind: MultipartKind,
    pub value: MultipartValue,
    #[serde(
        rename = "contentType",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AuthField {
    Keyword(String),
    Known(Auth),
    Unsupported(Value),
}

impl AuthField {
    pub fn is_inherit(&self) -> bool {
        matches!(self, AuthField::Keyword(word) if word == "inherit")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthSource {
    Request,
    Folder(String),
    Collection,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Auth {
    Basic {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        username: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<String>,
    },
    Bearer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
    },
    Digest {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        username: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<String>,
    },
    Wsse {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        username: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<String>,
    },
    Apikey {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placement: Option<Placement>,
    },
    Ntlm {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        username: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        domain: Option<String>,
    },
    Oauth1(Box<OAuth1>),
    Oauth2(Box<OAuth2>),
    Awsv4(Box<AwsV4>),
    #[serde(rename = "akamai-edgegrid")]
    EdgeGrid(Box<EdgeGrid>),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuth1 {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumer_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumer_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callback_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verifier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_key: Option<PrivateKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realm: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_body_hash: Option<bool>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PrivateKey {
    #[serde(rename = "type")]
    pub kind: PrivateKeyKind,
    #[serde(default)]
    pub value: String,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrivateKeyKind {
    #[default]
    Text,
    File,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AwsV4 {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_access_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeGrid {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(rename = "baseURL")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers_to_sign: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_body_size: Option<Value>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuth2 {
    pub flow: OAuth2Flow,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callback_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pkce: Option<Pkce>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credentials: Option<Credentials>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_owner: Option<ResourceOwner>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_config: Option<TokenConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<OAuth2Settings>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuth2Flow {
    ClientCredentials,
    AuthorizationCode,
    Implicit,
    ResourceOwnerPasswordCredentials,
}

impl OAuth2Flow {
    pub fn needs_browser(self) -> bool {
        matches!(self, Self::AuthorizationCode | Self::Implicit)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Pkce {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Credentials {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<CredentialPlacement>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialPlacement {
    BasicAuthHeader,
    Body,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResourceOwner {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TokenConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<TokenPlacement>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenPlacement {
    Header(String),
    Query(String),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuth2Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_fetch_token: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_refresh_token: Option<bool>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Placement {
    Header,
    Query,
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("cannot read {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot parse {path}: {message}")]
    Parse { path: PathBuf, message: String },
    #[error("{path} is not a collection: opencollection.yml is missing")]
    NotCollection { path: PathBuf },
    #[error("This is a .bru collection. Convert it with Open collection, or with tern import bru.")]
    BruCollection { path: PathBuf },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InfoFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<RequestInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<RequestDefaults>,
    #[serde(flatten)]
    pub other: Other,
}

#[derive(Debug)]
pub struct Collection {
    pub root: PathBuf,
    pub root_file: InfoFile,
    pub items: Vec<Item>,
    pub environments: Vec<Environment>,
    pub process_env: BTreeMap<String, String>,
    pub workspace: Option<Workspace>,
    pub errors: Vec<LoadError>,
}

fn merge_headers(
    merged: &mut Vec<(KeyValue, AuthSource)>,
    headers: &[KeyValue],
    source: AuthSource,
) {
    for header in headers.iter().filter(|h| h.disabled != Some(true)) {
        let new = (header.clone(), source.clone());
        match merged
            .iter_mut()
            .find(|(h, _)| h.name.eq_ignore_ascii_case(&header.name))
        {
            Some(old) => *old = new,
            None => merged.push(new),
        }
    }
}

pub fn variable_values(list: &[Variable]) -> Values {
    list.iter()
        .filter(|v| v.disabled != Some(true))
        .filter_map(|v| Some((v.name.clone()?, v.value.as_ref().and_then(typed_value)?)))
        .collect()
}

impl Collection {
    pub fn snapshot(&self) -> Collection {
        Collection {
            root: self.root.clone(),
            root_file: self.root_file.clone(),
            items: self.items.clone(),
            environments: self.environments.clone(),
            process_env: self.process_env.clone(),
            workspace: self.workspace.clone(),
            errors: Vec::new(),
        }
    }

    pub fn enabled_actions<'a>(&'a self, path: &Path, request: &'a RequestFile) -> Vec<&'a Value> {
        self.root_file
            .request
            .iter()
            .chain(self.folders(path).into_iter().map(|(_, defaults)| defaults))
            .map(|defaults| &defaults.other)
            .chain(request.runtime.iter().map(|runtime| &runtime.other))
            .filter_map(|other| other.get("actions")?.as_array())
            .flatten()
            .filter(|action| action["disabled"] != true)
            .collect()
    }

    pub fn actions(&self, path: &Path, request: &RequestFile) -> Vec<(String, String)> {
        let mut actions: Vec<(String, String)> = Vec::new();
        for action in self.enabled_actions(path, request) {
            let text = |pointer: &str| {
                action
                    .pointer(pointer)
                    .and_then(value_text)
                    .unwrap_or_default()
            };
            let (name, expression) = (text("/variable/name"), text("/selector/expression"));
            if !is_supported_action(action) || name.is_empty() {
                continue;
            }
            match actions.iter_mut().find(|(n, _)| *n == name) {
                Some(entry) => entry.1 = expression,
                None => actions.push((name, expression)),
            }
        }
        actions
    }

    pub fn scripts(&self, path: &Path, request: &RequestFile) -> ScriptPlan {
        let none = Vec::new();
        let mut levels: Vec<(ScriptLevel, &Vec<Script>)> = vec![(
            ScriptLevel::Collection,
            self.root_file
                .request
                .as_ref()
                .map_or(&none, |d| &d.scripts),
        )];
        for (name, defaults) in self.folders(path) {
            levels.push((ScriptLevel::Folder(name.to_string()), &defaults.scripts));
        }
        levels.push((
            ScriptLevel::Request,
            request.runtime.as_ref().map_or(&none, |r| &r.scripts),
        ));
        let of = |kind: &str, levels: &mut dyn Iterator<Item = &(ScriptLevel, &Vec<Script>)>| {
            levels
                .flat_map(|(level, scripts)| {
                    scripts
                        .iter()
                        .filter(|s| s.kind == kind)
                        .map(|s| (level.clone(), s.code.clone()))
                })
                .collect::<Vec<_>>()
        };
        let sequential = self
            .root_file
            .other
            .get("extensions")
            .and_then(|e| e.pointer("/bruno/scripts/flow"))
            == Some(&Value::String("sequential".into()));
        let after = |kind: &str| {
            if sequential {
                of(kind, &mut levels.iter())
            } else {
                of(kind, &mut levels.iter().rev())
            }
        };
        ScriptPlan {
            before: of("before-request", &mut levels.iter()),
            after: after("after-response"),
            tests: after("tests"),
        }
    }

    pub fn name(&self) -> String {
        name_of(self.root_file.info.as_ref(), &self.root)
    }

    pub fn load_secrets(&mut self, store: &dyn SecretStore) {
        workspace::load_secrets(&self.root, &mut self.environments, store);
        if let Some(workspace) = &mut self.workspace {
            workspace.load_secrets(store);
        }
    }

    pub fn environment(&self, name: &str) -> Option<&Environment> {
        self.environments.iter().find(|e| e.name == name)
    }

    pub fn environment_chain(&self, name: &str) -> (Vec<&Environment>, Option<String>) {
        environment_chain(&self.environments, name)
    }

    pub fn resolved_environment(&self, name: &str) -> Option<Environment> {
        resolve_environment(&self.environments, name)
    }

    pub fn folders(&self, path: &Path) -> Vec<(&str, &RequestDefaults)> {
        let mut folders = Vec::new();
        let mut items = self.items.as_slice();
        while let Some((name, children, defaults)) =
            items.iter().find_map(|item| match &item.kind {
                ItemKind::Folder(children, defaults) if path.starts_with(&item.path) => {
                    Some((item.name.as_str(), children, defaults))
                }
                _ => None,
            })
        {
            folders.push((name, defaults));
            items = children;
        }
        folders
    }

    pub fn folder_paths(&self) -> Vec<(PathBuf, String)> {
        fn walk(items: &[Item], prefix: &str, paths: &mut Vec<(PathBuf, String)>) {
            for item in items {
                if let ItemKind::Folder(children, _) = &item.kind {
                    let name = format!("{prefix}{}", item.name);
                    paths.push((item.path.clone(), name.clone()));
                    walk(children, &format!("{name} / "), paths);
                }
            }
        }
        let mut paths = vec![(self.root.clone(), self.name())];
        walk(&self.items, "", &mut paths);
        paths
    }

    fn siblings(&self, path: &Path) -> &[Item] {
        let mut items = self.items.as_slice();
        while let Some(children) = items.iter().find_map(|item| match &item.kind {
            ItemKind::Folder(children, _) if path != item.path && path.starts_with(&item.path) => {
                Some(children)
            }
            _ => None,
        }) {
            items = children;
        }
        items
    }

    pub fn shift_item(&self, path: &Path, down: bool) -> Result<(), SaveError> {
        let items = self.siblings(path);
        let Some(item) = items.iter().find(|item| item.path == path) else {
            return Ok(());
        };
        let items: Vec<&Item> = items
            .iter()
            .filter(|other| other.is_folder() == item.is_folder())
            .collect();
        let mut order = items.clone();
        let from = order.iter().take_while(|item| item.path != path).count();
        let to = if down { from + 1 } else { from.wrapping_sub(1) };
        if to >= order.len() {
            return Ok(());
        }
        order.swap(from, to);
        let mut seqs: Vec<u32> = items.iter().filter_map(|item| item.seq).collect();
        if seqs.len() < items.len() || seqs.windows(2).any(|pair| pair[0] == pair[1]) {
            seqs = (1..).take(items.len()).collect();
        }
        for (item, seq) in order.into_iter().zip(seqs) {
            if item.seq != Some(seq) {
                edit_info(&item.path, |info| info.seq = Some(seq))?;
            }
        }
        Ok(())
    }

    pub fn inherited_headers(&self, path: &Path) -> Vec<(KeyValue, AuthSource)> {
        let mut merged = Vec::new();
        if let Some(defaults) = &self.root_file.request {
            merge_headers(&mut merged, &defaults.headers, AuthSource::Collection);
        }
        for (name, defaults) in self.folders(path) {
            merge_headers(
                &mut merged,
                &defaults.headers,
                AuthSource::Folder(name.to_string()),
            );
        }
        merged
    }

    pub fn headers(&self, path: &Path, request: &[KeyValue]) -> Vec<KeyValue> {
        let mut merged = self.inherited_headers(path);
        merge_headers(&mut merged, request, AuthSource::Request);
        merged.into_iter().map(|(header, _)| header).collect()
    }

    pub fn settings(&self, path: &Path, request: Option<&Settings>) -> InheritedSettings {
        let http = |d: &RequestDefaults| {
            d.settings
                .as_ref()
                .and_then(|s| s.http.clone())
                .unwrap_or_default()
        };
        let mut levels = vec![(request.cloned().unwrap_or_default(), AuthSource::Request)];
        levels.extend(
            self.folders(path)
                .into_iter()
                .rev()
                .map(|(name, d)| (http(d), AuthSource::Folder(name.to_string()))),
        );
        levels.push((
            self.root_file
                .request
                .as_ref()
                .map(http)
                .unwrap_or_default(),
            AuthSource::Collection,
        ));
        let mut result = InheritedSettings {
            settings: Settings {
                other: levels[0].0.other.clone(),
                ..Settings::default()
            },
            sources: BTreeMap::new(),
        };
        for (name, field) in SETTING_FIELDS {
            if let Some((value, source)) = levels.iter_mut().find_map(|(settings, source)| {
                field(settings)
                    .clone()
                    .filter(|v| v != "inherit")
                    .map(|v| (v, source.clone()))
            }) {
                *field(&mut result.settings) = Some(value);
                result.sources.insert(name, source);
            }
        }
        result
    }

    pub fn auth(
        &self,
        path: &Path,
        request: Option<&AuthField>,
    ) -> (Option<AuthField>, AuthSource) {
        if !request.is_some_and(AuthField::is_inherit) {
            return (request.cloned(), AuthSource::Request);
        }
        let concrete = |d: &RequestDefaults| d.auth.clone().filter(|a| !a.is_inherit());
        self.folders(path)
            .into_iter()
            .rev()
            .find_map(|(name, defaults)| {
                concrete(defaults).map(|auth| (Some(auth), AuthSource::Folder(name.to_string())))
            })
            .unwrap_or_else(|| {
                (
                    self.root_file.request.as_ref().and_then(concrete),
                    AuthSource::Collection,
                )
            })
    }

    pub fn variables(
        &self,
        path: &Path,
        environment: Option<&Environment>,
        request: &RequestFile,
    ) -> BTreeMap<String, String> {
        self.scopes(path, environment, request).texts()
    }

    pub fn scopes(
        &self,
        path: &Path,
        environment: Option<&Environment>,
        request: &RequestFile,
    ) -> Scopes {
        let collection = self.root_file.request.as_ref();
        Scopes {
            process_env: self.process_env.clone(),
            global: self
                .workspace
                .as_ref()
                .and_then(Workspace::environment)
                .map(|e| variable_values(&e.variables)),
            collection: variable_values(collection.map_or(&[], |defaults| &defaults.variables)),
            environment: environment.map(|e| variable_values(&e.variables)),
            folder: self
                .folders(path)
                .into_iter()
                .flat_map(|(_, defaults)| variable_values(&defaults.variables))
                .collect(),
            request: variable_values(request.runtime.as_ref().map_or(&[], |r| &r.variables)),
            ..Default::default()
        }
    }

    pub fn change_variables(&mut self, changes: &ValueChanges) -> Result<(), SaveError> {
        if changes.is_empty() {
            return Ok(());
        }
        let defaults = self.root_file.request.get_or_insert_default();
        change_variables(&mut defaults.variables, changes, &Default::default());
        save_info(&self.root.join("opencollection.yml"), &self.root_file)
    }

    pub fn find(&self, path: &Path) -> Option<&RequestFile> {
        fn walk<'a>(items: &'a [Item], path: &Path) -> Option<&'a RequestFile> {
            items.iter().find_map(|item| match &item.kind {
                ItemKind::Request(file) if item.path == path => Some(file.as_ref()),
                ItemKind::Request(_) => None,
                ItemKind::Folder(children, _) => walk(children, path),
            })
        }
        walk(&self.items, path)
    }

    pub fn find_mut(&mut self, path: &Path) -> Option<&mut RequestFile> {
        fn walk<'a>(items: &'a mut [Item], path: &Path) -> Option<&'a mut RequestFile> {
            items.iter_mut().find_map(|item| match &mut item.kind {
                ItemKind::Request(file) if item.path == path => Some(file.as_mut()),
                ItemKind::Request(_) => None,
                ItemKind::Folder(children, _) => walk(children, path),
            })
        }
        walk(&mut self.items, path)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("cannot write {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Load(#[from] LoadError),
    #[error("cannot save a secret value: {0}")]
    Secret(String),
    #[error("{0}")]
    Name(String),
}

pub fn load_info(path: &Path) -> Result<InfoFile, LoadError> {
    if is_folder_file(path) && !path.exists() {
        return Ok(InfoFile::default());
    }
    load_yaml(path)
}

pub fn save_info(path: &Path, file: &InfoFile) -> Result<(), SaveError> {
    let mut file = file.clone();
    let named = file.info.as_ref().is_some_and(|info| info.name.is_some());
    if is_folder_file(path) && !named {
        let folder = path.parent().and_then(Path::file_name).unwrap_or_default();
        named_info(&mut file.info, &folder.to_string_lossy(), "folder");
    }
    save_file(path, &file)
}

fn is_folder_file(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == "folder.yml")
}

pub fn save_request(path: &Path, file: &RequestFile) -> Result<(), SaveError> {
    save_file(path, file)
}

pub fn save_file<T: Serialize>(path: &Path, file: &T) -> Result<(), SaveError> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = path.with_file_name(format!(".{name}.tmp"));
    serde_saphyr::to_string(file)
        .map_err(std::io::Error::other)
        .and_then(|text| fs::write(&temp, text))
        .and_then(|()| {
            fs::rename(&temp, path).inspect_err(|_| {
                let _ = fs::remove_file(&temp);
            })
        })
        .map_err(|source| SaveError::Io {
            path: path.to_path_buf(),
            source,
        })
}

#[derive(Debug, Clone)]
pub struct Item {
    pub path: PathBuf,
    pub name: String,
    pub seq: Option<u32>,
    pub tags: Vec<String>,
    pub kind: ItemKind,
}

impl Item {
    fn is_folder(&self) -> bool {
        matches!(self.kind, ItemKind::Folder(..))
    }
}

#[derive(Debug, Clone)]
pub enum ItemKind {
    Folder(Vec<Item>, RequestDefaults),
    Request(Box<RequestFile>),
}

struct LongNumbers(Value);

impl<'de> Deserialize<'de> for LongNumbers {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(LongNumbersVisitor)
    }
}

struct LongNumbersVisitor;

impl<'de> Visitor<'de> for LongNumbersVisitor {
    type Value = LongNumbers;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<LongNumbers, E> {
        Ok(LongNumbers(value.into()))
    }

    fn visit_i64<E>(self, value: i64) -> Result<LongNumbers, E> {
        Ok(LongNumbers(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<LongNumbers, E> {
        Ok(LongNumbers(value.into()))
    }

    fn visit_i128<E>(self, value: i128) -> Result<LongNumbers, E> {
        Ok(LongNumbers(value.to_string().into()))
    }

    fn visit_u128<E>(self, value: u128) -> Result<LongNumbers, E> {
        Ok(LongNumbers(value.to_string().into()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<LongNumbers, E> {
        Ok(LongNumbers(value.into()))
    }

    fn visit_str<E>(self, value: &str) -> Result<LongNumbers, E> {
        Ok(LongNumbers(value.into()))
    }

    fn visit_unit<E>(self) -> Result<LongNumbers, E> {
        Ok(LongNumbers(Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<LongNumbers, A::Error> {
        let mut list = Vec::new();
        while let Some(LongNumbers(value)) = seq.next_element()? {
            list.push(value);
        }
        Ok(LongNumbers(list.into()))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<LongNumbers, A::Error> {
        let mut object = serde_json::Map::new();
        while let Some((name, LongNumbers(value))) = map.next_entry::<String, _>()? {
            object.insert(name, value);
        }
        Ok(LongNumbers(object.into()))
    }
}

fn load_yaml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, LoadError> {
    let text = fs::read_to_string(path).map_err(|source| LoadError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let options = serde_saphyr::options! {
        strict_booleans: true,
        allow_numeric_underscores: false,
    };
    serde_saphyr::from_str_with_options(&text, options.clone()).or_else(|e| {
        serde_saphyr::from_str_with_options(&text, options)
            .ok()
            .and_then(|LongNumbers(value)| serde_json::from_value(value).ok())
            .ok_or_else(|| LoadError::Parse {
                path: path.to_path_buf(),
                message: e.to_string(),
            })
    })
}

pub fn load_request(path: &Path) -> Result<RequestFile, LoadError> {
    load_yaml(path)
}

pub fn load_collection(root: &Path) -> Result<Collection, LoadError> {
    let path = root.to_path_buf();
    let root_yml = root.join("opencollection.yml");
    if !root_yml.exists() {
        if root.join("bruno.json").exists() {
            return Err(LoadError::BruCollection { path });
        }
        return Err(LoadError::NotCollection { path });
    }
    let root_file: InfoFile = load_yaml(&root_yml)?;
    let mut skip = vec![String::from("environments")];
    if let Some(Value::Array(ignore)) = root_file
        .other
        .get("extensions")
        .and_then(|e| e.pointer("/bruno/ignore"))
    {
        skip.extend(ignore.iter().filter_map(|v| v.as_str().map(String::from)));
    }
    let mut errors = Vec::new();
    let items = load_dir(root, &skip, &mut errors);
    let environments = load_environments(&root.join("environments"), &mut errors);
    let process_env = load_dot_env(&root.join(".env"), &mut errors);
    Ok(Collection {
        root: path,
        root_file,
        items,
        environments,
        process_env,
        workspace: root.ancestors().find_map(load_workspace),
        errors,
    })
}

fn load_dot_env(path: &Path, errors: &mut Vec<LoadError>) -> BTreeMap<String, String> {
    if !path.exists() {
        return BTreeMap::new();
    }
    dotenvy::from_path_iter(path)
        .and_then(|pairs| pairs.collect::<Result<BTreeMap<_, _>, _>>())
        .unwrap_or_else(|e| {
            errors.push(LoadError::Parse {
                path: path.to_path_buf(),
                message: e.to_string(),
            });
            BTreeMap::new()
        })
}

impl RequestInfo {
    pub fn tags(&self) -> Vec<String> {
        let tags = self.other.get("tags").and_then(Value::as_array);
        let tags = tags.into_iter().flatten();
        tags.filter_map(|tag| tag.as_str().map(String::from))
            .collect()
    }
}

pub fn load_environment(path: &Path) -> Result<Environment, LoadError> {
    load_yaml::<Environment>(path).map(|environment| Environment {
        path: path.to_path_buf(),
        ..environment
    })
}

fn load_environments(dir: &Path, errors: &mut Vec<LoadError>) -> Vec<Environment> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut environments: Vec<Environment> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "yml"))
        .filter_map(|p| load_environment(&p).map_err(|e| errors.push(e)).ok())
        .collect();
    environments.sort_by(|a, b| a.name.cmp(&b.name));
    environments
}

fn name_of(info: Option<&RequestInfo>, path: &Path) -> String {
    info.and_then(|i| i.name.clone()).unwrap_or_else(|| {
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    })
}

const SYMBOLS: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

fn name_key(name: &str) -> (Vec<(usize, char)>, Reverse<&str>) {
    let place = |c: char| SYMBOLS.find(c).unwrap_or(SYMBOLS.len());
    let letters = name.chars().flat_map(char::to_lowercase);
    (letters.map(|c| (place(c), c)).collect(), Reverse(name))
}

fn in_order(mut items: Vec<Item>) -> Vec<Item> {
    items.sort_by(|a, b| name_key(&a.name).cmp(&name_key(&b.name)));
    let (folders, mut requests): (Vec<_>, Vec<_>) = items.into_iter().partition(Item::is_folder);
    let (mut placed, mut list): (Vec<_>, Vec<_>) = folders
        .into_iter()
        .partition(|item| item.seq.is_some_and(|seq| seq > 0));
    placed.sort_by_key(|item| item.seq);
    let mut shared = 0;
    let mut before = None;
    for item in placed {
        let seq = item.seq.unwrap_or_default();
        shared += usize::from(before == Some(seq));
        before = Some(seq);
        list.insert((seq as usize - 1 + shared).min(list.len()), item);
    }
    requests.sort_by_key(|item| (item.seq.is_none(), item.seq));
    list.extend(requests);
    list
}

fn load_dir(dir: &Path, skip: &[String], errors: &mut Vec<LoadError>) -> Vec<Item> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(source) => {
            errors.push(LoadError::Io {
                path: dir.to_path_buf(),
                source,
            });
            return Vec::new();
        }
    };
    let mut items = Vec::new();
    for path in entries.flatten().map(|e| e.path()) {
        let file_name = path.file_name().unwrap_or_default().to_string_lossy();
        if file_name.starts_with('.') || skip.iter().any(|s| *s == file_name) {
            continue;
        }
        if path.is_dir() {
            let folder_yml = path.join("folder.yml");
            let file = if folder_yml.exists() {
                load_yaml::<InfoFile>(&folder_yml)
                    .map_err(|e| errors.push(e))
                    .ok()
            } else {
                None
            };
            let (info, defaults) = file.map_or((None, None), |f| (f.info, f.request));
            let children = load_dir(&path, skip, errors);
            items.push(Item {
                name: info
                    .as_ref()
                    .and_then(|i| i.name.clone())
                    .unwrap_or_else(|| file_name.into_owned()),
                tags: info.as_ref().map(RequestInfo::tags).unwrap_or_default(),
                seq: info.and_then(|i| i.seq),
                path,
                kind: ItemKind::Folder(children, defaults.unwrap_or_default()),
            });
        } else if path.extension().is_some_and(|e| e == "yml")
            && file_name != "folder.yml"
            && file_name != "opencollection.yml"
        {
            match load_request(&path) {
                Ok(file) => items.push(Item {
                    name: name_of(file.info.as_ref(), &path),
                    seq: file.info.as_ref().and_then(|i| i.seq),
                    tags: file
                        .info
                        .as_ref()
                        .map(RequestInfo::tags)
                        .unwrap_or_default(),
                    path,
                    kind: ItemKind::Request(Box::new(file)),
                }),
                Err(e) => errors.push(e),
            }
        }
    }
    in_order(items)
}

const NAME_LIMIT: usize = 60;
const RESERVED: [&str; 3] = ["folder.yml", "opencollection.yml", "environments"];

pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.chars().take(NAME_LIMIT).collect();
    match out.trim_end_matches('-') {
        "" => "untitled".to_string(),
        slug => slug.to_string(),
    }
}

fn free_path(dir: &Path, base: &str, extension: &str) -> PathBuf {
    (1..)
        .map(|n| match n {
            1 => dir.join(format!("{base}{extension}")),
            n => dir.join(format!("{base}-{n}{extension}")),
        })
        .find(|path| !path.exists() && !RESERVED.iter().any(|name| path.ends_with(name)))
        .unwrap_or_default()
}

fn next_seq(dir: &Path) -> u32 {
    load_dir(dir, &[String::from("environments")], &mut Vec::new())
        .iter()
        .filter_map(|item| item.seq)
        .max()
        .map_or(1, |seq| seq + 1)
}

fn io_error(path: &Path) -> impl FnOnce(std::io::Error) -> SaveError + '_ {
    move |source| SaveError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn write_new(path: &Path, value: &Value) -> Result<(), SaveError> {
    serde_saphyr::to_string(value)
        .map_err(std::io::Error::other)
        .and_then(|text| fs::write(path, text))
        .map_err(io_error(path))
}

pub fn create_collection(parent: &Path, name: &str) -> Result<PathBuf, SaveError> {
    let root = free_path(parent, &slug(name), "");
    fs::create_dir(&root).map_err(io_error(&root))?;
    write_new(
        &root.join("opencollection.yml"),
        &serde_json::json!({
            "opencollection": "1.0.0",
            "info": { "name": name },
            "bundled": false,
            "extensions": { "bruno": { "ignore": ["node_modules", ".git"] } }
        }),
    )?;
    Ok(root)
}

pub fn create_folder(parent: &Path, name: &str) -> Result<PathBuf, SaveError> {
    let seq = next_seq(parent);
    let folder = free_path(parent, &slug(name), "");
    fs::create_dir(&folder).map_err(io_error(&folder))?;
    write_new(
        &folder.join("folder.yml"),
        &serde_json::json!({ "info": { "name": name, "type": "folder", "seq": seq } }),
    )?;
    Ok(folder)
}

pub fn create_request(folder: &Path, name: &str) -> Result<PathBuf, SaveError> {
    let http = HttpDetails {
        method: Some("GET".into()),
        url: Some(String::new()),
        ..Default::default()
    };
    create_request_with(folder, name, &http)
}

pub fn create_request_with(
    folder: &Path,
    name: &str,
    http: &HttpDetails,
) -> Result<PathBuf, SaveError> {
    let seq = next_seq(folder);
    let path = free_path(folder, &slug(name), ".yml");
    write_new(
        &path,
        &serde_json::json!({
            "info": { "name": name, "type": "http", "seq": seq },
            "http": http
        }),
    )?;
    Ok(path)
}

pub fn create_graphql_request(folder: &Path, name: &str) -> Result<PathBuf, SaveError> {
    let seq = next_seq(folder);
    let path = free_path(folder, &slug(name), ".yml");
    write_new(
        &path,
        &serde_json::json!({
            "info": { "name": name, "type": "graphql", "seq": seq },
            "graphql": { "method": "POST", "url": "" }
        }),
    )?;
    Ok(path)
}

fn info_mut<'a>(info: &'a mut Option<RequestInfo>, kind: &str) -> &'a mut RequestInfo {
    info.get_or_insert_with(|| RequestInfo {
        name: None,
        seq: None,
        other: Other::from([("type".to_string(), Value::from(kind))]),
    })
}

fn named_info(info: &mut Option<RequestInfo>, name: &str, kind: &str) {
    info_mut(info, kind).name = Some(name.to_string());
}

fn edit_info(path: &Path, edit: impl FnOnce(&mut RequestInfo)) -> Result<(), SaveError> {
    if path.is_dir() {
        let file = path.join("folder.yml");
        let mut folder = load_info(&file)?;
        edit(info_mut(&mut folder.info, "folder"));
        save_info(&file, &folder)
    } else {
        let mut request = load_request(path)?;
        edit(info_mut(&mut request.info, "http"));
        save_request(path, &request)
    }
}

fn extension(path: &Path) -> &'static str {
    if path.is_dir() { "" } else { ".yml" }
}

fn copy_all(source: &Path, target: &Path) -> std::io::Result<()> {
    if !source.is_dir() {
        return fs::copy(source, target).map(|_| ());
    }
    fs::create_dir(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        copy_all(&entry.path(), &target.join(entry.file_name()))?;
    }
    Ok(())
}

pub fn duplicate_item(path: &Path, name: &str) -> Result<PathBuf, SaveError> {
    let folder = path.parent().unwrap_or(path);
    let seq = next_seq(folder);
    let target = free_path(folder, &slug(name), extension(path));
    let copied = copy_all(path, &target)
        .map_err(io_error(path))
        .and_then(|()| {
            edit_info(&target, |info| {
                info.name = Some(name.to_string());
                info.seq = Some(seq);
            })
        });
    if let Err(error) = copied {
        if target.exists() {
            delete_item(&target)?;
        }
        return Err(error);
    }
    Ok(target)
}

pub fn move_item(path: &Path, folder: &Path) -> Result<PathBuf, SaveError> {
    if folder.starts_with(path) {
        return Err(SaveError::Name(
            "A folder cannot move into itself.".to_string(),
        ));
    }
    let seq = next_seq(folder);
    let base = path.file_stem().unwrap_or_default().to_string_lossy();
    let target = free_path(folder, &base, extension(path));
    fs::rename(path, &target).map_err(io_error(path))?;
    edit_info(&target, |info| info.seq = Some(seq))?;
    Ok(target)
}

pub fn rename_item(path: &Path, name: &str) -> Result<PathBuf, SaveError> {
    edit_info(path, |info| info.name = Some(name.to_string()))?;
    let base = slug(name);
    if path.file_stem().is_some_and(|stem| *stem == *base) {
        return Ok(path.to_path_buf());
    }
    let target = free_path(path.parent().unwrap_or(path), &base, extension(path));
    fs::rename(path, &target).map_err(io_error(path))?;
    Ok(target)
}

pub fn delete_item(path: &Path) -> Result<(), SaveError> {
    if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
    .map_err(io_error(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::value::{BytesDeserializer, Error};

    #[test]
    fn bytes_are_not_a_value() {
        let bytes = BytesDeserializer::<Error>::new(b"a");
        let error = LongNumbers::deserialize(bytes).err().unwrap();
        assert!(error.to_string().ends_with("expected a value"));
    }
}
