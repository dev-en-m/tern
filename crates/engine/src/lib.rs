use std::collections::{BTreeMap, BTreeSet};
use std::error::Error as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use collection::{
    Assertion, Auth, AuthField, Body, BodyField, HttpDetails, MultipartEntry, MultipartKind,
    MultipartValue, ParamKind, Placement, Settings,
};
use reqwest::Url;
use reqwest::blocking::multipart::{Form, Part};
use reqwest::blocking::{Client, RequestBuilder};
use reqwest::header::CONTENT_TYPE;
use serde_json::Value;

mod dynamic;
mod oauth2;

pub use dynamic::iso_timestamp;
pub use oauth2::{TokenState, clear_token, get_token, token_state};

pub type Variables = BTreeMap<String, String>;

const NESTING: usize = 5;

#[derive(Debug, Clone)]
pub struct Options {
    pub variables: Variables,
    pub timeout: Duration,
    pub follow_redirects: bool,
    pub max_redirects: usize,
    pub encode_url: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            variables: Variables::new(),
            timeout: Duration::from_secs(30),
            follow_redirects: true,
            max_redirects: 5,
            encode_url: false,
        }
    }
}

impl Options {
    pub fn new(variables: Variables, settings: Option<&Settings>) -> Self {
        let default = Self::default();
        let settings = settings.cloned().unwrap_or_default();
        Self {
            variables,
            timeout: settings
                .timeout_ms()
                .map_or(default.timeout, Duration::from_millis),
            follow_redirects: settings
                .follow_redirects()
                .unwrap_or(default.follow_redirects),
            max_redirects: settings
                .max_redirects()
                .map_or(default.max_redirects, |n| n as usize),
            encode_url: settings.encode_url().unwrap_or(default.encode_url),
        }
    }

    fn redirect_policy(&self) -> reqwest::redirect::Policy {
        if self.follow_redirects && self.max_redirects > 0 {
            reqwest::redirect::Policy::limited(self.max_redirects)
        } else {
            reqwest::redirect::Policy::none()
        }
    }
}

fn variable_name(text: &str) -> String {
    let name = text.trim();
    name.strip_prefix("process.env[")
        .and_then(|rest| rest.strip_suffix(']'))
        .map(|key| format!("process.env.{}", key.trim_matches(['\'', '"'])))
        .unwrap_or_else(|| name.to_string())
}

