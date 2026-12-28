use std::iter::Peekable;
use std::str::Chars;

use serde_json::Value;

use crate::{
    Auth, AuthField, AwsV4, Body, BodyField, HttpDetails, KeyValue, MultipartEntry, MultipartKind,
    MultipartValue, Param, ParamKind,
};

const FORM: &str = "application/x-www-form-urlencoded";
const SHORT_WITH_VALUE: &str = "AbcCdDeEFHhKmoPQrtTuUwxXyYz";
const LONG_WITH_VALUE: &[&str] = &[
    "--aws-sigv4",
    "--cacert",
    "--capath",
    "--cert",
    "--cert-type",
    "--ciphers",
    "--config",
    "--connect-timeout",
    "--connect-to",
    "--continue-at",
    "--cookie-jar",
    "--dns-servers",
    "--dump-header",
    "--expect100-timeout",
    "--interface",
    "--keepalive-time",
    "--key",
    "--key-type",
    "--limit-rate",
    "--local-port",
    "--max-filesize",
    "--max-redirs",
    "--max-time",
    "--netrc-file",
    "--noproxy",
    "--output",
    "--output-dir",
    "--pass",
    "--pinnedpubkey",
    "--proto",
    "--proto-default",
    "--proto-redir",
    "--proxy",
    "--proxy-header",
    "--proxy-user",
    "--quote",
    "--range",
    "--resolve",
    "--retry",
    "--retry-delay",
    "--retry-max-time",
    "--socks4",
    "--socks4a",
    "--socks5",
    "--socks5-hostname",
    "--speed-limit",
    "--speed-time",
    "--stderr",
    "--time-cond",
    "--tls-max",
    "--tls13-ciphers",
    "--trace",
    "--trace-ascii",
    "--unix-socket",
    "--upload-file",
    "--url-query",
    "--variable",
    "--write-out",
];

struct Word {
    text: String,
    quoted: bool,
}

fn code_point(chars: &mut Peekable<Chars>, radix: u32, limit: usize) -> Option<char> {
    let mut digits = String::new();
    while digits.len() < limit
        && let Some(c) = chars.next_if(|c| c.is_digit(radix))
    {
        digits.push(c);
    }
    u32::from_str_radix(&digits, radix)
        .ok()
        .and_then(char::from_u32)
}

fn ansi_escape(chars: &mut Peekable<Chars>, out: &mut String) {
    if chars.peek().is_some_and(|c| c.is_digit(8)) {
        out.extend(code_point(chars, 8, 3));
        return;
    }
    match chars.next() {
        Some('n') => out.push('\n'),
        Some('r') => out.push('\r'),
        Some('t') => out.push('\t'),
        Some('x') => out.extend(code_point(chars, 16, 2)),
        Some('u') => out.extend(code_point(chars, 16, 4)),
        Some(c @ ('\'' | '"' | '\\' | '?')) => out.push(c),
        other => {
            out.push('\\');
            out.extend(other);
        }
    }
}

fn quoted(chars: &mut Peekable<Chars>, end: char, ansi: bool, out: &mut String) -> Option<()> {
    loop {
        match chars.next()? {
            c if c == end => return Some(()),
            '\\' if ansi => ansi_escape(chars, out),
            '\\' if end == '"' => match chars.next()? {
                '\n' => {}
                c @ ('"' | '\\' | '$' | '`') => out.push(c),
                c => out.extend(['\\', c]),
            },
            c => out.push(c),
        }
    }
}

fn words(text: &str) -> Result<Vec<Word>, String> {
    let text = text.replace("\r\n", "\n");
    let mut chars = text.chars().peekable();
    let mut words = Vec::new();
    let mut word: Option<Word> = None;
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            words.extend(word.take());
            continue;
        }
        if c == '\\' && chars.next_if_eq(&'\n').is_some() {
            continue;
        }
        let word = word.get_or_insert(Word {
            text: String::new(),
            quoted: false,
        });
        let ansi = c == '$' && chars.next_if_eq(&'\'').is_some();
        if ansi || c == '\'' || c == '"' {
            word.quoted = true;
            let end = if ansi { '\'' } else { c };
            quoted(&mut chars, end, ansi, &mut word.text).ok_or("A quote is not closed.")?;
        } else if c == '\\' {
            word.text.extend(chars.next());
        } else {
            word.text.push(c);
        }
    }
    words.extend(word);
    Ok(words)
}

