use std::collections::BTreeSet;
use std::path::Path;

use collection::{
    Auth, AuthField, Body, BodyField, HttpDetails, MultipartEntry, MultipartKind, MultipartValue,
    Placement,
};
use reqwest::Url;

use crate::{
    EngineError, Options, build_url, enabled, interpolate, missing_variables, oauth2, signed,
};

const TOKEN: &str = "access_token";
const RAW: &str = "--data-raw";

pub(crate) fn quote(text: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "-._~/:=@%+,".contains(c);
    if !text.is_empty() && text.chars().all(safe) {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

pub(crate) fn form(data: &[collection::KeyValue]) -> String {
    let mut url = Url::parse("http://form").expect("the URL is valid");
    for entry in data.iter().filter(|e| enabled(e.disabled)) {
        url.query_pairs_mut().append_pair(&entry.name, &entry.value);
    }
    url.query().unwrap_or_default().to_string()
}

fn parts(entry: &MultipartEntry, base_dir: &Path) -> Vec<(&'static str, String)> {
    let values = match &entry.value {
        MultipartValue::One(value) => std::slice::from_ref(value),
        MultipartValue::Many(values) => values.as_slice(),
    };
    let quoted = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
    let kind = entry
        .content_type
        .as_ref()
        .filter(|t| !t.is_empty())
        .map(|t| format!(";type={t}"))
        .unwrap_or_default();
    let part = |value: &String| match entry.kind {
        MultipartKind::Text if kind.is_empty() => {
            ("--form-string", format!("{}={value}", entry.name))
        }
        MultipartKind::Text => {
            let value = quoted(value);
            ("--form", format!("{}=\"{value}\"{kind}", entry.name))
        }
        MultipartKind::File => {
            let path = base_dir.join(value).display().to_string();
            let path = quoted(&path);
            ("--form", format!("{}=@\"{path}\"{kind}", entry.name))
        }
    };
    values.iter().map(part).collect()
}

fn header(name: &str, value: &str) -> String {
    if value.is_empty() {
        format!("{name};")
    } else {
        format!("{name}: {value}")
    }
}

pub(crate) struct Marks(Vec<(String, String)>);

impl Marks {
    pub(crate) fn restore(&self, text: &str, kept: &mut BTreeSet<String>) -> String {
        let mut text = text.to_string();
        for (mark, name) in &self.0 {
            if text.contains(mark) {
                kept.insert(name.clone());
                text = text.replace(mark, &format!("{{{{{name}}}}}"));
            }
        }
        text
    }
}

pub(crate) fn resolve(
    http: &HttpDetails,
    options: &Options,
    secrets: &BTreeSet<String>,
) -> Result<(HttpDetails, Url, Marks), EngineError> {
    let mut names: BTreeSet<String> = secrets.clone();
    names.extend(missing_variables(http, &options.variables));
    names.insert(TOKEN.into());
    let marks: Vec<(String, String)> = names
        .into_iter()
        .enumerate()
        .map(|(index, name)| (format!("ternvalue{index}x"), name))
        .collect();
    let mut variables = options.variables.clone();
    let mut token = String::new();
    for (mark, name) in &marks {
        if name == TOKEN {
            token = mark.clone();
        }
        if name != TOKEN || secrets.contains(name) || !variables.contains_key(name) {
            variables.insert(name.clone(), mark.clone());
        }
    }
    let mut http = interpolate(http, &variables);
    oauth2::place_token(&mut http, &token);
    crate::drop_replaced_header(&mut http);
    crate::place_file_type(&mut http);
    let url = build_url(&http, options.encode_url)?;
    Ok((http, url, Marks(marks)))
}

pub(crate) fn raw_body(body: &Body) -> Option<(String, &'static str)> {
    match body {
        Body::Json { data } => {
            let data = crate::strip_json_comments(data);
            (!data.trim().is_empty()).then_some((data, "application/json"))
        }
        Body::Text { data } => Some((data.clone(), "text/plain")),
        Body::Xml { data } => Some((data.clone(), "application/xml")),
        Body::Sparql { data } => Some((data.clone(), crate::SPARQL_TYPE)),
        Body::Graphql(body) => Some((crate::graphql_text(body), "application/json")),
        Body::FormUrlencoded { data } => Some((form(data), "application/x-www-form-urlencoded")),
        Body::MultipartForm { .. } | Body::File { .. } => Some((String::new(), crate::FILE_TYPE)),
    }
}

pub fn to_curl(
    http: &HttpDetails,
    base_dir: &Path,
    options: &Options,
    secrets: &BTreeSet<String>,
) -> Result<(String, Vec<String>), EngineError> {
    let (http, url, marks) = resolve(http, options, secrets)?;
    let mut args: Vec<(&str, String)> = Vec::new();
    if url.as_str().contains(['[', ']', '{', '}']) {
        args.push(("--globoff", String::new()));
    }
    if options.follow_redirects && options.max_redirects > 0 && !signed::is_signed(&http) {
        args.push(("--location", String::new()));
    }
    for h in http.headers.iter().filter(|h| enabled(h.disabled)) {
        args.push(("--header", header(&h.name, &h.value)));
    }
    if matches!(http.auth, Some(AuthField::Known(Auth::Digest { .. }))) {
        args.push(("--digest", String::new()));
    }
    if let Some(AuthField::Known(auth)) = &http.auth {
        match auth {
            Auth::Ntlm {
                username,
                password,
                domain,
            } => {
                let domain = match signed::filled(domain) {
                    Some(domain) => format!("{domain}\\"),
                    None => String::new(),
                };
                args.push(("--ntlm", String::new()));
                args.push((
                    "--user",
                    format!(
                        "{domain}{}:{}",
                        username.as_deref().unwrap_or_default(),
                        password.as_deref().unwrap_or_default()
                    ),
                ));
            }
            Auth::Basic { username, password } | Auth::Digest { username, password } => {
                args.push((
                    "--user",
                    format!(
                        "{}:{}",
                        username.as_deref().unwrap_or_default(),
                        password.as_deref().unwrap_or_default()
                    ),
                ))
            }
            Auth::Bearer { token } => args.push((
                "--header",
                format!(
                    "Authorization: Bearer {}",
                    token.as_deref().unwrap_or_default()
                ),
            )),
            Auth::Apikey {
                key: Some(key),
                value,
                placement: None | Some(Placement::Header),
            } => args.push((
                "--header",
                header(key, value.as_deref().unwrap_or_default()),
            )),
            Auth::Awsv4(config) => {
                if let Some((id, secret, token)) = signed::command_keys(config) {
                    let (service, region) = signed::aws_scope(config, &url);
                    args.push(("--aws-sigv4", format!("aws:amz:{region}:{service}")));
                    args.push(("--user", format!("{id}:{secret}")));
                    if let Some(token) = token {
                        args.push(("--header", header("X-Amz-Security-Token", token)));
                    }
                }
            }
            Auth::Apikey { .. }
            | Auth::Oauth2(_)
            | Auth::Wsse { .. }
            | Auth::EdgeGrid(_)
            | Auth::Oauth1(_) => {}
        }
    }
    let has_content_type = http
        .headers
        .iter()
        .any(|h| enabled(h.disabled) && h.name.eq_ignore_ascii_case("content-type"));
    let before_body = args.len();
    let mut raw = |flag: &'static str, data: &str, kind: &str| {
        if !has_content_type {
            args.push(("--header", format!("Content-Type: {kind}")));
        }
        args.push((flag, data.to_string()));
    };
    match &http.body {
        Some(BodyField::Known(Body::File { data }))
            if let Some(file) = crate::selected_file(data) =>
        {
            let path = base_dir.join(&file.file_path);
            raw(
                "--data-binary",
                &format!("@{}", path.display()),
                crate::FILE_TYPE,
            );
        }
        Some(BodyField::Known(Body::FormUrlencoded { data })) => args.push((RAW, form(data))),
        Some(BodyField::Known(Body::MultipartForm { data })) => {
            for entry in data.iter().filter(|e| enabled(e.disabled)) {
                args.extend(parts(entry, base_dir));
            }
        }
        Some(BodyField::Known(body)) => {
            if let Some((data, kind)) = raw_body(body) {
                raw(RAW, &data, kind);
            }
        }
        Some(BodyField::Variants(_) | BodyField::Unsupported(_)) | None => {}
    }
    let has_body = args.len() > before_body;
    let method = http.method.as_deref().unwrap_or("GET").to_uppercase();
    match method.as_str() {
        "GET" if !has_body => {}
        "POST" if has_body => {}
        "HEAD" if !has_body => args.insert(0, ("--head", String::new())),
        _ => args.insert(0, ("--request", method)),
    }

    let mut kept = BTreeSet::new();
    let mut restore = |text: &str| quote(&marks.restore(text, &mut kept));
    let mut lines = vec![format!("curl {}", restore(url.as_str()))];
    for (flag, value) in &args {
        let takes_value = !matches!(
            *flag,
            "--globoff" | "--location" | "--head" | "--digest" | "--ntlm"
        );
        lines.push(if takes_value {
            format!("{flag} {}", restore(value))
        } else {
            flag.to_string()
        });
    }
    Ok((lines.join(" \\\n  "), kept.into_iter().collect()))
}
