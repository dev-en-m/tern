use std::fs;
use std::path::Path;
use std::time::Duration;

use collection::HttpDetails;
use engine::{EngineError, Options, Response, send};
use httpmock::prelude::*;

fn send_in(dir: &Path, server: &MockServer, body: &str) -> Result<Response, EngineError> {
    send_with_headers(dir, server, "", body)
}

fn send_with_headers(
    dir: &Path,
    server: &MockServer,
    headers: &str,
    body: &str,
) -> Result<Response, EngineError> {
    let yaml = format!(
        "method: POST\nurl: {}/in\n{headers}body:\n{body}",
        server.base_url()
    );
    let http: HttpDetails = serde_saphyr::from_str(&yaml).unwrap();
    let options = Options {
        timeout: Duration::from_secs(5),
        ..Options::default()
    };
    send(&http, dir, &options)
}

fn here() -> &'static Path {
    Path::new(".")
}

#[test]
fn json_body() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header("content-type", "application/json")
            .body(r#"{ "name": "John" }"#);
        then.status(201);
    });
    send_in(
        here(),
        &server,
        "  type: json\n  data: '{ \"name\": \"John\" }'\n",
    )
    .unwrap();
    mock.assert();
}

#[test]
fn user_content_type_wins() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header("content-type", "application/vnd.api+json")
            .header_count("content-type", ".*", 1);
        then.status(200);
    });
    send_with_headers(
        here(),
        &server,
        "headers:\n  - name: content-type\n    value: application/vnd.api+json\n",
        "  type: json\n  data: '{}'\n",
    )
    .unwrap();
    mock.assert();
}

#[test]
fn disabled_user_content_type_is_ignored() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header("content-type", "text/plain");
        then.status(200);
    });
    send_with_headers(
        here(),
        &server,
        "headers:\n  - name: Content-Type\n    value: text/csv\n    disabled: true\n",
        "  type: text\n  data: a\n",
    )
    .unwrap();
    mock.assert();
}

#[test]
fn invalid_json_is_sent_as_it_is() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header("content-type", "application/json")
            .body("{ name: ");
        then.status(200);
    });
    send_in(here(), &server, "  type: json\n  data: '{ name: '\n").unwrap();
    mock.assert();
}

#[test]
fn valid_json_is_sent_without_outer_space() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.body("{\"a\": 1}");
        then.status(200);
    });
    send_in(
        here(),
        &server,
        "  type: json\n  data: |2+\n     {\"a\": 1}\n\n\n",
    )
    .unwrap();
    mock.assert();
}

#[test]
fn json_comments_are_removed() {
    for (text, expected) in [
        ("{\"a\": 1}", "{\"a\": 1}"),
        ("{\n  \"a\": 1 // one\r\n}", "{\n  \"a\": 1 \n}"),
        ("[1, /* two\n */ 2]", "[1,  2]"),
        ("[1] // end", "[1] "),
        (
            "{\"u\": \"https://a/*b*/\"} // c",
            "{\"u\": \"https://a/*b*/\"} ",
        ),
        (r#"["a\"//b", "c\\"] // "d""#, r#"["a\"//b", "c\\"] "#),
        ("[\"é\", /* ü */ 1]", "[\"é\",  1]"),
        ("[1 / 2]", "[1 / 2]"),
        ("[1] /* open", "[1] /* open"),
        ("[\n  // a\n  /* b */\n  /* c */ 1\n]", "[\n 1\n]"),
        ("[1]\n// end", "[1]\n"),
        ("[\"open // a", "[\"open // a"),
    ] {
        assert_eq!(engine::strip_json_comments(text), expected, "{text}");
    }
}

#[test]
fn json_with_comments_is_sent_without_them() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header("content-type", "application/json")
            .body("{\n  \"a\": 1\n}");
        then.status(200);
    });
    send_in(
        here(),
        &server,
        "  type: json\n  data: |-\n    {\n      \"a\": 1\n    //   \"b\": 2\n    }\n",
    )
    .unwrap();
    mock.assert();
}

#[test]
fn json_with_only_a_comment_sends_no_body() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header_missing("content-type").body("");
        then.status(200);
    });
    send_in(here(), &server, "  type: json\n  data: '// none'\n").unwrap();
    mock.assert();
}

#[test]
fn empty_json_body_sends_no_body() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header_missing("content-type").body("");
        then.status(200);
    });
    send_in(here(), &server, "  type: json\n  data: \"  \"\n").unwrap();
    mock.assert();
}

