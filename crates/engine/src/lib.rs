use std::collections::{BTreeMap, BTreeSet};
use std::error::Error as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use collection::{
    Auth, AuthField, Body, BodyField, FileEntry, GraphqlBody, HttpDetails, KeyValue,
    MultipartEntry, MultipartKind, MultipartValue, ParamKind, Placement, Settings,
};
use encoding_rs::{Encoding, UTF_8};
use hyper::ext::ReasonPhrase;
use reqwest::Url;
use reqwest::blocking::RequestBuilder;
use reqwest::blocking::multipart::{Form, Part};
use reqwest::header::CONTENT_TYPE;

mod authorization;
mod certificate;
mod client;
mod code;
mod cookies;
mod curl;
mod digest;
mod dynamic;
mod hash;
mod keys;
mod live;
mod ntlm;
mod oauth1;
mod oauth2;
mod sent;
mod signed;

pub use authorization::{Authorization, code_challenge, start_authorization};
pub use client::Tls;
pub use code::{Code, languages, to_code};
pub use cookies::Cookies;
pub use curl::to_curl;
pub use dynamic::iso_timestamp;
pub use keys::{random_bytes, sign, verify};
pub use live::Live;
pub use oauth2::{TokenState, clear_token, get_token, token_state};
pub use sent::{Sent, SentSlot, encoded_forms};
pub use signed::aws_files;

pub type Variables = BTreeMap<String, String>;

const NESTING: usize = 5;
const SPARQL_TYPE: &str = "application/sparql-query";
const FILE_TYPE: &str = "application/octet-stream";

#[derive(Debug, Clone)]
pub struct Options {
    pub variables: Variables,
    pub timeout: Duration,
    pub follow_redirects: bool,
    pub max_redirects: usize,
    pub encode_url: bool,
    pub config: serde_json::Value,
    pub tls: Tls,
    pub cookies: Option<Cookies>,
    pub aws_files: Vec<PathBuf>,
    pub live: Option<Live>,
    pub sent: Option<SentSlot>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            variables: Variables::new(),
            timeout: Duration::from_secs(30),
            follow_redirects: true,
            max_redirects: 5,
            encode_url: false,
            config: serde_json::Value::Null,
            tls: Tls::default(),
            cookies: None,
            aws_files: Vec::new(),
            live: None,
            sent: None,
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
            ..default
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
    fill(text, variables, depth, false)
}

fn fill(text: &str, variables: &Variables, depth: usize, json: bool) -> String {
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
            Some(value) if depth > 0 => out.push_str(&fill(value, variables, depth - 1, json)),
            _ => match dynamic::value(&name) {
                Some(value) if json => {
                    let quoted = serde_json::Value::from(value).to_string();
                    out.push_str(&quoted[1..quoted.len() - 1]);
                }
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

pub fn interpolate_text(text: &str, variables: &Variables) -> String {
    replace(text, variables, NESTING)
}

pub fn interpolate(http: &HttpDetails, variables: &Variables) -> HttpDetails {
    let mut http = http.clone();
    let json = |text: &mut String| *text = fill(text, variables, NESTING, true);
    match &mut http.body {
        Some(BodyField::Known(Body::Json { data })) => json(data),
        Some(BodyField::Known(Body::Graphql(body))) => [&mut body.query, &mut body.variables]
            .into_iter()
            .flatten()
            .for_each(json),
        _ => {}
    }
    let mut value = serde_json::to_value(http).expect("request is valid JSON");
    each_string(&mut value, &mut |text| {
        *text = replace(text, variables, NESTING);
    });
    serde_json::from_value(value).expect("interpolation keeps the shape")
}

fn unresolved(mut value: serde_json::Value) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    each_string(&mut value, &mut |text| {
        let mut rest = text.as_str();
        while let Some(start) = rest.find("{{")
            && let Some(length) = rest[start + 2..].find("}}")
        {
            names.insert(variable_name(&rest[start + 2..start + 2 + length]));
            rest = &rest[start + length + 4..];
        }
    });
    names
}

fn request_value(http: &HttpDetails, variables: &Variables) -> serde_json::Value {
    serde_json::to_value(interpolate(http, variables)).expect("request is valid JSON")
}

pub fn missing_variables(http: &HttpDetails, variables: &Variables) -> Vec<String> {
    unresolved(request_value(http, variables))
        .into_iter()
        .filter(|name| !name.starts_with('?'))
        .collect()
}

fn drop_disabled(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Array(list) => {
            list.retain(|item| item["disabled"] != true);
            list.iter_mut().for_each(drop_disabled);
        }
        serde_json::Value::Object(map) => map.values_mut().for_each(drop_disabled),
        _ => {}
    }
}

