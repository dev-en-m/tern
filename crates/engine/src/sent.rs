use std::sync::{Arc, Mutex};

use collection::{Body, BodyField, HttpDetails, MultipartKind};
use reqwest::Url;
use reqwest::blocking::{Body as SentBody, Request};
use reqwest::header::HeaderMap;

use crate::{component, enabled, part_values};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

pub type SentSlot = Arc<Mutex<Option<Sent>>>;

impl Sent {
    pub(crate) fn new(request: &Request, http: &HttpDetails) -> Self {
        let body = match &http.body {
            Some(BodyField::Known(Body::MultipartForm { data })) => {
                let mut lines = Vec::new();
                for entry in data.iter().filter(|e| enabled(e.disabled)) {
                    let mark = match entry.kind {
                        MultipartKind::Text => "",
                        MultipartKind::File => "@",
                    };
                    for value in part_values(entry) {
                        lines.push(format!("{}: {mark}{value}", entry.name));
                    }
                }
                lines.join("\n").into_bytes()
            }
            _ => {
                let bytes = request.body().and_then(SentBody::as_bytes);
                bytes.unwrap_or_default().to_vec()
            }
        };
        Self {
            method: request.method().to_string(),
            url: request.url().to_string(),
            headers: texts(request.headers()),
            body,
        }
    }
}

pub(crate) fn texts(headers: &HeaderMap) -> Vec<(String, String)> {
    let text = |value: &[u8]| match str::from_utf8(value) {
        Ok(text) => text.to_string(),
        Err(_) => value.iter().copied().map(char::from).collect(),
    };
    let headers = headers.iter();
    headers
        .map(|(name, value)| (name.to_string(), text(value.as_bytes())))
        .collect()
}

pub fn encoded_forms(text: &str) -> Vec<String> {
    let mut url = Url::parse("http://localhost").unwrap();
    let mut forms = vec![component(text)];
    url.query_pairs_mut().append_key_only(text);
    forms.extend(url.query().map(String::from));
    url.set_query(Some(text));
    forms.extend(url.query().map(String::from));
    url.set_path(text);
    forms.push(url.path()[1..].to_string());
    forms
}