fn pair(name: impl Into<String>, value: impl Into<String>) -> KeyValue {
    KeyValue {
        name: name.into(),
        value: value.into(),
        disabled: None,
        other: Default::default(),
    }
}

fn encode(text: &str) -> String {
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

fn decode(text: &str) -> Option<String> {
    let mut bytes = text.bytes();
    let mut out = Vec::new();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'+' => b' ',
            b'%' => {
                let digit = |b: u8| char::from(b).to_digit(16);
                let (high, low) = (digit(bytes.next()?)?, digit(bytes.next()?)?);
                (high * 16 + low) as u8
            }
            b => b,
        });
    }
    String::from_utf8(out).ok()
}

fn form(data: &str) -> Option<Vec<KeyValue>> {
    data.split('&')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (name, value) = part.split_once('=')?;
            Some(pair(decode(name)?, decode(value)?))
        })
        .collect()
}

fn is_json(data: &str) -> bool {
    serde_json::from_str::<Value>(data).is_ok()
}

fn body(data: String, headers: &mut Vec<KeyValue>) -> Body {
    let position = headers
        .iter()
        .position(|h| h.name.eq_ignore_ascii_case("content-type"));
    let declared = position.map(|i| headers[i].value.to_lowercase());
    let looks_like_json = data.trim_start().starts_with(['{', '[']) && is_json(&data);
    let (body, default) = match declared.as_deref() {
        None if looks_like_json => return Body::Json { data },
        None | Some(FORM) => match form(&data) {
            Some(data) => (Body::FormUrlencoded { data }, FORM),
            None => {
                if position.is_none() {
                    headers.push(pair("Content-Type", FORM));
                }
                return Body::Text { data };
            }
        },
        Some(kind) if kind.contains("json") && (is_json(&data) || data.contains("{{")) => {
            (Body::Json { data }, "application/json")
        }
        Some(kind) if kind.contains("xml") => (Body::Xml { data }, "application/xml"),
        Some(_) => (Body::Text { data }, "text/plain"),
    };
    if let Some(index) = position.filter(|_| declared.as_deref() == Some(default)) {
        headers.remove(index);
    }
    body
}

fn form_value(text: &str) -> (String, &str) {
    let Some(rest) = text.strip_prefix('"') else {
        let end = text.find(';').unwrap_or(text.len());
        return (text[..end].to_string(), &text[end..]);
    };
    let mut value = String::new();
    let mut chars = rest.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' => return (value, &rest[index + 1..]),
            '\\' => value.extend(chars.next().map(|(_, c)| c)),
            c => value.push(c),
        }
    }
    (value, "")
}

fn form_part(flag: &str, text: &str, ignored: &mut Vec<String>) -> Option<MultipartEntry> {
    let Some((name, value)) = text
        .split_once('=')
        .filter(|(_, value)| flag == "--form-string" || !value.starts_with('<'))
    else {
        ignored.push(format!("{flag} {text}"));
        return None;
    };
    let mut entry = MultipartEntry {
        name: name.to_string(),
        kind: MultipartKind::Text,
        value: MultipartValue::One(value.to_string()),
        content_type: None,
        disabled: None,
        other: Default::default(),
    };
    if flag == "--form-string" {
        return Some(entry);
    }
    let path = value.strip_prefix('@');
    let (value, options) = form_value(path.unwrap_or(value));
    entry.value = MultipartValue::One(value.clone());
    if path.is_some() {
        entry.kind = MultipartKind::File;
        entry.value = MultipartValue::Many(vec![value]);
    }
    for option in options.split(';').filter(|o| !o.is_empty()) {
        match option.trim().strip_prefix("type=") {
            Some(kind) => entry.content_type = Some(kind.to_string()),
            None => ignored.push(format!("{flag} ;{option}")),
        }
    }
    Some(entry)
}

