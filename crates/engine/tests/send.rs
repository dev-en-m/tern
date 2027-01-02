use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::thread;
use std::time::Duration;

use collection::HttpDetails;
use engine::{CookieRow, EngineError, Options, Response, send};
use httpmock::prelude::*;

const TIMEOUT: Duration = Duration::from_secs(5);

fn details(yaml: &str) -> HttpDetails {
    serde_saphyr::from_str(yaml).unwrap()
}

fn timeout(timeout: Duration) -> Options {
    Options {
        timeout,
        ..Options::default()
    }
}

fn send_yaml(yaml: &str) -> Result<Response, EngineError> {
    send(&details(yaml), Path::new("."), &timeout(TIMEOUT))
}

#[test]
fn sends_method_and_enabled_headers() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.method(POST)
            .path("/users")
            .header("x-on", "1")
            .header_missing("x-off");
        then.status(201)
            .header("content-type", "text/plain")
            .body("created");
    });
    let response = send_yaml(&format!(
        "method: post\nurl: {}/users\nheaders:\n  - name: X-On\n    value: \"1\"\n  - name: X-Off\n    value: \"2\"\n    disabled: true\n",
        server.base_url()
    ))
    .unwrap();
    mock.assert();
    assert_eq!(response.status, 201);
    assert_eq!(response.status_text, "Created");
    assert_eq!(response.body, b"created");
    assert_eq!(response.size_bytes, 7);
    assert_eq!(response.content_type.as_deref(), Some("text/plain"));
    assert!(
        response
            .headers
            .contains(&("content-type".into(), "text/plain".into()))
    );
}

#[test]
fn method_defaults_to_get() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.method(GET).path("/");
        then.status(204);
    });
    let response = send_yaml(&format!("url: {}/\n", server.base_url())).unwrap();
    mock.assert();
    assert_eq!(response.status, 204);
    assert_eq!(response.content_type, None);
}

#[test]
fn query_and_path_params() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.method(GET)
            .path("/users/7/posts")
            .query_param("limit", "10")
            .query_param_missing("sort");
        then.status(200);
    });
    send_yaml(&format!(
        "url: {}/users/:id/posts?limit=5\nparams:\n  - name: limit\n    value: \"10\"\n    type: query\n  - name: sort\n    value: name\n    type: query\n    disabled: true\n  - name: id\n    value: \"7\"\n    type: path\n",
        server.base_url()
    ))
    .unwrap();
    mock.assert();
}

#[test]
fn all_disabled_query_params_remove_the_query() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.path("/items").query_param_missing("limit");
        then.status(200);
    });
    send_yaml(&format!(
        "url: {}/items?limit=5\nparams:\n  - name: limit\n    value: \"5\"\n    type: query\n    disabled: true\n",
        server.base_url()
    ))
    .unwrap();
    mock.assert();
}

#[test]
fn url_query_is_kept_when_there_are_no_query_params() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.path("/search").query_param("q", "rust");
        then.status(200);
    });
    send_yaml(&format!("url: {}/search?q=rust\n", server.base_url())).unwrap();
    mock.assert();
}

#[test]
fn url_without_scheme_gets_http() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.path("/ping");
        then.status(200);
    });
    let address = server.base_url().replace("http://", "");
    send_yaml(&format!("url: {address}/ping\n")).unwrap();
    mock.assert();
}

fn auth_mock<'a>(server: &'a MockServer, header: &str) -> httpmock::Mock<'a> {
    let header = header.to_string();
    server.mock(move |when, then| {
        when.header("authorization", header);
        then.status(200);
    })
}

#[test]
fn basic_auth() {
    let server = MockServer::start();
    let mock = auth_mock(&server, "Basic YWRtaW46c2VjcmV0");
    send_yaml(&format!(
        "url: {}\nauth:\n  type: basic\n  username: admin\n  password: secret\n",
        server.base_url()
    ))
    .unwrap();
    mock.assert();
}

#[test]
fn bearer_auth() {
    let server = MockServer::start();
    let mock = auth_mock(&server, "Bearer abc123");
    send_yaml(&format!(
        "url: {}\nauth:\n  type: bearer\n  token: abc123\n",
        server.base_url()
    ))
    .unwrap();
    mock.assert();
}

#[test]
fn apikey_header_is_the_default_placement() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header("x-api-key", "k1");
        then.status(200);
    });
    send_yaml(&format!(
        "url: {}\nauth:\n  type: apikey\n  key: x-api-key\n  value: k1\n",
        server.base_url()
    ))
    .unwrap();
    mock.assert();
}

#[test]
fn apikey_query() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.query_param("api_key", "k1").query_param("a", "b");
        then.status(200);
    });
    send_yaml(&format!(
        "url: {}/?a=b\nauth:\n  type: apikey\n  key: api_key\n  value: k1\n  placement: query\n",
        server.base_url()
    ))
    .unwrap();
    mock.assert();
}

