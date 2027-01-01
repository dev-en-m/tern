use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::thread;

use collection::HttpDetails;
use engine::{Code, Options, Variables, languages, to_code};

const HARD: &str = r#"{"a": "it's \"q\" $x ${y} #{z} \\ \n 100% é"}"#;

fn code(yaml: &str, secrets: &[&str]) -> Option<Code> {
    let http: HttpDetails = serde_saphyr::from_str(yaml).unwrap();
    let variables = [("host", "http://h"), ("secret", "hidden")];
    let variables = variables.map(|(n, v)| (n.to_string(), v.to_string()));
    let options = Options {
        variables: variables.into_iter().collect::<Variables>(),
        ..Default::default()
    };
    let secrets: BTreeSet<String> = secrets.iter().map(|s| s.to_string()).collect();
    to_code(&http, &options, &secrets).unwrap()
}

fn text(code: &Code, language: &str) -> String {
    let index = languages().position(|name| name == language).unwrap();
    code.text(index)
}

fn hard(base: &str) -> String {
    let body = serde_json::json!(format!("{HARD}\nline\ttwo"));
    format!(
        "method: PUT\nurl: \"{base}/a?x=$d&b=a%20b\"\nheaders:\n  - {{ name: X-Quote, value: \"it's \\\"q\\\" $x #{{z}} \\\\\" }}\n  - {{ name: X-Two, value: a }}\n  - {{ name: x-two, value: b }}\n  - {{ name: Cookie, value: a=1 }}\n  - {{ name: cookie, value: b=2 }}\n  - {{ name: off, value: x, disabled: true }}\nbody: {{ type: json, data: {body} }}\nauth: {{ type: basic, username: me, password: \"p:w'\" }}\n"
    )
}

fn run(program: &str, language: &str, yaml: impl Fn(&str) -> String) -> (String, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut data = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let count = stream.read(&mut buffer).unwrap();
            data.extend_from_slice(&buffer[..count]);
            let all = String::from_utf8(data.clone()).unwrap();
            let Some((head, body)) = all.split_once("\r\n\r\n") else {
                continue;
            };
            let length = head.lines().find_map(|line| {
                let (name, value) = line.split_once(": ")?;
                let found = name.eq_ignore_ascii_case("content-length");
                found.then(|| value.parse::<usize>().unwrap())
            });
            if body.len() >= length.unwrap_or_default() {
                let answer = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok";
                stream.write_all(answer.as_bytes()).unwrap();
                return (head.to_string(), body.to_string());
            }
        }
    });
    let code = text(&code(&yaml(&base), &[]).unwrap(), language);
    let flag = if program == "ruby" { "-e" } else { "-c" };
    let output = Command::new(program).args([flag, &code]).output().unwrap();
    let printed = String::from_utf8_lossy(&output.stdout).into_owned();
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(printed, "200\nok\n", "{code}\n{error}");
    server.join().unwrap()
}

#[test]
fn code_sends_the_same_request() {
    for (program, language) in [("python3", "Python (http.client)"), ("ruby", "Ruby")] {
        let (head, body) = run(program, language, hard);
        assert!(head.starts_with("PUT /a?x=$d&b=a%20b HTTP/1.1"), "{head}");
        let lines: Vec<_> = head
            .lines()
            .filter_map(|line| line.split_once(": "))
            .map(|(name, value)| (name.to_lowercase(), value))
            .collect();
        for expected in [
            ("x-quote", "it's \"q\" $x #{z} \\"),
            ("x-two", "a, b"),
            ("cookie", "a=1; b=2"),
            ("content-type", "application/json"),
            ("authorization", "Basic bWU6cDp3Jw=="),
        ] {
            let expected = (expected.0.to_string(), expected.1);
            assert!(lines.contains(&expected), "{expected:?} {head}");
        }
        assert!(!head.contains("off"), "{head}");
        assert_eq!(body, format!("{HARD}\nline\ttwo"));
        let (head, body) = run(program, language, |base| format!("url: {base}"));
        assert!(head.starts_with("GET / HTTP/1.1"), "{head}");
        assert_eq!(body, "");
    }
}