fn query_params(url: &str) -> Vec<Param> {
    let url = url.split('#').next().unwrap_or_default();
    url.split_once('?')
        .and_then(|(_, query)| {
            query
                .split('&')
                .map(|part| {
                    let (name, value) = part.split_once('=')?;
                    Some(Param {
                        name: name.to_string(),
                        value: value.to_string(),
                        kind: ParamKind::Query,
                        disabled: None,
                        other: Default::default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn takes_value(flag: &str) -> bool {
    match flag.strip_prefix('-') {
        Some(short) if short.len() == 1 => SHORT_WITH_VALUE.contains(short),
        _ => LONG_WITH_VALUE.contains(&flag),
    }
}

#[derive(Default)]
struct Command {
    http: HttpDetails,
    data: Vec<String>,
    parts: Vec<MultipartEntry>,
    cookies: Vec<String>,
    get: bool,
    head: bool,
    digest: bool,
    ntlm: bool,
    aws: Option<String>,
    ignored: Vec<String>,
}

impl Command {
    fn header(&mut self, name: &str, value: &str) {
        self.http.headers.push(pair(name, value));
    }

    fn url(&mut self, url: String) {
        if self.http.url.is_none() {
            self.http.url = Some(url);
        } else {
            self.ignored.push(url);
        }
    }

    fn flag(
        &mut self,
        flag: &str,
        value: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<(), String> {
        match flag {
            "-s" | "--silent" | "-S" | "--show-error" | "-v" | "--verbose" | "-i" | "--include"
            | "--show-headers" | "-f" | "--fail" | "-g" | "--globoff" | "-L" | "--location"
            | "--compressed" => {}
            "-G" | "--get" => self.get = true,
            "-I" | "--head" => self.head = true,
            "-X" | "--request" => self.http.method = Some(value()?.to_uppercase()),
            "--url" => {
                let url = value()?;
                self.url(url);
            }
            "-A" | "--user-agent" => self.header("User-Agent", &value()?),
            "-e" | "--referer" => self.header("Referer", &value()?),
            "-H" | "--header" => {
                let text = value()?;
                if text.starts_with('@') {
                    self.ignored.push(format!("{flag} {text}"));
                } else if let Some((name, value)) = text.split_once(':') {
                    if !value.trim().is_empty() {
                        self.header(name.trim(), value.trim());
                    }
                } else if let Some(name) = text.strip_suffix(';') {
                    self.header(name.trim(), "");
                } else {
                    self.ignored.push(format!("{flag} {text}"));
                }
            }
            "-b" | "--cookie" => {
                let text = value()?;
                if text.contains('=') {
                    self.cookies.push(text);
                } else {
                    self.ignored.push(format!("{flag} {text}"));
                }
            }
            "-u" | "--user" => {
                let text = value()?;
                let (username, password) = match text.split_once(':') {
                    Some((name, password)) => (name.to_string(), Some(password.to_string())),
                    None => (text, None),
                };
                self.http.auth = Some(AuthField::Known(Auth::Basic {
                    username: Some(username),
                    password,
                }));
            }
            "--digest" => self.digest = true,
            "--ntlm" => self.ntlm = true,
            "--aws-sigv4" => self.aws = Some(value()?),
            "--oauth2-bearer" => {
                let token = Some(value()?);
                self.http.auth = Some(AuthField::Known(Auth::Bearer { token }));
            }
            "-d" | "--data" | "--data-ascii" | "--data-binary" => {
                let text = value()?;
                if text.starts_with('@') {
                    self.ignored.push(format!("{flag} {text}"));
                } else {
                    self.data.push(text);
                }
            }
            "--data-raw" => self.data.push(value()?),
            "--json" => {
                self.data.push(value()?);
                self.header("Content-Type", "application/json");
                self.header("Accept", "application/json");
            }
            "--data-urlencode" => {
                let text = value()?;
                match text.find(['=', '@']) {
                    Some(0) if text.starts_with('=') => self.data.push(encode(&text[1..])),
                    Some(i) if text[i..].starts_with('=') => {
                        self.data
                            .push(format!("{}={}", &text[..i], encode(&text[i + 1..])))
                    }
                    Some(_) => self.ignored.push(format!("{flag} {text}")),
                    None => self.data.push(encode(&text)),
                }
            }
            "-F" | "--form" | "--form-string" => {
                let part = form_part(flag, &value()?, &mut self.ignored);
                self.parts.extend(part);
            }
            _ => {
                if takes_value(flag) {
                    value()?;
                }
                self.ignored.push(flag.to_string());
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(HttpDetails, Vec<String>), String> {
        let mut url = self.http.url.take().ok_or("The command has no URL.")?;
        if !self.cookies.is_empty() {
            let cookies = self.cookies.join("; ");
            self.header("Cookie", &cookies);
        }
        let has_data = !self.data.is_empty();
        let data = self.data.join("&");
        let mut http = self.http;
        http.auth = match http.auth {
            Some(AuthField::Known(Auth::Basic { username, password })) if self.aws.is_some() => {
                let scope = self.aws.unwrap_or_default();
                let mut parts = scope.split(':').skip(2).map(String::from);
                Some(AuthField::Known(Auth::Awsv4(Box::new(AwsV4 {
                    access_key_id: username,
                    secret_access_key: password,
                    region: parts.next(),
                    service: parts.next(),
                    ..AwsV4::default()
                }))))
            }
            Some(AuthField::Known(Auth::Basic { username, password })) if self.ntlm => {
                let name = username.unwrap_or_default();
                let (domain, name) = match name.split_once('\\') {
                    Some((domain, name)) => (Some(domain.to_string()), name.to_string()),
                    None => (None, name),
                };
                Some(AuthField::Known(Auth::Ntlm {
                    username: Some(name),
                    password,
                    domain,
                }))
            }
            Some(AuthField::Known(Auth::Basic { username, password })) if self.digest => {
                Some(AuthField::Known(Auth::Digest { username, password }))
            }
            auth => auth,
        };
        if !self.parts.is_empty() {
            http.body = Some(BodyField::Known(Body::MultipartForm { data: self.parts }));
        } else if has_data && self.get {
            url.push(if url.contains('?') { '&' } else { '?' });
            url.push_str(&data);
        } else if has_data {
            http.body = Some(BodyField::Known(body(data, &mut http.headers)));
        }
        let method = match (&http.body, self.head) {
            (_, true) => "HEAD",
            (Some(_), _) => "POST",
            (None, _) => "GET",
        };
        http.method.get_or_insert(method.to_string());
        http.params = query_params(&url);
        http.url = Some(url);
        Ok((http, self.ignored))
    }
}

pub fn from_curl(text: &str) -> Result<(HttpDetails, Vec<String>), String> {
    let mut words = words(text)?
        .into_iter()
        .skip_while(|w| !w.quoted && w.text == "$")
        .take_while(|w| w.quoted || !(w.text.starts_with(['|', '>', ';']) || w.text == "&&"));
    let program = words.next().map(|w| w.text).unwrap_or_default();
    if !matches!(program.rsplit('/').next(), Some("curl" | "curl.exe")) {
        return Err("This is not a cURL command.".into());
    }
    let mut command = Command::default();
    while let Some(word) = words.next() {
        let word = word.text;
        if word.starts_with("--") {
            let mut value = || {
                let next = words.next().map(|w| w.text);
                next.ok_or_else(|| format!("{word} needs a value."))
            };
            command.flag(&word, &mut value)?;
        } else if let Some(letters) = word.strip_prefix('-') {
            let mut rest = letters;
            while let Some(letter) = rest.chars().next() {
                rest = &rest[letter.len_utf8()..];
                let flag = format!("-{letter}");
                let mut value = || {
                    let inline = std::mem::take(&mut rest);
                    if !inline.is_empty() {
                        return Ok(inline.to_string());
                    }
                    let next = words.next().map(|w| w.text);
                    next.ok_or_else(|| format!("{flag} needs a value."))
                };
                command.flag(&flag, &mut value)?;
            }
        } else {
            command.url(word);
        }
    }
    command.finish()
}