fn replace(text: &str, variables: &Variables, depth: usize) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let Some(length) = rest[start + 2..].find("}}") else {
            break;
        };
        let end = start + length + 4;
        out.push_str(&rest[..start]);
        let name = variable_name(&rest[start + 2..end - 2]);
        match variables.get(&name) {
            Some(value) if depth > 0 => out.push_str(&replace(value, variables, depth - 1)),
            _ => match dynamic::value(&name) {
                Some(value) => out.push_str(&value),
                None => out.push_str(&rest[start..end]),
            },
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn each_string(value: &mut serde_json::Value, f: &mut impl FnMut(&mut String)) {
    match value {
        serde_json::Value::String(text) => f(text),
        serde_json::Value::Array(list) => list.iter_mut().for_each(|v| each_string(v, f)),
        serde_json::Value::Object(map) => map.values_mut().for_each(|v| each_string(v, f)),
        _ => {}
    }
}

pub fn interpolate(http: &HttpDetails, variables: &Variables) -> HttpDetails {
    let mut value = serde_json::to_value(http).expect("request is valid JSON");
    each_string(&mut value, &mut |text| {
        *text = replace(text, variables, NESTING);
    });
    serde_json::from_value(value).expect("interpolation keeps the shape")
}

pub fn missing_variables(http: &HttpDetails, variables: &Variables) -> Vec<String> {
    let mut value =
        serde_json::to_value(interpolate(http, variables)).expect("request is valid JSON");
    let mut missing = BTreeSet::new();
    each_string(&mut value, &mut |text| {
        let mut rest = text.as_str();
        while let Some(start) = rest.find("{{")
            && let Some(length) = rest[start + 2..].find("}}")
        {
            missing.insert(variable_name(&rest[start + 2..start + 2 + length]));
            rest = &rest[start + length + 4..];
        }
    });
    missing.into_iter().collect()
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub status_text: String,
    pub duration: Duration,
    pub size_bytes: usize,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub content_type: Option<String>,
    pub cookies: Vec<CookieRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieRow {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub expires: String,
    pub secure: bool,
    pub http_only: bool,
}

fn cookies(headers: &[(String, String)]) -> Vec<CookieRow> {
    headers
        .iter()
        .filter(|(name, _)| name == "set-cookie")
        .filter_map(|(_, value)| cookie::Cookie::parse(value.as_str()).ok())
        .map(|c| CookieRow {
            name: c.name().to_string(),
            value: c.value().to_string(),
            domain: c.domain().unwrap_or_default().to_string(),
            path: c.path().unwrap_or_default().to_string(),
            expires: c.expires_datetime().map_or_else(
                || "Session".to_string(),
                |d| {
                    format!(
                        "{} {:02}:{:02}:{:02} UTC",
                        d.date(),
                        d.hour(),
                        d.minute(),
                        d.second()
                    )
                },
            ),
            secure: c.secure().unwrap_or(false),
            http_only: c.http_only().unwrap_or(false),
        })
        .collect()
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("The URL is empty.")]
    EmptyUrl,
    #[error("The URL is not valid: {0}")]
    BadUrl(String),
    #[error("The method is not valid: {0}")]
    BadMethod(String),
    #[error("Could not connect: {0}")]
    Connect(String),
    #[error("The request timed out.")]
    Timeout,
    #[error("The request failed: {0}")]
    Request(String),
    #[error("The JSON body is not valid: {0}")]
    InvalidJson(String),
    #[error("The file was not found: {0}")]
    FileNotFound(PathBuf),
    #[error("{0}")]
    Script(String),
    #[error("OAuth 2: {0}")]
    OAuth2(String),
}

enum Payload {
    Empty,
    Raw(String, &'static str),
    Form(Vec<(String, String)>),
    Multipart(Form),
}

fn payload(http: &HttpDetails, base_dir: &Path) -> Result<Payload, EngineError> {
    let Some(BodyField::Known(body)) = &http.body else {
        return Ok(Payload::Empty);
    };
    Ok(match body {
        Body::Json { data } if data.trim().is_empty() => Payload::Empty,
        Body::Json { data } => {
            serde_json::from_str::<serde_json::Value>(data)
                .map_err(|e| EngineError::InvalidJson(e.to_string()))?;
            Payload::Raw(data.clone(), "application/json")
        }
        Body::Text { data } => Payload::Raw(data.clone(), "text/plain"),
        Body::Xml { data } => Payload::Raw(data.clone(), "application/xml"),
        Body::FormUrlencoded { data } => Payload::Form(
            data.iter()
                .filter(|e| enabled(e.disabled))
                .map(|e| (e.name.clone(), e.value.clone()))
                .collect(),
        ),
        Body::MultipartForm { data } => Payload::Multipart(multipart(data, base_dir)?),
    })
}

fn multipart(entries: &[MultipartEntry], base_dir: &Path) -> Result<Form, EngineError> {
    let mut form = Form::new();
    for entry in entries.iter().filter(|e| enabled(e.disabled)) {
        let values = match &entry.value {
            MultipartValue::One(value) => std::slice::from_ref(value),
            MultipartValue::Many(values) => values.as_slice(),
        };
        for value in values {
            form = match entry.kind {
                MultipartKind::Text => form.text(entry.name.clone(), value.clone()),
                MultipartKind::File => {
                    let path = base_dir.join(value);
                    let mut part =
                        Part::file(&path).map_err(|_| EngineError::FileNotFound(path.clone()))?;
                    if let Some(content_type) = &entry.content_type {
                        part = part
                            .mime_str(content_type)
                            .map_err(|e| EngineError::Request(describe(&e)))?;
                    }
                    form.part(entry.name.clone(), part)
                }
            };
        }
    }
    Ok(form)
}

fn describe(error: &reqwest::Error) -> String {
    let mut parts = vec![error.to_string()];
    let mut source = error.source();
    while let Some(e) = source {
        parts.push(e.to_string());
        source = e.source();
    }
    parts.join(": ")
}

fn enabled(disabled: Option<bool>) -> bool {
    disabled != Some(true)
}

fn component(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn build_url(http: &HttpDetails, encode: bool) -> Result<Url, EngineError> {
    let raw = http.url.as_deref().unwrap_or_default().trim();
    if raw.is_empty() {
        return Err(EngineError::EmptyUrl);
    }
    let raw = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("http://{raw}")
    };
    let mut url = Url::parse(&raw).map_err(|e| EngineError::BadUrl(format!("{raw} ({e})")))?;

    let path: Vec<String> = url
        .path()
        .split('/')
        .map(|segment| {
            segment
                .strip_prefix(':')
                .and_then(|name| {
                    http.params.iter().find(|p| {
                        p.kind == ParamKind::Path && p.name == name && enabled(p.disabled)
                    })
                })
                .map_or_else(|| segment.to_string(), |p| p.value.clone())
        })
        .collect();
    url.set_path(&path.join("/"));

    let query: Vec<_> = http
        .params
        .iter()
        .filter(|p| p.kind == ParamKind::Query)
        .collect();
    if !query.is_empty() {
        let part = |text: &str| {
            if encode {
                component(text)
            } else {
                text.to_string()
            }
        };
        let text: Vec<String> = query
            .into_iter()
            .filter(|p| enabled(p.disabled))
            .map(|p| format!("{}={}", part(&p.name), part(&p.value)))
            .collect();
        url.set_query(Some(&text.join("&")));
    }

    if let Some(AuthField::Known(Auth::Apikey {
        key: Some(key),
        value,
        placement: Some(Placement::Query),
    })) = &http.auth
    {
        url.query_pairs_mut()
            .append_pair(key, value.as_deref().unwrap_or_default());
    }
    if url.query() == Some("") {
        url.set_query(None);
    }
    Ok(url)
}

pub fn send(
    http: &HttpDetails,
    base_dir: &Path,
    options: &Options,
) -> Result<Response, EngineError> {
    let mut http = interpolate(http, &options.variables);
    oauth2::authorize(&mut http, options.timeout)?;
    let http = &http;
    let url = build_url(http, options.encode_url)?;
    let method_text = http.method.as_deref().unwrap_or("GET").to_uppercase();
    let method = reqwest::Method::from_bytes(method_text.as_bytes())
        .map_err(|_| EngineError::BadMethod(method_text.clone()))?;
    let payload = payload(http, base_dir)?;
    let has_content_type = http
        .headers
        .iter()
        .any(|h| enabled(h.disabled) && h.name.eq_ignore_ascii_case("content-type"));

    let result = Client::builder()
        .timeout(options.timeout)
        .redirect(options.redirect_policy())
        .build()
        .and_then(|client| {
            let request = with_headers_and_auth(client.request(method, url), http);
            let request = match payload {
                Payload::Empty => request,
                Payload::Raw(data, _) if has_content_type => request.body(data),
                Payload::Raw(data, content_type) => {
                    request.header(CONTENT_TYPE, content_type).body(data)
                }
                Payload::Form(pairs) => request.form(&pairs),
                Payload::Multipart(form) => request.multipart(form),
            };
            let start = Instant::now();
            let response = request.send()?;
            let status = response.status();
            let headers: Vec<(String, String)> = response
                .headers()
                .iter()
                .map(|(k, v)| {
                    (
                        k.to_string(),
                        String::from_utf8_lossy(v.as_bytes()).into_owned(),
                    )
                })
                .collect();
            let body = response.bytes()?.to_vec();
            Ok((status, headers, body, start.elapsed()))
        });
    let (status, headers, body, duration) = result.map_err(request_error)?;

    Ok(Response {
        status: status.as_u16(),
        status_text: status.canonical_reason().unwrap_or_default().to_string(),
        duration,
        size_bytes: body.len(),
        content_type: headers
            .iter()
            .find(|(k, _)| k == "content-type")
            .map(|(_, v)| v.clone()),
        cookies: cookies(&headers),
        headers,
        body,
    })
}

fn request_error(e: reqwest::Error) -> EngineError {
    if e.is_timeout() {
        EngineError::Timeout
    } else if e.is_connect() {
        EngineError::Connect(describe(&e))
    } else {
        EngineError::Request(describe(&e))
    }
}

fn with_headers_and_auth(mut request: RequestBuilder, http: &HttpDetails) -> RequestBuilder {
    for header in http.headers.iter().filter(|h| enabled(h.disabled)) {
        request = request.header(&header.name, &header.value);
    }
    if let Some(AuthField::Known(auth)) = &http.auth {
        request = match auth {
            Auth::Basic { username, password } => {
                request.basic_auth(username.as_deref().unwrap_or_default(), password.as_deref())
            }
            Auth::Bearer { token } => request.bearer_auth(token.as_deref().unwrap_or_default()),
            Auth::Apikey {
                key: Some(key),
                value,
                placement: None | Some(Placement::Header),
            } => request.header(key, value.as_deref().unwrap_or_default()),
            Auth::Apikey { .. } | Auth::Oauth2(_) => request,
        };
    }
    request
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AssertionResult {
    pub expression: String,
    pub operator: String,
    pub expected: String,
    pub actual: String,
    pub outcome: Outcome,
}

const SHOWN: usize = 200;

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
}

fn loose_eq(a: &Value, b: &Value) -> bool {
    a == b || text(a) == text(b)
}

fn lookup(expression: &str, response: &Response) -> Option<Option<Value>> {
    if expression == "res.status" {
        return Some(Some(response.status.into()));
    }
    if let Some(name) = expression.strip_prefix("res.headers.") {
        return Some(
            response
                .headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| Value::String(v.clone())),
        );
    }
    let path = expression.strip_prefix("res.body")?;
    if !(path.is_empty() || path.starts_with(['.', '['])) {
        return None;
    }
    let body = serde_json::from_slice(&response.body)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&response.body).into_owned()));
    let mut value = Some(body);
    for part in path.replace('[', ".[").split('.').filter(|p| !p.is_empty()) {
        let index = part
            .strip_prefix('[')
            .and_then(|p| p.strip_suffix(']'))
            .and_then(|i| i.parse::<usize>().ok());
        value = value.and_then(|v| match index {
            Some(i) => v.get(i).cloned(),
            None => v.get(part).cloned(),
        });
    }
    Some(value)
}