#[test]
fn bodies_have_their_type() {
    for (yaml, kind, body) in [
        (
            "body: { type: form-urlencoded, data: [{ name: a b, value: '&' }] }",
            "application/x-www-form-urlencoded",
            "a+b=%26",
        ),
        (
            "body: { type: multipart-form, data: [{ name: 'a\"b', type: text, value: v, contentType: text/css }, { name: c, type: text, value: d }] }",
            "multipart/form-data; boundary=----TernFormBoundary7Qb2Xk9",
            "------TernFormBoundary7Qb2Xk9\\r\\nContent-Disposition: form-data; name=\\\"a%22b\\\"\\r\\nContent-Type: text/css\\r\\n\\r\\nv\\r\\n------TernFormBoundary7Qb2Xk9\\r\\nContent-Disposition: form-data; name=\\\"c\\\"\\r\\n\\r\\nd\\r\\n------TernFormBoundary7Qb2Xk9--\\r\\n",
        ),
        (
            "headers: [{ name: content-type, value: own }]\nbody: { type: text, data: t }",
            "own",
            "t",
        ),
    ] {
        let code = code(&format!("method: POST\nurl: http://h\n{yaml}"), &[]).unwrap();
        let python = text(&code, "Python (requests)");
        assert!(python.contains(&format!("\": \"{kind}\",\n")), "{python}");
        assert!(python.contains(&format!("body = \"{body}\"\n")), "{python}");
    }
    for body in [
        "{ type: multipart-form, data: [{ name: f, type: file, value: [a] }] }",
        "{ type: file, data: [{ filePath: a, contentType: a/b, selected: true }] }",
    ] {
        assert!(code(&format!("url: http://h\nbody: {body}"), &[]).is_none());
    }
    let empty = code("url: http://h\nbody: { type: json, data: '' }", &[]).unwrap();
    assert!(text(&empty, "Go").contains("\"http://h/\", nil)"));
}

#[test]
fn code_keeps_secret_names() {
    let secret = "url: \"{{host}}/{{secret}}\"\nheaders: [{ name: a, value: \"{{secret}}\" }]\nbody: { type: text, data: \"{{secret}} {{none}}\" }\n";
    for (auth, line, kept) in [
        (
            "{ type: basic, username: me, password: \"{{secret}}\" }",
            "\"Authorization\": \"Basic {{username:password in Base64}}\"",
            vec!["none", "secret", "username:password in Base64"],
        ),
        (
            "{ type: bearer, token: \"{{secret}}\" }",
            "\"Authorization\": \"Bearer {{secret}}\"",
            vec!["none", "secret"],
        ),
        (
            "{ type: apikey, key: A, value: \"{{secret}}\" }",
            "\"A\": \"{{secret}}\"",
            vec!["none", "secret"],
        ),
        (
            "{ type: digest, username: me, password: p }",
            "\"a\": \"{{secret}}\"",
            vec!["none", "secret"],
        ),
    ] {
        let code = code(&format!("{secret}auth: {auth}"), &["secret"]).unwrap();
        assert_eq!(code.kept, kept);
        let text = text(&code, "JavaScript (fetch)");
        assert!(text.contains("fetch(\"http://h/{{secret}}\""), "{text}");
        assert!(text.contains(line), "{text}");
        assert!(text.contains("body: \"{{secret}} {{none}}\""), "{text}");
        assert!(!text.contains("hidden"), "{text}");
    }
}