pub fn prompts(http: &HttpDetails, variables: &Variables) -> Vec<String> {
    let mut value = request_value(http, variables);
    drop_disabled(&mut value);
    unresolved(value)
        .into_iter()
        .filter_map(|name| name.strip_prefix('?').map(String::from))
        .filter(|name| !name.is_empty())
        .collect()
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub duration: Duration,
    pub size_bytes: usize,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub content_type: Option<String>,
    pub cookies: Vec<CookieRow>,
}

impl Response {
    pub fn text(&self) -> String {
        self.text_of(&self.body)
    }

    pub fn text_of(&self, bytes: &[u8]) -> String {
        let kind = self.content_type.as_deref().unwrap_or_default();
        let charset = kind.split(';').find_map(|part| {
            let (name, value) = part.split_once('=')?;
            let is_charset = name.trim().eq_ignore_ascii_case("charset");
            is_charset.then(|| value.trim().trim_matches('"'))
        });
        let encoding = charset.and_then(|name| Encoding::for_label(name.as_bytes()));
        encoding.unwrap_or(UTF_8).decode(bytes).0.into_owned()
    }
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

fn expiry(d: cookie::time::OffsetDateTime) -> String {
    format!(
        "{} {:02}:{:02}:{:02} UTC",
        d.date(),
        d.hour(),
        d.minute(),
        d.second()
    )
}

impl CookieRow {
    fn new(c: &cookie::Cookie) -> Self {
        CookieRow {
            name: c.name().to_string(),
            value: c.value().to_string(),
            domain: c.domain().unwrap_or_default().to_string(),
            path: c.path().unwrap_or_default().to_string(),
            expires: c
                .expires_datetime()
                .map_or_else(|| "Session".to_string(), expiry),
            secure: c.secure().unwrap_or(false),
            http_only: c.http_only().unwrap_or(false),
        }
    }
}

fn cookies(headers: &[(String, String)]) -> Vec<CookieRow> {
    headers
        .iter()
        .filter(|(name, _)| name == "set-cookie")
        .filter_map(|(_, value)| cookie::Cookie::parse(value.as_str()).ok())
        .map(|c| CookieRow::new(&c))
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
    #[error("The GraphQL variables are not valid JSON: {0}")]
    InvalidVariables(String),
    #[error("The file was not found: {0}")]
    FileNotFound(PathBuf),
    #[error("{0}")]
    Script(String),
    #[error("A script skipped the request.")]
    Skipped,
    #[error("{0}")]
    Network(String),
    #[error("{0}")]
    Auth(String),
    #[error("OAuth 2: {0}")]
    OAuth2(String),
}

enum Payload {
    Empty,
    Raw(reqwest::blocking::Body, &'static str),
    Form(Vec<(String, String)>),
    Multipart(Form),
}

pub fn strip_json_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(['"', '/']) {
        let (head, tail) = rest.split_at(start);
        out.push_str(head);
        let comment = if tail.starts_with("//") {
            Some(tail.find('\n').unwrap_or(tail.len()))
        } else {
            let text = tail.strip_prefix("/*");
            text.and_then(|t| t.find("*/")).map(|length| length + 4)
        };
        let end = if let Some(end) = comment {
            let line = out.rfind('\n').map_or(0, |at| at + 1);
            let is_alone = out[line..].trim().is_empty();
            let after = tail[end..].find('\n').map(|at| end + at + 1);
            let after = after.filter(|next| is_alone && tail[end..*next].trim().is_empty());
            if is_alone {
                out.truncate(line);
            }
            after.unwrap_or(end)
        } else {
            let end = if tail.starts_with('"') {
                string_end(tail)
            } else {
                1
            };
            out.push_str(&tail[..end]);
            end
        };
        rest = &tail[end..];
    }
    out + rest
}

fn json_body(data: &str) -> String {
    let data = strip_json_comments(data);
    match serde_json::from_str::<serde_json::Value>(&data) {
        Ok(_) => data.trim().to_string(),
        Err(_) => data,
    }
}

fn string_end(text: &str) -> usize {
    let mut escaped = false;
    text[1..]
        .find(|c| {
            let closes = c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            closes
        })
        .map_or(text.len(), |end| end + 2)
}

fn graphql_variables(body: &GraphqlBody) -> String {
    let text = strip_json_comments(body.variables.as_deref().unwrap_or_default());
    if text.trim().is_empty() {
        "{}".into()
    } else {
        text
    }
}

fn graphql_text(body: &GraphqlBody) -> String {
    let query = serde_json::Value::from(body.query.as_deref().unwrap_or_default());
    format!(
        "{{\"query\":{query},\"variables\":{}}}",
        graphql_variables(body)
    )
}

fn selected_file(files: &[FileEntry]) -> Option<&FileEntry> {
    files.iter().find(|file| file.selected)
}

fn place_file_type(http: &mut HttpDetails) {
    let Some(BodyField::Known(Body::File { data })) = &http.body else {
        return;
    };
    let kind = selected_file(data).map(|file| file.content_type.clone());
    if let Some(value) = kind.filter(|kind| !kind.is_empty()) {
        http.headers
            .retain(|h| !h.name.eq_ignore_ascii_case("content-type"));
        http.headers.push(header("Content-Type", value));
    }
}

fn payload(http: &HttpDetails, base_dir: &Path) -> Result<Payload, EngineError> {
    let Some(BodyField::Known(body)) = &http.body else {
        return Ok(Payload::Empty);
    };
    Ok(match body {
        Body::Json { data } => {
            let data = json_body(data);
            if data.trim().is_empty() {
                return Ok(Payload::Empty);
            }
            Payload::Raw(data.into(), "application/json")
        }
        Body::Text { data } => Payload::Raw(data.clone().into(), "text/plain"),
        Body::Xml { data } => Payload::Raw(data.clone().into(), "application/xml"),
        Body::Sparql { data } => Payload::Raw(data.clone().into(), SPARQL_TYPE),
        Body::Graphql(body) => {
            serde_json::from_str::<serde_json::Value>(&graphql_variables(body))
                .map_err(|e| EngineError::InvalidVariables(e.to_string()))?;
            Payload::Raw(graphql_text(body).into(), "application/json")
        }
        Body::File { data } => {
            let content = match selected_file(data) {
                Some(file) => {
                    let path = base_dir.join(&file.file_path);
                    std::fs::read(&path).map_err(|_| EngineError::FileNotFound(path))?
                }
                None => Vec::new(),
            };
            Payload::Raw(content.into(), FILE_TYPE)
        }
        Body::FormUrlencoded { data } => Payload::Form(
            data.iter()
                .filter(|e| enabled(e.disabled))
                .map(|e| (e.name.clone(), e.value.clone()))
                .collect(),
        ),
        Body::MultipartForm { data }
            if own_type(http).is_some_and(|kind| kind.starts_with(FORM_TYPE))
                && data.iter().all(|e| matches!(e.kind, MultipartKind::Text)) =>
        {
            let pairs = data.iter().filter(|e| enabled(e.disabled)).flat_map(|e| {
                let values = part_values(e).iter();
                values.map(|value| (e.name.clone(), value.clone()))
            });
            Payload::Form(pairs.collect())
        }
        Body::MultipartForm { data } => Payload::Multipart(multipart(data, base_dir)?),
    })
}

const FORM_TYPE: &str = "application/x-www-form-urlencoded";

fn own_type(http: &HttpDetails) -> Option<String> {
    let mut headers = http.headers.iter().filter(|h| enabled(h.disabled));
    let header = headers.find(|h| h.name.eq_ignore_ascii_case("content-type"))?;
    Some(header.value.trim().to_lowercase())
}

fn multipart_type(http: &HttpDetails, boundary: &str) -> String {
    let own = own_type(http).filter(|kind| kind.starts_with("multipart/"));
    let own = own.unwrap_or_else(|| "multipart/form-data".into());
    let parts = own.split(';').map(str::trim);
    let mut parts: Vec<&str> = parts.filter(|p| !p.starts_with("boundary=")).collect();
    let boundary = format!("boundary={boundary}");
    parts.push(&boundary);
    parts.join("; ")
}

fn part_values(entry: &MultipartEntry) -> &[String] {
    match &entry.value {
        MultipartValue::One(value) => std::slice::from_ref(value),
        MultipartValue::Many(values) => values,
    }
}

fn form_name(text: &str) -> String {
    text.replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn multipart(entries: &[MultipartEntry], base_dir: &Path) -> Result<Form, EngineError> {
    let mut form = Form::new().percent_encode_noop();
    for entry in entries.iter().filter(|e| enabled(e.disabled)) {
        for value in part_values(entry) {
            let mut part = match entry.kind {
                MultipartKind::Text => Part::text(value.clone()),
                MultipartKind::File => {
                    let path = base_dir.join(value);
                    let part = Part::file(&path);
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    part.map_err(|_| EngineError::FileNotFound(path.clone()))?
                        .file_name(form_name(&name))
                }
            };
            if let Some(content_type) = entry.content_type.as_ref().filter(|t| !t.is_empty()) {
                part = part
                    .mime_str(content_type)
                    .map_err(|e| EngineError::Request(describe(e)))?;
            }
            form = form.part(form_name(&entry.name), part);
        }
    }
    Ok(form)
}

fn describe(error: reqwest::Error) -> String {
    let error = error.without_url();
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

fn asks_for_login(method: &str, url: &Url, response: &reqwest::blocking::Response) -> bool {
    let asked = response.url();
    let same = asked == url || (method == "GET" && asked.origin() == url.origin());
    response.status() == reqwest::StatusCode::UNAUTHORIZED && same
}

fn target(url: &Url) -> String {
    match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_string(),
    }
}

fn path_segment(segment: &str, value: impl Fn(&str) -> Option<String>) -> String {
    if let Some(name) = segment.strip_prefix(':') {
        return value(name).unwrap_or_else(|| segment.to_string());
    }
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let call = segment.strip_suffix(')').and_then(|s| s.split_once('('));
    if !call.is_some_and(|(name, _)| name.chars().all(|c| word(c) || ".-".contains(c))) {
        return segment.to_string();
    }
    let mut parts = segment.split(':');
    let mut text = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let (name, rest) = part.split_at(part.find(|c| !word(c)).unwrap_or(part.len()));
        match value(name).filter(|value| !value.is_empty()) {
            Some(value) => text += &value,
            None => text += &format!(":{name}"),
        }
        text += rest;
    }
    text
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
            path_segment(segment, |name| {
                let mut params = http.params.iter();
                let param = params
                    .find(|p| p.kind == ParamKind::Path && p.name == name && enabled(p.disabled));
                param.map(|p| p.value.clone())
            })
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
        let bare = |name: &str| {
            let mut names = url.query().unwrap_or_default().split('&');
            names.any(|text| text == name || text == component(name))
        };
        let text: Vec<String> = query
            .into_iter()
            .filter(|p| enabled(p.disabled))
            .map(|p| match part(&p.name) {
                name if p.value.is_empty() && bare(&p.name) => name,
                name => format!("{name}={}", part(&p.value)),
            })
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
    oauth2::authorize(&mut http, base_dir, options)?;
    drop_replaced_header(&mut http);
    place_file_type(&mut http);
    let url = build_url(&http, options.encode_url)?;
    if let Some(cookies) = &options.cookies {
        for header in &mut http.headers {
            if header.name.eq_ignore_ascii_case("cookie") {
                header.value = cookies.merge(&header.value, &url);
            }
        }
    }
    place_wsse(&mut http)?;
    let method_text = http.method.as_deref().unwrap_or("GET").to_uppercase();
    let method = reqwest::Method::from_bytes(method_text.as_bytes())
        .map_err(|_| EngineError::BadMethod(method_text.clone()))?;
    let mut builder = client::client(url.as_str(), base_dir, options)?;
    if let Some(cookies) = &options.cookies {
        builder = builder.cookie_provider(Arc::new(cookies.clone()));
    }
    let ntlm = matches!(http.auth, Some(AuthField::Known(Auth::Ntlm { .. })));
    if ntlm {
        builder = builder.http1_only();
    }
    let redirect = if signed::is_signed(&http) {
        reqwest::redirect::Policy::none()
    } else {
        options.redirect_policy()
    };
    let client = builder.redirect(redirect).build().map_err(request_error)?;
    let start = Instant::now();
    let first = client.request(method.clone(), url.clone());
    let mut response = exchange(first, &http, base_dir, options)?;
    if let Some(answer) = digest::answer(&http, &method_text, &url, &response)? {
        http.headers.push(header("Authorization", answer));
        let request = client.request(method, response.url().clone());
        response = exchange(request, &http, base_dir, options)?;
    } else if ntlm {
        http.headers
            .retain(|h| !h.name.eq_ignore_ascii_case("authorization"));
        response = ntlm::answer(&http, &method_text, &url, response, |target, message| {
            let mut signed = http.clone();
            signed.headers.push(header("Authorization", message));
            let request = client.request(method.clone(), target.clone());
            exchange(request, &signed, base_dir, options)
        })?;
    }
    let status = response.status();
    let headers = sent::texts(response.headers());
    let mut result = Response {
        status: status.as_u16(),
        status_text: match response.extensions().get::<ReasonPhrase>() {
            Some(reason) if !reason.as_bytes().is_empty() => {
                String::from_utf8_lossy(reason.as_bytes()).into_owned()
            }
            _ => status.canonical_reason().unwrap_or_default().to_string(),
        },
        url: response.url().to_string(),
        duration: start.elapsed(),
        size_bytes: 0,
        content_type: headers
            .iter()
            .find(|(k, _)| k == "content-type")
            .map(|(_, v)| v.clone()),
        cookies: cookies(&headers),
        headers,
        body: Vec::new(),
    };
    if live::is_stream(result.content_type.as_deref()) {
        let live = options.live.as_ref();
        return Ok(live::read(response, result, start, live, options.timeout));
    }
    result.body = response.bytes().map_err(request_error)?.to_vec();
    result.duration = start.elapsed();
    result.size_bytes = result.body.len();
    Ok(result)
}

fn exchange(
    request: RequestBuilder,
    http: &HttpDetails,
    base_dir: &Path,
    options: &Options,
) -> Result<reqwest::blocking::Response, EngineError> {
    let has_content_type = own_type(http).is_some();
    let request = with_headers_and_auth(request, http);
    let mut kind = None;
    let request = match payload(http, base_dir)? {
        Payload::Empty => request,
        Payload::Raw(data, _) if has_content_type => request.body(data),
        Payload::Raw(data, content_type) => request.header(CONTENT_TYPE, content_type).body(data),
        Payload::Form(pairs) => request.form(&pairs),
        Payload::Multipart(form) => {
            kind = Some(multipart_type(http, form.boundary()));
            request.multipart(form)
        }
    };
    let (client, request) = request.build_split();
    let mut request = request.map_err(request_error)?;
    if let Some(kind) = kind.and_then(|kind| kind.parse().ok()) {
        request.headers_mut().insert(CONTENT_TYPE, kind);
    }
    signed::sign(http, &mut request, base_dir, &options.aws_files)?;
    if let Some(slot) = &options.sent {
        *slot.lock().unwrap() = Some(Sent::new(&request, http));
    }
    client.execute(request).map_err(request_error)
}

fn header(name: &str, value: String) -> KeyValue {
    KeyValue {
        name: name.into(),
        value,
        disabled: None,
        other: Default::default(),
    }
}

fn place_wsse(http: &mut HttpDetails) -> Result<(), EngineError> {
    if let Some(AuthField::Known(Auth::Wsse { username, password })) = &http.auth {
        let value = digest::wsse(
            username.as_deref().unwrap_or_default(),
            password.as_deref().unwrap_or_default(),
        )?;
        http.headers.push(header("X-WSSE", value));
    }
    Ok(())
}

fn drop_replaced_header(http: &mut HttpDetails) {
    let name = match &http.auth {
        Some(AuthField::Known(Auth::Basic { .. } | Auth::Bearer { .. })) => "authorization",
        Some(AuthField::Known(Auth::Wsse { .. })) => "x-wsse",
        Some(AuthField::Known(Auth::EdgeGrid(_) | Auth::Awsv4(_))) if signed::is_signed(http) => {
            "authorization"
        }
        Some(AuthField::Known(Auth::Apikey {
            key: Some(key),
            placement: None | Some(Placement::Header),
            ..
        })) => key,
        _ => return,
    };
    http.headers.retain(|h| !h.name.eq_ignore_ascii_case(name));
}

fn request_error(e: reqwest::Error) -> EngineError {
    if e.is_timeout() {
        EngineError::Timeout
    } else if e.is_connect() {
        EngineError::Connect(describe(e))
    } else {
        EngineError::Request(describe(e))
    }
}

fn one_line(text: &str) -> Vec<u8> {
    let text = text.replace(['\r', '\n'], "");
    let latin: Result<_, _> = text.chars().map(u8::try_from).collect();
    latin.unwrap_or_else(|_| text.into_bytes())
}

fn with_headers_and_auth(mut request: RequestBuilder, http: &HttpDetails) -> RequestBuilder {
    let headers = http.headers.iter().filter(|h| enabled(h.disabled));
    for header in headers.filter(|h| !h.name.trim().is_empty()) {
        request = request.header(&header.name, one_line(&header.value));
    }
    if let Some(AuthField::Known(auth)) = &http.auth {
        request = match auth {
            Auth::Basic { username, password } => {
                request.basic_auth(username.as_deref().unwrap_or_default(), password.as_deref())
            }
            Auth::Bearer { token } => {
                let token = token.as_deref().unwrap_or_default().trim_end();
                request.bearer_auth(token)
            }
            Auth::Apikey {
                key: Some(key),
                value,
                placement: None | Some(Placement::Header),
            } => request.header(key, one_line(value.as_deref().unwrap_or_default())),
            _ => request,
        };
    }
    request
}