fn compare(operator: &str, actual: Option<&Value>, expected: &Value) -> Option<bool> {
    let equal = actual.is_some_and(|a| loose_eq(a, expected));
    Some(match operator {
        "isDefined" => actual.is_some(),
        "eq" => equal,
        "neq" => !equal,
        "contains" => match actual {
            Some(Value::Array(list)) => list.iter().any(|item| loose_eq(item, expected)),
            Some(other) => text(other).contains(&text(expected)),
            None => false,
        },
        "gt" | "gte" | "lt" | "lte" => match (actual.and_then(number), number(expected)) {
            (Some(a), Some(e)) => match operator {
                "gt" => a > e,
                "gte" => a >= e,
                "lt" => a < e,
                _ => a <= e,
            },
            _ => false,
        },
        _ => return None,
    })
}

fn shown(value: &Value) -> String {
    let text = text(value);
    match text.char_indices().nth(SHOWN) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

pub fn check(
    assertions: &[Assertion],
    response: &Response,
    variables: &Variables,
) -> Vec<AssertionResult> {
    assertions
        .iter()
        .filter(|a| a.disabled != Some(true))
        .map(|assertion| {
            let expression = assertion.expression.clone().unwrap_or_default();
            let operator = assertion.operator.clone().unwrap_or_default();
            let expected = replace(
                &assertion.value.as_ref().map(text).unwrap_or_default(),
                variables,
                NESTING,
            );
            let value =
                serde_json::from_str(&expected).unwrap_or_else(|_| Value::String(expected.clone()));
            let found = lookup(&expression, response);
            let outcome = match found
                .as_ref()
                .and_then(|actual| compare(&operator, actual.as_ref(), &value))
            {
                None => Outcome::Unsupported,
                Some(true) => Outcome::Passed,
                Some(false) => Outcome::Failed,
            };
            let actual = match found {
                None => String::new(),
                Some(None) => "undefined".to_string(),
                Some(Some(value)) => shown(&value),
            };
            AssertionResult {
                expression,
                operator,
                expected,
                actual,
                outcome,
            }
        })
        .collect()
}