#[test]
fn inherit_unsupported_and_empty_auth_send_nothing() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header_missing("authorization");
        then.status(200);
    });
    for auth in [
        "auth: inherit",
        "auth:\n  type: oauth2\n  flow: device",
        "auth:\n  type: apikey\n  value: no-key",
    ] {
        send_yaml(&format!("url: {}\n{auth}\n", server.base_url())).unwrap();
    }
    mock.assert_calls(3);
}

#[test]
fn measures_time_and_size() {
    let server = MockServer::start();
    server.mock(|_, then| {
        then.status(200)
            .delay(Duration::from_millis(50))
            .body("0123456789");
    });
    let response = send_yaml(&format!("url: {}\n", server.base_url())).unwrap();
    assert!(response.duration >= Duration::from_millis(50));
    assert_eq!(response.size_bytes, 10);
}

#[test]
fn empty_url_is_an_error() {
    assert!(matches!(
        send_yaml("method: GET\n"),
        Err(EngineError::EmptyUrl)
    ));
    assert!(matches!(
        send_yaml("url: \"  \"\n"),
        Err(EngineError::EmptyUrl)
    ));
}

#[test]
fn bad_url_is_an_error() {
    let err = send_yaml("url: \"http://[broken/users\"\n").unwrap_err();
    assert!(matches!(err, EngineError::BadUrl(_)), "{err:?}");
    assert!(err.to_string().starts_with("The URL is not valid"));
}

#[test]
fn bad_method_is_an_error() {
    let err = send_yaml("method: \"BAD METHOD\"\nurl: http://localhost\n").unwrap_err();
    assert!(matches!(err, EngineError::BadMethod(_)), "{err:?}");
}

#[test]
fn connection_refused_is_a_clear_error() {
    let err = send_yaml("url: http://127.0.0.1:1\n").unwrap_err();
    assert!(matches!(err, EngineError::Connect(_)), "{err:?}");
    assert!(err.to_string().starts_with("Could not connect"));
}

#[test]
fn timeout_is_a_clear_error() {
    let server = MockServer::start();
    server.mock(|_, then| {
        then.status(200).delay(Duration::from_millis(500));
    });
    let request = details(&format!("url: {}\n", server.base_url()));
    let err = send(
        &request,
        Path::new("."),
        &timeout(Duration::from_millis(100)),
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::Timeout), "{err:?}");
}

#[test]
fn bad_header_name_is_a_request_error() {
    let err =
        send_yaml("url: http://127.0.0.1:1\nheaders:\n  - name: \"bad name\"\n    value: x\n")
            .unwrap_err();
    assert!(matches!(err, EngineError::Request(_)), "{err:?}");
}

#[test]
fn reads_set_cookie_headers() {
    let server = MockServer::start();
    server.mock(|_, then| {
        then.status(200)
            .header(
                "set-cookie",
                "session=abc; Domain=example.com; Path=/app; Expires=Wed, 21 Oct 2026 07:28:00 GMT; Secure; HttpOnly",
            )
            .header("set-cookie", "theme=dark")
            .header("set-cookie", "=");
    });
    let response = send_yaml(&format!("url: {}\n", server.base_url())).unwrap();
    assert_eq!(
        response.cookies,
        [
            CookieRow {
                name: "session".into(),
                value: "abc".into(),
                domain: "example.com".into(),
                path: "/app".into(),
                expires: "2026-10-21 07:28:00 UTC".into(),
                secure: true,
                http_only: true,
            },
            CookieRow {
                name: "theme".into(),
                value: "dark".into(),
                domain: String::new(),
                path: String::new(),
                expires: "Session".into(),
                secure: false,
                http_only: false,
            },
        ]
    );
}

#[test]
fn encode_url_keeps_special_characters_in_a_value() {
    let server = MockServer::start();
    let encoded = server.mock(|when, then| {
        when.path("/s").query_param("q", "x&y=1 +");
        then.status(200);
    });
    let raw = server.mock(|when, then| {
        when.path("/s")
            .query_param("q", "x")
            .query_param_exists("y");
        then.status(200);
    });
    let http = details(&format!(
        "url: {}/s\nparams:\n  - name: q\n    value: x&y=1 +\n    type: query\n",
        server.base_url()
    ));
    let encode = |encode_url| Options {
        encode_url,
        ..timeout(TIMEOUT)
    };
    send(&http, Path::new("."), &encode(true)).unwrap();
    encoded.assert();
    send(&http, Path::new("."), &encode(false)).unwrap();
    raw.assert();
}

#[test]
fn encode_url_comes_from_the_settings() {
    let settings: collection::Settings = serde_saphyr::from_str("encodeUrl: true\n").unwrap();
    assert!(Options::new(Default::default(), Some(&settings)).encode_url);
    assert!(!Options::new(Default::default(), None).encode_url);
}

