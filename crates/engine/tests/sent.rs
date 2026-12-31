use std::path::Path;

use collection::HttpDetails;
use engine::{EngineError, Options, Sent, encoded_forms, send};
use httpmock::prelude::*;
use serde_json::{Value, json};

fn sent(http: Value) -> (Sent, Result<u16, EngineError>) {
    let http: HttpDetails = serde_json::from_value(http).unwrap();
    let options = Options {
        sent: Some(Default::default()),
        ..Default::default()
    };
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"));
    let result = send(&http, folder, &options).map(|response| response.status);
    let sent = options.sent.unwrap().lock().unwrap().clone().unwrap();
    (sent, result)
}

#[test]
fn the_sent_request_is_recorded() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.any_request();
        then.status(200);
    });
    let (request, status) = sent(json!({
        "method": "post",
        "url": server.url("/a"),
        "params": [{"name": "q", "value": "a b", "type": "query"}],
        "headers": [{"name": "X-One", "value": "1"}, {"name": "X-Off", "value": "2", "disabled": true}],
        "auth": {"type": "bearer", "token": "t"},
        "body": {"type": "json", "data": "{\"a\": 1}"},
    }));
    assert_eq!(status.unwrap(), 200);
    assert_eq!(request.method, "POST");
    assert_eq!(request.url, server.url("/a?q=a%20b"));
    let header = |name: &str| {
        let mut headers = request.headers.iter();
        headers.find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    };
    assert_eq!(header("x-one"), Some("1"));
    assert_eq!(header("x-off"), None);
    assert_eq!(header("authorization"), Some("Bearer t"));
    assert_eq!(header("content-type"), Some("application/json"));
    assert_eq!(request.body, b"{\"a\": 1}");

    let (request, status) = sent(json!({
        "method": "POST",
        "url": server.url("/b"),
        "body": {"type": "multipart-form", "data": [
            {"name": "a", "type": "text", "value": "1"},
            {"name": "off", "type": "text", "value": "1", "disabled": true},
            {"name": "f", "type": "file", "value": ["Cargo.toml", "src/lib.rs"]},
        ]},
    }));
    assert_eq!(status.unwrap(), 200);
    let body = String::from_utf8(request.body).unwrap();
    assert_eq!(body, "a: 1\nf: @Cargo.toml\nf: @src/lib.rs");

    let (request, status) = sent(json!({"url": "http://127.0.0.1:1/x"}));
    assert!(status.is_err());
    assert_eq!(request.url, "http://127.0.0.1:1/x");
    assert_eq!(request.body, b"");
}

#[test]
fn a_text_has_each_encoded_form() {
    let forms = encoded_forms("a b&\"c~");
    for form in ["a%20b%26%22c~", "a+b%26%22c%7E", "a%20b&%22c~"] {
        assert!(forms.iter().any(|f| f == form), "{form} {forms:?}");
    }
}
