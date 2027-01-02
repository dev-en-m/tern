use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::{fs, thread};

use collection::{HttpDetails, from_curl};
use engine::{Options, Variables, send, to_curl};

fn http(yaml: &str) -> HttpDetails {
    serde_saphyr::from_str(yaml).unwrap()
}

fn copy(yaml: &str, variables: &[(&str, &str)], secrets: &[&str]) -> (String, Vec<String>) {
    let options = Options {
        variables: variables
            .iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect::<Variables>(),
        ..Default::default()
    };
    let secrets: BTreeSet<String> = secrets.iter().map(|s| s.to_string()).collect();
    to_curl(&http(yaml), Path::new("/base"), &options, &secrets).unwrap()
}

fn receive(url_of: impl FnOnce(&str)) -> Vec<String> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut data = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let count = stream.read(&mut buffer).unwrap();
            data.extend_from_slice(&buffer[..count]);
            let text = String::from_utf8_lossy(&data).into_owned();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let length = head
                    .lines()
                    .filter_map(|l| l.split_once(": "))
                    .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                    .map_or(0, |(_, value)| value.parse().unwrap());
                if body.len() >= length {
                    stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                        )
                        .unwrap();
                    return text;
                }
            }
        }
    });
    url_of(&base);
    let text = server.join().unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let boundary = head
        .split_once("boundary=")
        .map(|(_, rest)| rest.lines().next().unwrap().to_string());
    let clean = |text: &str| match &boundary {
        Some(boundary) => text.replace(boundary, "BOUNDARY"),
        None => text.to_string(),
    };
    let mut lines = head.lines();
    let mut out = vec![lines.next().unwrap().to_string()];
    let mut headers: Vec<String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(name, value)| (name.to_lowercase(), value.trim()))
        .filter(|(name, _)| {
            ![
                "host",
                "user-agent",
                "accept",
                "accept-encoding",
                "content-length",
                "connection",
            ]
            .contains(&name.as_str())
        })
        .map(|(name, value)| format!("{name}: {}", clean(value)))
        .collect();
    headers.sort();
    out.extend(headers);
    let mut body: Vec<String> = clean(body).lines().map(String::from).collect();
    if boundary.is_some() {
        body.iter_mut().for_each(|line| {
            if let Some((name, value)) = line.split_once(": ") {
                *line = format!("{}: {value}", name.to_lowercase());
            }
            *line = line.trim_start_matches('-').replace("%22", "\\\"");
        });
    }
    out.extend(body);
    out
}

#[test]
fn curl_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a;\"b.txt"), "file text").unwrap();
    let options = Options::default();
    for (request, expected) in [
        ("url: BASE/get?a=1&b=x%20y", "GET /get?a=1&b=x%20y HTTP/1.1"),
        (
            "url: BASE/u/:id\nparams:\n  - { name: id, value: '7', type: path }\n  - { name: q, value: \"[a]{b}'c\", type: query }",
            "GET /u/7?q=[a]{b}%27c HTTP/1.1",
        ),
        ("method: HEAD\nurl: BASE/head", "HEAD /head HTTP/1.1"),
        (
            "method: DELETE\nurl: BASE/x\nheaders:\n  - { name: X-A, value: \"it's $HOME `id` \\\"q\\\" \\\\\" }\n  - { name: X-Off, value: a, disabled: true }",
            "x-a: it's $HOME `id` \"q\" \\",
        ),
        (
            "method: POST\nurl: BASE/empty\nbody: { type: json, data: '' }",
            "POST /empty HTTP/1.1",
        ),
        (
            "method: POST\nurl: BASE/json\nbody:\n  type: json\n  data: |-\n    {\n      \"a\": \"it's $5\\n\"\n    }",
            "  \"a\": \"it's $5\\n\"",
        ),
        (
            "method: PUT\nurl: BASE/json\nheaders:\n  - { name: content-type, value: application/vnd.api+json }\nbody: { type: json, data: '{}' }",
            "content-type: application/vnd.api+json",
        ),
        (
            "method: POST\nurl: BASE/text\nbody: { type: text, data: '@not a file' }",
            "@not a file",
        ),
        (
            "method: POST\nurl: BASE/xml\nbody: { type: xml, data: '<a b=\"1\"/>' }",
            "<a b=\"1\"/>",
        ),
        (
            "method: POST\nurl: BASE/sparql\nbody: { type: sparql, data: 'SELECT ?s' }",
            "SELECT ?s",
        ),
        (
            "method: POST\nurl: BASE/graphql\nbody: { type: graphql, query: '{ a(x: \"1\") }', variables: '{\"n\":1}' }",
            "{\"query\":\"{ a(x: \\\"1\\\") }\",\"variables\":{\"n\":1}}",
        ),
        (
            "method: POST\nurl: BASE/file\nbody:\n  type: file\n  data:\n    - { filePath: 'a;\"b.txt', contentType: text/csv, selected: true }",
            "file text",
        ),
        (
            "method: POST\nurl: BASE/no-file\nbody: { type: file }",
            "content-type: application/octet-stream",
        ),
        (
            "method: POST\nurl: BASE/form\nbody:\n  type: form-urlencoded\n  data:\n    - { name: a b, value: \"1&2=3 +é\" }\n    - { name: unused, value: x, disabled: true }\n    - { name: c, value: '' }",
            "a+b=1%262%3D3+%2B%C3%A9&c=",
        ),
        (
            "method: POST\nurl: BASE/form\nbody: { type: form-urlencoded, data: [] }",
            "content-type: application/x-www-form-urlencoded",
        ),
        (
            "method: POST\nurl: BASE/multipart\nbody:\n  type: multipart-form\n  data:\n    - { name: t, type: text, value: '@x;type=y' }\n    - { name: j, type: text, value: '@{\"a\\b\": 1};x', contentType: application/json }\n    - { name: unused, type: text, value: x, disabled: true }\n    - { name: f, type: file, value: ['a;\"b.txt'], contentType: text/csv }",
            "file text",
        ),
        (
            "url: BASE/basic\nauth: { type: basic, username: me, password: \"p:w'\" }",
            "authorization: Basic bWU6cDp3Jw==",
        ),
        (
            "url: BASE/bearer\nauth: { type: bearer, token: t }",
            "authorization: Bearer t",
        ),
        (
            "url: BASE/key\nauth: { type: apikey, key: X-Key, value: '' }",
            "x-key: ",
        ),
        (
            "url: BASE/key\nauth: { type: apikey, key: k, value: v w, placement: query }",
            "GET /key?k=v+w HTTP/1.1",
        ),
    ] {
        let sent = receive(|base| {
            send(&http(&request.replace("BASE", base)), dir.path(), &options).unwrap();
        });
        assert!(sent.iter().any(|line| line == expected), "{sent:#?}");
        let mut text = String::new();
        let imported = receive(|base| {
            let original = http(&request.replace("BASE", base));
            text = to_curl(&original, dir.path(), &options, &BTreeSet::new())
                .unwrap()
                .0;
            let (http, ignored) = from_curl(&text).unwrap();
            if ignored.is_empty() {
                send(&http, dir.path(), &options).unwrap();
            } else {
                assert!(text.contains("--data-binary"), "{ignored:?}");
                send(&original, dir.path(), &options).unwrap();
            }
        });
        assert_eq!(imported, sent, "{text}");
        let run = receive(|base| {
            let original = http(&request.replace("BASE", base));
            let text = to_curl(&original, dir.path(), &options, &BTreeSet::new())
                .unwrap()
                .0;
            let status = Command::new("sh")
                .args([
                    "-c",
                    &format!("{text} --silent --max-time 10 --output /dev/null"),
                ])
                .status()
                .unwrap();
            assert!(status.success(), "{text}");
        });
        assert_eq!(run, sent, "{text}");
    }
}

