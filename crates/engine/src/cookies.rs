use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use cookie::time::{Duration, OffsetDateTime};
use cookie_store::{CookieExpiration, CookieStore};
use reqwest::Url;
use reqwest::header::HeaderValue;
use serde_json::{Value, json};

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

    fn sent(&self, url: &Url) -> Vec<Value> {
        let store = self.store();
        let mut cookies = store.matches(url);
        cookies.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        let cookies = cookies.into_iter();
        cookies
            .map(|c| {
                json!({
                    "key": c.name(),
                    "value": c.value(),
                    "domain": String::from(&c.domain),
                    "path": String::from(&c.path),
                    "secure": c.secure().unwrap_or(false),
                    "httpOnly": c.http_only().unwrap_or(false),
                    "expires": match c.expires {
                        CookieExpiration::AtUtc(date) => Some(date.unix_timestamp() * 1000),
                        CookieExpiration::SessionEnd => None,
                    },
                })
            })
            .collect()
    }

    fn set(&self, item: &Value, url: &Url) {
        let text = |name: &str| item[name].as_str().map(String::from);
        let name = text("key").unwrap_or_default();
        let own = if name.starts_with("__Host-") {
            None
        } else {
            url.domain().map(String::from)
        };
        let mut cookie = cookie::Cookie::new(name, text("value").unwrap_or_default());
        if let Some(domain) = text("domain").or(own) {
            cookie.set_domain(domain);
        }
        if let Some(path) = text("path") {
            cookie.set_path(path);
        }
        cookie.set_secure(item["secure"] == true);
        cookie.set_http_only(item["httpOnly"] == true);
        if let Some(ms) = item["expires"].as_i64() {
            cookie.set_expires(OffsetDateTime::from_unix_timestamp(ms / 1000).ok());
        }
        if let Some(seconds) = item["maxAge"].as_i64() {
            cookie.set_max_age(Duration::seconds(seconds));
        }
        let _ = self.store().insert_raw(&cookie, url);
    }

    pub fn from_script(&self, call: &str, input: &Value) -> Result<Value, String> {
        if call == "cookies.clear" {
            self.clear();
            return Ok(Value::Null);
        }
        let text = input["url"].as_str().unwrap_or_default();
        let text = if text.contains("://") {
            text.into()
        } else {
            format!("http://{text}")
        };
        let url = Url::parse(&text).map_err(|e| format!("The URL is not valid: {e}"))?;
        let mut cookies = self.sent(&url);
        match call {
            "cookies.set" => {
                let items = input["cookies"].as_array().into_iter().flatten();
                items.for_each(|item| self.set(item, &url));
                Ok(Value::Null)
            }
            "cookies.delete" => {
                if input["name"].is_string() {
                    cookies.retain(|cookie| cookie["key"] == input["name"]);
                    cookies.sort_by_key(|cookie| cookie["path"] != url.path());
                    cookies.truncate(1);
                }
                for cookie in &cookies {
                    let part = |name: &str| cookie[name].as_str().unwrap_or_default();
                    self.store()
                        .remove(part("domain"), part("path"), part("key"));
                }
                Ok(Value::Null)
            }
            _ => Ok(cookies.into()),
        }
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