#[test]
fn text_and_xml_bodies() {
    let server = MockServer::start();
    let text = server.mock(|when, then| {
        when.header("content-type", "text/plain").body("hello");
        then.status(200);
    });
    let xml = server.mock(|when, then| {
        when.header("content-type", "application/xml").body("<a/>");
        then.status(200);
    });
    send_in(here(), &server, "  type: text\n  data: hello\n").unwrap();
    send_in(here(), &server, "  type: xml\n  data: <a/>\n").unwrap();
    text.assert();
    xml.assert();
}

#[test]
fn form_urlencoded_body() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header("content-type", "application/x-www-form-urlencoded")
            .body("user=john&city=New+York");
        then.status(200);
    });
    send_in(
        here(),
        &server,
        "  type: form-urlencoded\n  data:\n    - name: user\n      value: john\n    - name: city\n      value: New York\n    - name: secret\n      value: x\n      disabled: true\n",
    )
    .unwrap();
    mock.assert();
}

#[test]
fn multipart_text_and_files() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("files")).unwrap();
    fs::write(dir.path().join("files/a.txt"), "AAA").unwrap();
    fs::write(dir.path().join("files/b.txt"), "BBB").unwrap();
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header_includes("content-type", "multipart/form-data; boundary=")
            .body_includes("name=\"title\"\r\n\r\nMy avatar")
            .body_includes("name=\"doc\"; filename=\"a.txt\"\r\nContent-Type: text/csv\r\n\r\nAAA")
            .body_includes("filename=\"b.txt\"")
            .body_includes("BBB")
            .body_includes("name=\"plain\"; filename=\"a.txt\"\r\nContent-Type: text/plain")
            .body_includes("name=\"json\"\r\nContent-Type: application/json\r\n\r\n{}")
            .body_includes("name=\"empty\"\r\n\r\ne")
            .body_excludes("skipped");
        then.status(200);
    });
    send_in(
        dir.path(),
        &server,
        "  type: multipart-form\n  data:\n    - name: title\n      type: text\n      value: My avatar\n    - name: json\n      type: text\n      value: \"{}\"\n      contentType: application/json\n    - name: empty\n      type: text\n      value: e\n      contentType: \"\"\n    - name: doc\n      type: file\n      value:\n        - files/a.txt\n        - files/b.txt\n      contentType: text/csv\n    - name: plain\n      type: file\n      value: files/a.txt\n    - name: skipped\n      type: text\n      value: x\n      disabled: true\n",
    )
    .unwrap();
    mock.assert();
}

#[test]
fn missing_multipart_file_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let server = MockServer::start();
    let err = send_in(
        dir.path(),
        &server,
        "  type: multipart-form\n  data:\n    - name: doc\n      type: file\n      value: nope.txt\n",
    )
    .unwrap_err();
    assert!(
        matches!(&err, EngineError::FileNotFound(path) if *path == dir.path().join("nope.txt")),
        "{err:?}"
    );
    assert!(err.to_string().contains("nope.txt"));
}

#[test]
fn bad_multipart_content_type_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "A").unwrap();
    let server = MockServer::start();
    let err = send_in(
        dir.path(),
        &server,
        "  type: multipart-form\n  data:\n    - name: doc\n      type: file\n      value: a.txt\n      contentType: not-a-mime\n",
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::Request(_)), "{err:?}");
}

#[test]
fn unsupported_body_sends_no_body() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header_missing("content-type").body("");
        then.status(200);
    });
    send_in(here(), &server, "  type: new\n  data: SELECT\n").unwrap();
    mock.assert();
}

#[test]
fn sparql_body() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header("content-type", "application/sparql-query")
            .body("SELECT \"x\"");
        then.status(200);
    });
    send_in(here(), &server, "  type: sparql\n  data: SELECT \"x\"\n").unwrap();
    mock.assert();
}

#[test]
fn file_body() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.bin"), [0, 159, 146, 150]).unwrap();
    let own = "headers:\n  - {name: Content-Type, value: a/b}\n";
    let file = |kind: &str, selected: bool| {
        format!(
            "  type: file\n  data:\n    - {{filePath: no.bin, contentType: x/y, selected: false}}\n    - {{filePath: a.bin, contentType: '{kind}', selected: {selected}}}\n"
        )
    };
    for (headers, body, content_type, size) in [
        ("", file("image/png", true), "image/png", "4"),
        (own, file("image/png", true), "image/png", "4"),
        (own, file("", true), "a/b", "4"),
        ("", file("", true), "application/octet-stream", "4"),
        (
            "",
            file("image/png", false),
            "application/octet-stream",
            "0",
        ),
        ("", "  type: file\n".into(), "application/octet-stream", "0"),
    ] {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.header("content-type", content_type)
                .header_count("content-type", ".*", 1)
                .header("content-length", size);
            then.status(200);
        });
        send_with_headers(dir.path(), &server, headers, &body).unwrap();
        mock.assert();
    }
}

