use std::collections::BTreeSet;
use std::fmt::Write;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use collection::{
    Auth, AuthField, Body, BodyField, HttpDetails, MultipartEntry, MultipartKind, Placement,
};

use crate::curl::{quote, raw_body, resolve};
use crate::{EngineError, Options, enabled, part_values};

const BOUNDARY: &str = "----TernFormBoundary7Qb2Xk9";
const BASIC: &str = "username:password in Base64";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
    pub kept: Vec<String>,
}

type Template = fn(&Code) -> String;

const TEMPLATES: [(&str, Template); 15] = [
    ("JavaScript (fetch)", fetch),
    ("Node.js (axios)", axios),
    ("Python (requests)", requests),
    ("Python (http.client)", http_client),
    ("Go", go),
    ("Java", java),
    ("Kotlin (OkHttp)", kotlin),
    ("C#", csharp),
    ("PHP (cURL)", php),
    ("Ruby", ruby),
    ("Rust (reqwest)", rust),
    ("Swift", swift),
    ("PowerShell", powershell),
    ("Shell (HTTPie)", httpie),
    ("Shell (Wget)", wget),
];

pub fn languages() -> impl Iterator<Item = &'static str> {
    TEMPLATES.iter().map(|(name, _)| *name)
}

fn multipart(data: &[MultipartEntry]) -> Option<String> {
    let escaped = |text: &str| {
        let text = text.replace('"', "%22").replace('\r', "%0D");
        text.replace('\n', "%0A")
    };
    let mut body = String::new();
    for entry in data.iter().filter(|e| enabled(e.disabled)) {
        if matches!(entry.kind, MultipartKind::File) {
            return None;
        }
        let kind = entry.content_type.as_ref().filter(|t| !t.is_empty());
        let kind = kind.map(|t| format!("Content-Type: {t}\r\n"));
        let kind = kind.unwrap_or_default();
        let name = escaped(&entry.name);
        for value in part_values(entry) {
            body += &format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n{kind}\r\n{value}\r\n"
            );
        }
    }
    Some(format!("{body}--{BOUNDARY}--\r\n"))
}

pub fn to_code(
    http: &HttpDetails,
    options: &Options,
    secrets: &BTreeSet<String>,
) -> Result<Option<Code>, EngineError> {
    let (http, url, marks) = resolve(http, options, secrets)?;
    let mut kept = BTreeSet::new();
    let mut headers: Vec<(String, String)> = Vec::new();
    for header in http.headers.iter().filter(|h| enabled(h.disabled)) {
        let value = marks.restore(&header.value, &mut kept);
        let mut known = headers.iter_mut();
        match known.find(|(name, _)| name.eq_ignore_ascii_case(&header.name)) {
            Some((name, old)) => {
                let separator = match name.eq_ignore_ascii_case("cookie") {
                    true => "; ",
                    false => ", ",
                };
                *old = format!("{old}{separator}{value}");
            }
            None => headers.push((marks.restore(&header.name, &mut kept), value)),
        }
    }
    let text = |value: &Option<String>| value.clone().unwrap_or_default();
    let sign_in = match &http.auth {
        Some(AuthField::Known(Auth::Basic { username, password })) => {
            let pair = format!("{}:{}", text(username), text(password));
            let value = match marks.restore(&pair, &mut BTreeSet::new()) == pair {
                true => STANDARD.encode(pair),
                false => {
                    kept.insert(BASIC.into());
                    format!("{{{{{BASIC}}}}}")
                }
            };
            Some(("Authorization".to_string(), format!("Basic {value}")))
        }
        Some(AuthField::Known(Auth::Bearer { token })) => {
            Some(("Authorization".into(), format!("Bearer {}", text(token))))
        }
        Some(AuthField::Known(Auth::Apikey {
            key: Some(key),
            value,
            placement: None | Some(Placement::Header),
        })) => Some((key.clone(), text(value))),
        _ => None,
    };
    if let Some((name, value)) = sign_in {
        headers.retain(|(other, _)| !other.eq_ignore_ascii_case(&name));
        let name = marks.restore(&name, &mut kept);
        headers.push((name, marks.restore(&value, &mut kept)));
    }
    let is_type = |(name, _): &(String, String)| name.eq_ignore_ascii_case("content-type");
    let body = match &http.body {
        Some(BodyField::Known(Body::File { .. })) => return Ok(None),
        Some(BodyField::Known(Body::MultipartForm { data })) => {
            let Some(body) = multipart(data) else {
                return Ok(None);
            };
            headers.retain(|header| !is_type(header));
            let kind = format!("multipart/form-data; boundary={BOUNDARY}");
            headers.push(("Content-Type".into(), kind));
            Some(body)
        }
        Some(BodyField::Known(body)) => raw_body(body).map(|(body, kind)| {
            if !headers.iter().any(is_type) {
                headers.push(("Content-Type".into(), kind.into()));
            }
            body
        }),
        _ => None,
    };
    let body = body.map(|body| marks.restore(&body, &mut kept));
    Ok(Some(Code {
        method: http.method.as_deref().unwrap_or("GET").to_uppercase(),
        url: marks.restore(url.as_str(), &mut kept),
        headers,
        body,
        kept: kept.into_iter().collect(),
    }))
}