#[test]
fn each_language_has_correct_text() {
    let body = "method: POST\nurl: https://h/p\nheaders: [{ name: X-E, value: '' }, { name: X-M, value: '$a #b ’c’ \"d\"' }]\nbody: { type: text, data: \"\\u0001$a #b ’c’ 'd' \\\\ \\r\" }";
    let full = code(body, &[]).unwrap();
    let bare = code("url: https://h/p", &[]).unwrap();
    for (language, with_body, without) in [
        (
            "JavaScript (fetch)",
            r#"  body: "\u0001$a #b ’c’ 'd' \\ \r","#,
            "  headers: {\n  },\n});",
        ),
        (
            "Node.js (axios)",
            r#"  data: "\u0001$a #b"#,
            "  },\n  validateStatus",
        ),
        (
            "Python (requests)",
            ", data=body.encode())",
            "headers=headers)\n",
        ),
        (
            "Python (http.client)",
            "HTTPSConnection(\"h\")",
            "\"GET\", \"/p\", None, headers)",
        ),
        ("Go", r#"strings.NewReader("\u0001$a #b"#, "\"net/http\"\n)"),
        (
            "Java",
            r#"BodyPublishers.ofString("\u0001$a"#,
            "BodyPublishers.noBody())",
        ),
        (
            "Kotlin (OkHttp)",
            r#""\u0001\$a #b ’c’ 'd' \\ \r".toRequestBody()"#,
            ".method(\"GET\", null)",
        ),
        (
            "C#",
            "request.Content.Headers.TryAddWithoutValidation(\"Content-Type\", \"text/plain\");",
            "\"https://h/p\");\nusing var response",
        ),
        (
            "PHP (cURL)",
            r#""\u{1}\$a #b"#,
            "CURLOPT_HTTPHEADER => [\n    ],",
        ),
        ("PHP (cURL)", "        \"X-E;\",\n", "\"GET\""),
        (
            "Ruby",
            r#"request.body = "\u{1}$a \#b"#,
            "new(\"GET\", false, true, uri)\nresponse",
        ),
        (
            "Rust (reqwest)",
            r#".body("\u{1}$a #b"#,
            "\"https://h/p\")\n        .send()",
        ),
        (
            "Swift",
            r#"request.httpBody = Data("\u{1}$a #b"#,
            "httpMethod = \"GET\"\nlet",
        ),
        (
            "PowerShell",
            "GetBytes('\u{1}$a #b ’’c’’ ''d'' \\ \r')",
            "-Method 'GET' -Headers $headers\n",
        ),
        (
            "PowerShell",
            "-ContentType 'text/plain' -Body $body",
            "$headers = @{\n}",
        ),
        (
            "Shell (HTTPie)",
            "--raw '\u{1}$a #b",
            "http --ignore-stdin GET https://h/p\n",
        ),
        ("Shell (HTTPie)", " \\\n  'X-E;'", "GET"),
        (
            "Shell (Wget)",
            "  --body-data '\u{1}$a",
            "  --method GET \\\n  https://h/p\n",
        ),
    ] {
        let text_with = text(&full, language);
        assert!(text_with.contains(with_body), "{language}\n{text_with}");
        let text_without = text(&bare, language);
        assert!(text_without.contains(without), "{language}\n{text_without}");
    }
    assert_eq!(full.text(99), "");
    let other = code(
        "method: HEAD\nurl: http://h\nheaders: [{ name: content-type, value: a }]",
        &[],
    );
    let other = other.unwrap();
    assert!(text(&other, "PHP (cURL)").contains("CURLOPT_NOBODY"));
    assert!(text(&other, "Ruby").contains("false, false, uri"));
    assert!(!text(&other, "C#").contains("Content-Type"));
    let post = code("method: POST\nurl: http://h", &[]).unwrap();
    assert!(text(&post, "Kotlin (OkHttp)").contains("\"\".toRequestBody()"));
    let custom = code("method: purge\nurl: http://h", &[]).unwrap();
    assert!(text(&custom, "PowerShell").contains("-CustomMethod 'PURGE'"));
}
