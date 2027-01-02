use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::{Variable, chosen, value_text};

pub type Values = BTreeMap<String, Value>;
pub type ValueChanges = BTreeMap<String, Option<Value>>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scopes {
    pub process_env: BTreeMap<String, String>,
    pub global: Option<Values>,
    pub collection: Values,
    pub environment: Option<Values>,
    pub folder: Values,
    pub request: Values,
    pub runtime: Values,
    pub iteration: Values,
    pub prompts: BTreeMap<String, String>,
}

impl Scopes {
    pub fn texts(&self) -> BTreeMap<String, String> {
        let process_env = self.process_env.iter();
        let levels = [
            self.global.as_ref(),
            Some(&self.collection),
            self.environment.as_ref(),
            Some(&self.folder),
            Some(&self.request),
            Some(&self.runtime),
            Some(&self.iteration),
        ];
        process_env
            .map(|(name, value)| (format!("process.env.{name}"), value.clone()))
            .chain(
                levels
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|(name, value)| (name.clone(), json_text(value))),
            )
            .chain(self.prompts.clone())
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Changes {
    pub runtime: ValueChanges,
    pub global: ValueChanges,
    pub environment: ValueChanges,
    pub collection: ValueChanges,
    pub iteration: ValueChanges,
}

impl Changes {
    pub fn apply(&self, scopes: &mut Scopes) {
        change_values(&mut scopes.runtime, &self.runtime);
        change_values(&mut scopes.collection, &self.collection);
        change_values(&mut scopes.iteration, &self.iteration);
        if !self.global.is_empty() {
            change_values(scopes.global.get_or_insert_default(), &self.global);
        }
        if let Some(environment) = &mut scopes.environment {
            change_values(environment, &self.environment);
        }
    }

    pub fn extend(&mut self, later: Changes) {
        self.runtime.extend(later.runtime);
        self.global.extend(later.global);
        self.environment.extend(later.environment);
        self.collection.extend(later.collection);
        self.iteration.extend(later.iteration);
    }
}

pub fn change_values(values: &mut Values, changes: &ValueChanges) {
    for (name, value) in changes {
        match value {
            Some(value) => values.insert(name.clone(), value.clone()),
            None => values.remove(name),
        };
    }
}

pub fn change_variables(
    list: &mut Vec<Variable>,
    changes: &ValueChanges,
    secrets: &BTreeSet<String>,
) {
    for (name, value) in changes {
        let is_own =
            |v: &Variable| v.disabled != Some(true) && v.name.as_deref() == Some(name.as_str());
        let Some(value) = value else {
            list.retain(|v| !is_own(v));
            continue;
        };
        let value = Some(file_value(value));
        if !list.iter().any(is_own) {
            list.push(Variable {
                secret: secrets.contains(name).then_some(true),
                name: Some(name.clone()),
                value,
                disabled: None,
                other: Default::default(),
            });
            continue;
        }
        for variable in list.iter_mut().filter(|v| is_own(v)) {
            variable.value = value.clone();
        }
    }
}

pub fn json_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) if number.is_f64() => number.as_f64().unwrap_or_default().to_string(),
        other => other.to_string(),
    }
}

fn file_value(value: &Value) -> Value {
    let (kind, data) = match value {
        Value::Null => return "".into(),
        Value::String(_) => return value.clone(),
        Value::Number(_) => ("number", json_text(value)),
        Value::Bool(_) => ("boolean", json_text(value)),
        Value::Array(_) | Value::Object(_) => ("object", format!("{value:#}")),
    };
    json!({ "type": kind, "data": data })
}

pub(crate) fn typed_value(value: &Value) -> Option<Value> {
    if let Value::Array(variants) = value {
        return chosen(variants).and_then(typed_value);
    }
    let text = value_text(value)?;
    let has_kind = |parsed: &Value| match value["type"].as_str() {
        Some("number") => parsed.is_number(),
        Some("boolean") => parsed.is_boolean(),
        Some("object") => parsed.is_object() || parsed.is_array(),
        _ => false,
    };
    let parsed = serde_json::from_str(&text).ok().filter(has_kind);
    Some(parsed.unwrap_or(Value::String(text)))
}
