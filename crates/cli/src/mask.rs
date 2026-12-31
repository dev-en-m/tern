use std::collections::BTreeSet;

use collection::{Environment, ValueChanges, json_text};

const LOGIN_HEADERS: [&str; 19] = [
    "authorization",
    "proxy-authorization",
    "x-api-key",
    "x-auth-token",
    "x-csrf-token",
    "x-xsrf-token",
    "cookie",
    "set-cookie",
    "api-key",
    "x-access-token",
    "session-token",
    "x-session-token",
    "x-refresh-token",
    "x-id-token",
    "x-jwt-assertion",
    "client-secret",
    "secret-key",
    "x-wsse",
    "www-authenticate",
];
const CUT_LENGTH: usize = 40;

pub struct Mask {
    names: BTreeSet<String>,
    values: Vec<String>,
}

impl Mask {
    pub fn new(environment: &Environment) -> Self {
        let secrets = environment
            .variables
            .iter()
            .filter(|v| v.secret == Some(true));
        let mut mask = Self {
            names: secrets.clone().filter_map(|v| v.name.clone()).collect(),
            values: Vec::new(),
        };
        for value in secrets.filter_map(|v| v.text()) {
            mask.add(&value);
        }
        mask
    }

    pub fn add_changes(&mut self, changes: &ValueChanges) {
        for (name, value) in changes {
            if let (true, Some(value)) = (self.names.contains(name), value) {
                self.add(&json_text(value));
            }
        }
    }

    fn add(&mut self, value: &str) {
        let json = serde_json::Value::from(value).to_string();
        for form in [
            value.to_string(),
            json[1..json.len() - 1].to_string(),
            value.replace('\'', "\\'"),
        ]
        .into_iter()
        .chain(engine::encoded_forms(value))
        {
            if !form.is_empty() && !self.values.contains(&form) {
                self.values.push(form);
            }
        }
        self.values.sort_by_key(|v| std::cmp::Reverse(v.len()));
    }

    pub fn header(&self, name: &str, value: &str) -> String {
        if LOGIN_HEADERS.contains(&name.to_lowercase().as_str()) {
            return "***".into();
        }
        self.apply(value)
    }

    pub fn apply(&self, text: &str) -> String {
        let mut text = text.to_string();
        for value in &self.values {
            text = text.replace(value, "***");
            if text.contains('…') {
                let ends: Vec<usize> = value.char_indices().map(|(i, _)| i).collect();
                for end in ends.into_iter().take(CUT_LENGTH).skip(4).rev() {
                    text = text.replace(&format!("{}…", &value[..end]), "***…");
                }
            }
        }
        text
    }
}