#[test]
fn a_query_name_without_a_value_keeps_its_form() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.path("/r")
            .is_true(|request| request.uri().query() == Some("members&a%20b&kind=&x=1"));
        then.status(200);
    });
    let param =
        |name: &str, value: &str| format!("  - {{name: {name}, value: '{value}', type: query}}\n");
    let params = [("members", ""), ("a b", ""), ("kind", ""), ("x", "1")];
    let params: String = params.iter().map(|(n, v)| param(n, v)).collect();
    let yaml = format!(
        "url: {}/r?members&a%20b&kind=&x=1\nparams:\n{params}",
        server.base_url()
    );
    let http = details(&yaml);
    for encode_url in [true, false] {
        let options = Options {
            encode_url,
            ..timeout(TIMEOUT)
        };
        send(&http, Path::new("."), &options).unwrap();
    }
    mock.assert_calls(2);
}

#[test]
fn header_values_can_have_any_text() {
    let auth = "auth: {type: apikey, key: X-Key, value: é}\n";
    let headers = "headers:\n  - {name: X-Name, value: José 😀}\n  - {name: X-Lines, value: \"a\\r\\nb\\n\"}\n  - {name: ' ', value: lost}\n";
    let (_, request) = exchange(answer("200 OK", b""), &format!("{auth}{headers}"));
    for line in [
        "x-name: josé 😀\r\n",
        "x-lines: ab\r\n",
        "x-key: \u{fffd}\r\n",
    ] {
        assert!(request.contains(line), "{request}");
    }
    assert!(!request.contains("lost"), "{request}");
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header("authorization", "Bearer token");
        then.status(200);
    });
    let auth = "auth: {type: bearer, token: \"token\\n\"}\n";
    send_yaml(&format!("url: {}/\n{auth}", server.base_url())).unwrap();
    mock.assert();
}

#[test]
fn odata_path_params() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.path("/Users('7')/Items(Id=7,Name='a',Other=:none)/a:id/f(:id");
        then.status(200);
    });
    send_yaml(&format!(
        "url: \"{}/Users(':id')/Items(Id=:id,Name=':name',Other=:none)/a:id/f(:id\"\nparams:\n  - {{name: id, value: \"7\", type: path}}\n  - {{name: name, value: a, type: path}}\n",
        server.base_url()
    ))
    .unwrap();
    mock.assert();
}

fn exchange(answer: Vec<u8>, more: &str) -> (Response, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        let size = stream.read(&mut request).unwrap();
        stream.write_all(&answer).unwrap();
        String::from_utf8_lossy(&request[..size]).to_lowercase()
    });
    let response = send_yaml(&format!("url: http://{address}/\n{more}")).unwrap();
    (response, server.join().unwrap())
}

fn raw_answer(answer: Vec<u8>) -> Response {
    let (response, request) = exchange(answer, "");
    for name in ["gzip", "deflate", "br"] {
        assert!(request.contains(name), "{request}");
    }
    response
}

fn answer(head: &str, body: &[u8]) -> Vec<u8> {
    let size = body.len();
    let head = format!("HTTP/1.1 {head}\r\ncontent-length: {size}\r\nconnection: close\r\n\r\n");
    [head.as_bytes(), body].concat()
}

#[test]
fn compressed_responses_are_readable() {
    let bodies: [(&str, &[u8]); 3] = [
        (
            "gzip",
            &[
                31, 139, 8, 0, 0, 0, 0, 0, 0, 255, 171, 86, 74, 84, 178, 50, 172, 5, 0, 175, 172,
                27, 86, 7, 0, 0, 0,
            ],
        ),
        (
            "deflate",
            &[120, 156, 171, 86, 74, 84, 178, 50, 172, 5, 0, 8, 42, 2, 9],
        ),
        ("br", &[11, 3, 128, 123, 34, 97, 34, 58, 49, 125, 3]),
    ];
    for (name, body) in bodies {
        let response = raw_answer(answer(&format!("200 OK\r\ncontent-encoding: {name}"), body));
        assert_eq!(response.text(), r#"{"a":1}"#, "{name}");
    }
}

#[test]
fn the_text_uses_the_charset() {
    let text = |kind: &str, body: &[u8]| {
        raw_answer(answer(&format!("200 OK\r\ncontent-type: {kind}"), body)).text()
    };
    assert_eq!(text("text/plain; charset=ISO-8859-1", b"caf\xe9"), "café");
    assert_eq!(
        text("text/plain;Charset=\"utf-16\"", b"\xfe\xff\x00a\x00\xe9"),
        "aé"
    );
    assert_eq!(text("application/json", b"\xef\xbb\xbf{}"), "{}");
    assert_eq!(text("text/plain; charset=none", "é".as_bytes()), "é");
}

#[test]
fn the_status_text_of_the_server_is_shown() {
    assert_eq!(raw_answer(answer("200 Fine", b"")).status_text, "Fine");
    let text = raw_answer(answer("200 Très bien\r\nx-name: café", b""));
    assert_eq!(text.status_text, "OK");
    assert!(text.headers.contains(&("x-name".into(), "café".into())));
    let head = b"HTTP/1.1 200 OK\r\nx-name: caf\xe9\r\ncontent-length: 0\r\n\r\n";
    let latin = raw_answer(head.to_vec());
    assert!(latin.headers.contains(&("x-name".into(), "café".into())));
    assert_eq!(
        raw_answer(answer("404 Not Found", b"")).status_text,
        "Not Found"
    );
}