fn literal(text: &str, special: Option<char>, braces: bool) -> String {
    let mut out = String::from('"');
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '"' | '\\' => out.extend(['\\', c]),
            c if Some(c) == special => out.extend(['\\', c]),
            c if c.is_control() && braces => _ = write!(out, "\\u{{{:x}}}", c as u32),
            c if c.is_control() => _ = write!(out, "\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn plain(text: &str) -> String {
    literal(text, None, false)
}

fn braced(text: &str) -> String {
    literal(text, None, true)
}

fn single(text: &str) -> String {
    let mut out = String::from('\'');
    for c in text.chars() {
        out.push(c);
        if matches!(c, '\'' | '\u{2018}'..='\u{201b}') {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

impl Code {
    pub fn text(&self, language: usize) -> String {
        TEMPLATES
            .get(language)
            .map(|(_, template)| template(self))
            .unwrap_or_default()
    }

    fn rows(&self, row: impl Fn(&str, &str) -> String) -> String {
        let rows = self.headers.iter();
        rows.map(|(name, value)| row(name, value)).collect()
    }

    fn with_body(&self, text: impl Fn(&str) -> String) -> String {
        self.body.as_deref().map(text).unwrap_or_default()
    }
}

fn fetch(code: &Code) -> String {
    let headers = code.rows(|n, v| format!("    {}: {},\n", plain(n), plain(v)));
    let body = code.with_body(|b| format!("  body: {},\n", plain(b)));
    format!(
        "const response = await fetch({}, {{\n  method: {},\n  headers: {{\n{headers}  }},\n{body}}});\nconsole.log(response.status);\nconsole.log(await response.text());\n",
        plain(&code.url),
        plain(&code.method),
    )
}

fn axios(code: &Code) -> String {
    let headers = code.rows(|n, v| format!("    {}: {},\n", plain(n), plain(v)));
    let body = code.with_body(|b| {
        format!(
            "  data: {},\n  transformRequest: (data) => data,\n",
            plain(b)
        )
    });
    format!(
        "const axios = require(\"axios\");\n\naxios.request({{\n  method: {},\n  url: {},\n  headers: {{\n{headers}  }},\n{body}  validateStatus: () => true,\n}}).then((response) => {{\n  console.log(response.status);\n  console.log(response.data);\n}});\n",
        plain(&code.method),
        plain(&code.url),
    )
}

fn python_parts(code: &Code) -> (String, String) {
    let headers = code.rows(|n, v| format!("    {}: {},\n", plain(n), plain(v)));
    let body = code.with_body(|b| format!("body = {}\n", plain(b)));
    (format!("headers = {{\n{headers}}}\n"), body)
}

fn requests(code: &Code) -> String {
    let (headers, body) = python_parts(code);
    let data = code.with_body(|_| ", data=body.encode()".into());
    format!(
        "import requests\n\nurl = {}\n{headers}{body}\nresponse = requests.request({}, url, headers=headers{data})\nprint(response.status_code)\nprint(response.text)\n",
        plain(&code.url),
        plain(&code.method),
    )
}

fn http_client(code: &Code) -> String {
    let (headers, body) = python_parts(code);
    let (scheme, rest) = code.url.split_once("://").unwrap_or_default();
    let split = rest.find(['/', '?']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(split);
    let class = match scheme {
        "https" => "HTTPSConnection",
        _ => "HTTPConnection",
    };
    let data = code.with_body(|_| "body.encode()".into());
    let data = if data.is_empty() { "None".into() } else { data };
    format!(
        "import http.client\n\n{headers}{body}\nconnection = http.client.{class}({})\nconnection.request({}, {}, {data}, headers)\nresponse = connection.getresponse()\nprint(response.status)\nprint(response.read().decode())\n",
        plain(host),
        plain(&code.method),
        plain(path),
    )
}

fn go(code: &Code) -> String {
    let headers = code.rows(|n, v| format!("\trequest.Header.Set({}, {})\n", plain(n), plain(v)));
    let import = code.with_body(|_| "\t\"strings\"\n".into());
    let body = code.with_body(|b| format!("strings.NewReader({})", plain(b)));
    let body = if body.is_empty() { "nil".into() } else { body };
    format!(
        "package main\n\nimport (\n\t\"fmt\"\n\t\"io\"\n\t\"net/http\"\n{import})\n\nfunc main() {{\n\trequest, err := http.NewRequest({}, {}, {body})\n\tif err != nil {{\n\t\tpanic(err)\n\t}}\n{headers}\tresponse, err := http.DefaultClient.Do(request)\n\tif err != nil {{\n\t\tpanic(err)\n\t}}\n\tdefer response.Body.Close()\n\ttext, err := io.ReadAll(response.Body)\n\tif err != nil {{\n\t\tpanic(err)\n\t}}\n\tfmt.Println(response.StatusCode)\n\tfmt.Println(string(text))\n}}\n",
        plain(&code.method),
        plain(&code.url),
    )
}

fn java(code: &Code) -> String {
    let headers = code.rows(|n, v| format!("            .header({}, {})\n", plain(n), plain(v)));
    let body = code.with_body(|b| format!("ofString({})", plain(b)));
    let body = if body.is_empty() {
        "noBody()".into()
    } else {
        body
    };
    format!(
        "import java.net.URI;\nimport java.net.http.HttpClient;\nimport java.net.http.HttpRequest;\nimport java.net.http.HttpResponse;\n\npublic class Main {{\n    public static void main(String[] args) throws Exception {{\n        HttpRequest request = HttpRequest.newBuilder(URI.create({}))\n{headers}            .method({}, HttpRequest.BodyPublishers.{body})\n            .build();\n        HttpResponse<String> response = HttpClient.newHttpClient()\n            .send(request, HttpResponse.BodyHandlers.ofString());\n        System.out.println(response.statusCode());\n        System.out.println(response.body());\n    }}\n}}\n",
        plain(&code.url),
        plain(&code.method),
    )
}

fn kotlin(code: &Code) -> String {
    let text = |text: &str| literal(text, Some('$'), false);
    let headers = code.rows(|n, v| format!("        .header({}, {})\n", text(n), text(v)));
    let needs_body = matches!(code.method.as_str(), "POST" | "PUT" | "PATCH");
    let body = match &code.body {
        Some(body) => format!("{}.toRequestBody()", text(body)),
        None if needs_body => "\"\".toRequestBody()".into(),
        None => "null".into(),
    };
    format!(
        "import okhttp3.OkHttpClient\nimport okhttp3.Request\nimport okhttp3.RequestBody.Companion.toRequestBody\n\nfun main() {{\n    val request = Request.Builder()\n        .url({})\n{headers}        .method({}, {body})\n        .build()\n    OkHttpClient().newCall(request).execute().use {{ response ->\n        println(response.code)\n        println(response.body?.string())\n    }}\n}}\n",
        text(&code.url),
        text(&code.method),
    )
}

fn csharp(code: &Code) -> String {
    let is_content = |name: &str| name.to_lowercase().starts_with("content-");
    let headers = code.rows(|n, v| {
        let part = match is_content(n) {
            true if code.body.is_none() => return String::new(),
            true => "request.Content.Headers",
            false => "request.Headers",
        };
        format!(
            "{part}.TryAddWithoutValidation({}, {});\n",
            plain(n),
            plain(v)
        )
    });
    let body = code.with_body(|b| {
        format!(
            "request.Content = new ByteArrayContent(Encoding.UTF8.GetBytes({}));\n",
            plain(b)
        )
    });
    format!(
        "using System;\nusing System.Net.Http;\nusing System.Text;\n\nusing var client = new HttpClient();\nusing var request = new HttpRequestMessage(new HttpMethod({}), {});\n{body}{headers}using var response = await client.SendAsync(request);\nConsole.WriteLine((int)response.StatusCode);\nConsole.WriteLine(await response.Content.ReadAsStringAsync());\n",
        plain(&code.method),
        plain(&code.url),
    )
}

fn php(code: &Code) -> String {
    let text = |text: &str| literal(text, Some('$'), true);
    let headers = code.rows(|n, v| {
        let header = if v.is_empty() {
            format!("{n};")
        } else {
            format!("{n}: {v}")
        };
        format!("        {},\n", text(&header))
    });
    let body = code.with_body(|b| format!("    CURLOPT_POSTFIELDS => {},\n", text(b)));
    let head = match code.method.as_str() {
        "HEAD" => "    CURLOPT_NOBODY => true,\n",
        _ => "",
    };
    format!(
        "<?php\n\n$curl = curl_init({});\ncurl_setopt_array($curl, [\n    CURLOPT_RETURNTRANSFER => true,\n    CURLOPT_CUSTOMREQUEST => {},\n{head}{body}    CURLOPT_HTTPHEADER => [\n{headers}    ],\n]);\n$response = curl_exec($curl);\nif ($response === false) {{\n    exit(curl_error($curl));\n}}\necho curl_getinfo($curl, CURLINFO_RESPONSE_CODE), \"\\n\", $response, \"\\n\";\n",
        text(&code.url),
        text(&code.method),
    )
}

fn ruby(code: &Code) -> String {
    let text = |text: &str| literal(text, Some('#'), true);
    let headers = code.rows(|n, v| format!("request[{}] = {}\n", text(n), text(v)));
    let body = code.with_body(|b| format!("request.body = {}\n", text(b)));
    format!(
        "require \"net/http\"\n\nuri = URI({})\nrequest = Net::HTTPGenericRequest.new({}, {}, {}, uri)\n{headers}{body}response = Net::HTTP.start(uri.host, uri.port, use_ssl: uri.scheme == \"https\") do |http|\n  http.request(request)\nend\nputs response.code\nputs response.body\n",
        text(&code.url),
        text(&code.method),
        code.body.is_some(),
        code.method != "HEAD",
    )
}

fn rust(code: &Code) -> String {
    let headers = code.rows(|n, v| format!("        .header({}, {})\n", braced(n), braced(v)));
    let body = code.with_body(|b| format!("        .body({})\n", braced(b)));
    format!(
        "fn main() -> Result<(), Box<dyn std::error::Error>> {{\n    let response = reqwest::blocking::Client::new()\n        .request({}.parse()?, {})\n{headers}{body}        .send()?;\n    println!(\"{{}}\", response.status());\n    println!(\"{{}}\", response.text()?);\n    Ok(())\n}}\n",
        braced(&code.method),
        braced(&code.url),
    )
}

fn swift(code: &Code) -> String {
    let headers = code.rows(|n, v| {
        format!(
            "request.setValue({}, forHTTPHeaderField: {})\n",
            braced(v),
            braced(n)
        )
    });
    let body = code.with_body(|b| format!("request.httpBody = Data({}.utf8)\n", braced(b)));
    format!(
        "import Foundation\n\nvar request = URLRequest(url: URL(string: {})!)\nrequest.httpMethod = {}\n{headers}{body}let (data, response) = try await URLSession.shared.data(for: request)\nprint((response as! HTTPURLResponse).statusCode)\nprint(String(decoding: data, as: UTF8.self))\n",
        braced(&code.url),
        braced(&code.method),
    )
}

fn powershell(code: &Code) -> String {
    let is_type = |name: &str| name.eq_ignore_ascii_case("content-type");
    let headers = code.rows(|n, v| match is_type(n) {
        true => String::new(),
        false => format!("    {} = {}\n", single(n), single(v)),
    });
    let kind = code.rows(|n, v| match is_type(n) {
        true => format!(" -ContentType {}", single(v)),
        false => String::new(),
    });
    let text = code.with_body(|b| {
        format!(
            "$body = [System.Text.Encoding]::UTF8.GetBytes({})\n",
            single(b)
        )
    });
    let body = code.with_body(|_| " -Body $body".into());
    let method = match code.method.as_str() {
        "GET" | "HEAD" | "POST" | "PUT" | "DELETE" | "TRACE" | "OPTIONS" | "MERGE" | "PATCH" => {
            "Method"
        }
        _ => "CustomMethod",
    };
    format!(
        "$headers = @{{\n{headers}}}\n{text}$response = Invoke-WebRequest -Uri {} -{method} {} -Headers $headers{kind}{body}\n$response.StatusCode\n$response.Content\n",
        single(&code.url),
        single(&code.method),
    )
}

fn httpie(code: &Code) -> String {
    let headers = code.rows(|n, v| {
        let header = match v.is_empty() {
            true => format!("{n};"),
            false => format!("{n}:{v}"),
        };
        format!(" \\\n  {}", quote(&header))
    });
    let body = code.with_body(|b| format!(" --raw {}", quote(b)));
    format!(
        "http --ignore-stdin{body} {} {}{headers}\n",
        quote(&code.method),
        quote(&code.url),
    )
}

fn wget(code: &Code) -> String {
    let headers = code.rows(|n, v| format!("  --header {} \\\n", quote(&format!("{n}: {v}"))));
    let body = code.with_body(|b| format!("  --body-data {} \\\n", quote(b)));
    format!(
        "wget --quiet --output-document - --content-on-error \\\n  --method {} \\\n{headers}{body}  {}\n",
        quote(&code.method),
        quote(&code.url),
    )
}