#[test]
fn curl_quotes() {
    let (text, _) = copy(
        "method: POST\nurl: http://x\nbody: { type: text, data: \"it's $5\\nline\" }",
        &[],
        &[],
    );
    assert_eq!(
        text,
        "curl http://x/ \\\n  --location \\\n  --header 'Content-Type: text/plain' \\\n  --data-raw 'it'\\''s $5\nline'"
    );
}

#[test]
fn curl_copy_keeps_secrets_out() {
    let (text, kept) = copy(
        "url: http://{{host}}/{{password}}?k={{password}}\nheaders:\n  - { name: A, value: '{{wrapped}} {{missing}} {{host}}' }\nauth: { type: basic, username: me, password: '{{password}}' }",
        &[
            ("host", "example.com"),
            ("password", "pw"),
            ("wrapped", "<{{password}}>"),
            ("unused", "s"),
        ],
        &["password", "unused"],
    );
    assert_eq!(
        text,
        "curl 'http://example.com/{{password}}?k={{password}}' \\\n  --location \\\n  --header 'A: <{{password}}> {{missing}} example.com' \\\n  --user 'me:{{password}}'"
    );
    assert_eq!(kept, ["missing", "password"]);
}

#[test]
fn oauth2_token_stays_a_placeholder() {
    for (placement, expected) in [
        ("header: Bearer", "'Authorization: Bearer {{access_token}}'"),
        ("query: token", "token={{access_token}}'"),
    ] {
        let (text, kept) = copy(
            &format!(
                "url: http://x\nauth:\n  type: oauth2\n  flow: client_credentials\n  accessTokenUrl: http://127.0.0.1:1/token\n  tokenConfig:\n    placement: {{ {placement} }}"
            ),
            &[],
            &[],
        );
        assert!(text.contains(expected), "{text}");
        assert_eq!(kept, ["access_token"]);
    }
}

#[test]
fn a_variable_with_the_name_of_the_token_keeps_its_value() {
    let yaml = "url: http://x/{{access_token}}";
    let variables = [("access_token", "mine")];
    let (text, kept) = copy(yaml, &variables, &[]);
    assert!(text.starts_with("curl http://x/mine "), "{text}");
    assert!(kept.is_empty());
    let (text, kept) = copy(yaml, &variables, &["access_token"]);
    assert!(text.contains("{{access_token}}"), "{text}");
    assert_eq!(kept, ["access_token"]);
}

#[test]
fn settings_and_errors() {
    let options = Options {
        follow_redirects: false,
        ..Default::default()
    };
    let none = BTreeSet::new();
    let copy = |yaml: &str| to_curl(&http(yaml), Path::new("/"), &options, &none);
    assert_eq!(copy("url: http://x").unwrap().0, "curl http://x/");
    assert_eq!(
        copy("url: ''").unwrap_err().to_string(),
        "The URL is empty."
    );
    let many = http(
        "method: POST\nurl: http://x\nbody:\n  type: multipart-form\n  data:\n    - { name: f, type: file, value: [/a, /b] }",
    );
    let (text, _) = to_curl(&many, Path::new("/"), &options, &none).unwrap();
    let (back, _) = from_curl(&text).unwrap();
    let json = serde_json::to_value(back.body).unwrap();
    assert_eq!(json["data"][1]["value"], serde_json::json!(["/b"]));
}

#[test]
fn json_comments_are_not_copied() {
    let (command, _) = copy(
        "method: POST\nurl: https://a.example/\nbody:\n  type: json\n  data: '[1] // one'\n",
        &[],
        &[],
    );
    assert!(command.contains("[1]"), "{command}");
    assert!(!command.contains("one"), "{command}");
}
