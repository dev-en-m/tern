use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use cookie_store::{CookieExpiration, CookieStore};
use reqwest::Url;
use reqwest::header::HeaderValue;

use crate::{CookieRow, expiry};

#[derive(Debug, Clone, Default)]
pub struct Cookies(Arc<Mutex<CookieStore>>);

impl Cookies {
    fn store(&self) -> MutexGuard<'_, CookieStore> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn pairs(&self, url: &Url) -> Vec<(String, String)> {
        let store = self.store();
        let mut cookies = store.matches(url);
        cookies.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        cookies
            .iter()
            .map(|c| (c.name().to_string(), c.value().to_string()))
            .collect()
    }

    pub(crate) fn merge(&self, header: &str, url: &Url) -> String {
        let mut pairs: Vec<(String, String)> = header
            .split(';')
            .filter_map(|pair| pair.split_once('='))
            .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
            .collect();
        for (name, value) in self.pairs(url) {
            match pairs.iter_mut().find(|(n, _)| *n == name) {
                Some(pair) => pair.1 = value,
                None => pairs.push((name, value)),
            }
        }
        text(&pairs)
    }

    pub fn rows(&self) -> Vec<CookieRow> {
        let mut rows: Vec<CookieRow> = self
            .store()
            .iter_unexpired()
            .map(|c| CookieRow {
                domain: String::from(&c.domain),
                path: String::from(&c.path),
                expires: match c.expires {
                    CookieExpiration::AtUtc(date) => expiry(date),
                    CookieExpiration::SessionEnd => "Session".into(),
                },
                ..CookieRow::new(c)
            })
            .collect();
        rows.sort_by(|a, b| (&a.domain, &a.name, &a.path).cmp(&(&b.domain, &b.name, &b.path)));
        rows
    }

    pub fn delete(&self, row: &CookieRow) {
        self.store().remove(&row.domain, &row.path, &row.name);
    }

    pub fn clear(&self) {
        self.store().clear();
    }
}

fn text(pairs: &[(String, String)]) -> String {
    let pairs: Vec<String> = pairs.iter().map(|(n, v)| format!("{n}={v}")).collect();
    pairs.join("; ")
}

impl reqwest::cookie::CookieStore for Cookies {
    fn set_cookies(&self, headers: &mut dyn Iterator<Item = &HeaderValue>, url: &Url) {
        let cookies = headers
            .filter_map(|header| std::str::from_utf8(header.as_bytes()).ok())
            .filter_map(|text| cookie::Cookie::parse(text.to_string()).ok());
        self.store().store_response_cookies(cookies, url);
    }

    fn cookies(&self, url: &Url) -> Option<HeaderValue> {
        let pairs = self.pairs(url);
        (!pairs.is_empty())
            .then(|| HeaderValue::from_str(&text(&pairs)).ok())
            .flatten()
    }
}
