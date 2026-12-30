use std::fs;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::Response;

const RANDOM_LIMIT: u64 = 65536;

fn module(root: &str, folder: &str, name: &str) -> Result<Value, String> {
    let missing = |_| format!("Cannot find module {name}");
    let mut path = Path::new(folder).join(name);
    if path.extension().is_none() {
        path.set_extension("js");
    }
    let root = fs::canonicalize(root).map_err(missing)?;
    let path = fs::canonicalize(path).map_err(missing)?;
    if !path.starts_with(&root) {
        return Err(format!("The module {name} is outside the collection."));
    }
    let code = fs::read_to_string(&path).map_err(missing)?;
    Ok(json!({ "path": path, "folder": path.parent(), "code": code }))
}

pub fn call(
    name: &str,
    input: &Value,
    root: &str,
    response: Option<&Response>,
) -> Result<Value, String> {
    let text = |name: &str| input[name].as_str().unwrap_or_default();
    let key = || STANDARD.decode(text("key")).unwrap_or_default();
    match name {
        "module" => module(root, text("folder"), text("name")),
        "random" => match input["size"].as_u64() {
            Some(size @ 0..=RANDOM_LIMIT) => Ok(json!(engine::random_bytes(size as usize))),
            _ => Err(format!("The size must be from 0 to {RANDOM_LIMIT}.")),
        },
        "sign" => engine::sign(text("alg"), &key(), text("text").as_bytes()).map(Value::from),
        "verify" => {
            let (body, signature) = (text("text").as_bytes(), text("signature"));
            engine::verify(text("alg"), &key(), body, signature).map(Value::from)
        }
        _ => {
            let body = text("body");
            let bytes = response.map(|r| &*r.bytes).unwrap_or_default();
            let same = String::from_utf8_lossy(bytes) == body;
            Ok(STANDARD
                .encode(if same { bytes } else { body.as_bytes() })
                .into())
        }
    }
}