#[test]
fn missing_body_file_is_an_error() {
    let server = MockServer::start();
    let error = send_in(
        here(),
        &server,
        "  type: file\n  data:\n    - {filePath: missing.bin, contentType: a/b, selected: true}\n",
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "The file was not found: ./missing.bin");
}

#[test]
fn graphql_body() {
    let own = "headers:\n  - {name: Content-Type, value: application/graphql+json}\n";
    for (headers, body, content_type, sent) in [
        (
            "",
            "query: \"{ a(x: \\\"1\\\") }\", variables: '{\"n\": 1.0} // c'",
            "application/json",
            r#"{"query":"{ a(x: \"1\") }","variables":{"n": 1.0} }"#,
        ),
        (
            own,
            "query: a",
            "application/graphql+json",
            r#"{"query":"a","variables":{}}"#,
        ),
        (
            "",
            "variables: ' '",
            "application/json",
            r#"{"query":"","variables":{}}"#,
        ),
    ] {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.header("content-type", content_type).body(sent);
            then.status(200);
        });
        let body = format!("  {{type: graphql, {body}}}\n");
        send_with_headers(here(), &server, headers, &body).unwrap();
        mock.assert();
    }
    let server = MockServer::start();
    let error = send_in(here(), &server, "  {type: graphql, variables: '{ x'}\n").unwrap_err();
    let text = error.to_string();
    assert!(
        text.starts_with("The GraphQL variables are not valid JSON:"),
        "{text}"
    );
}

#[test]
fn graphql_text_gets_the_variables() {
    let body = "{type: graphql, query: '{ a(id: {{id}}) }', variables: '{\"t\": \"{{$randomLoremParagraphs}}\"}'}";
    let http: HttpDetails = serde_saphyr::from_str(&format!("body: {body}")).unwrap();
    let variables = [("id".to_string(), "7".to_string())].into();
    let value = serde_json::to_value(engine::interpolate(&http, &variables).body).unwrap();
    assert_eq!(value["query"], "{ a(id: 7) }");
    let text = value["variables"].as_str().unwrap();
    assert!(
        serde_json::from_str::<serde_json::Value>(text).is_ok(),
        "{text}"
    );
}

#[test]
fn a_multipart_body_has_one_content_type() {
    for (own, expected) in [
        (
            "multipart/form-data",
            "^multipart/form-data; boundary=[^;]+$",
        ),
        ("multipart/mixed", "^multipart/mixed; boundary=[^;]+$"),
        (
            "multipart/mixed; charset=utf-8; boundary=\\\"old\\\"",
            "^multipart/mixed; charset=utf-8; boundary=[^;o]+$",
        ),
        ("application/json", "^multipart/form-data; boundary=[^;]+$"),
    ] {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.header_matches("content-type", expected)
                .header_count("content-type", ".*", 1)
                .body_includes("name=\"a\"");
            then.status(200);
        });
        send_with_headers(
            here(),
            &server,
            &format!("headers:\n  - name: Content-Type\n    value: \"{own}\"\n"),
            "  type: multipart-form\n  data:\n    - {name: a, type: text, value: b}\n",
        )
        .unwrap();
        mock.assert();
    }
}

#[test]
fn a_multipart_body_with_a_form_type_is_a_form() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header("content-type", "application/x-www-form-urlencoded")
            .header_count("content-type", ".*", 1)
            .body("a=b+c");
        then.status(200);
    });
    send_with_headers(
        here(),
        &server,
        "headers:\n  - name: Content-Type\n    value: application/x-www-form-urlencoded\n",
        "  type: multipart-form\n  data:\n    - {name: a, type: text, value: b c}\n",
    )
    .unwrap();
    mock.assert();
}

#[test]
fn multipart_names_can_have_any_text() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("é\"1.txt"), "AAA").unwrap();
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.body_includes("name=\"prénom\"\r\n")
            .body_includes("name=\"a%22b%0D%0Ac\"; filename=\"é%221.txt\"");
        then.status(200);
    });
    send_in(
        dir.path(),
        &server,
        "  type: multipart-form\n  data:\n    - {name: prénom, type: text, value: x}\n    - {name: \"a\\\"b\\r\\nc\", type: file, value: 'é\"1.txt'}\n",
    )
    .unwrap();
    mock.assert();
}
