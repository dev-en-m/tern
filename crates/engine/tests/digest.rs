use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use collection::{HttpDetails, from_curl};
use engine::{Options, Response, send, to_curl};
use httpmock::Mock;
use httpmock::prelude::*;

const CHALLENGE: &str = "Digest realm=\"r\", nonce=\"n\", qop=\"auth\"";
const LOGIN: &str = "{type: digest, username: u, password: p}";

fn request(text: &str) -> HttpDetails {
    serde_saphyr::from_str(text).unwrap()
}

fn run(text: &str) -> Response {
    let options = Options {
        variables: [("word".to_string(), "secret".to_string())].into(),
        ..Options::default()
    };
    send(&request(text), Path::new("."), &options).unwrap()
}

fn asks<'a>(server: &'a MockServer, path: &str, challenge: &str) -> Mock<'a> {
    server.mock(|when, then| {
        when.path(path).header_missing("authorization");
        then.status(401).header("www-authenticate", challenge);
    })
}

fn accepts<'a>(server: &'a MockServer, uri: &str) -> Mock<'a> {
    let path = uri.split('?').next().unwrap().to_string();
    let value = format!(
        "^Digest username=\"u\", realm=\"r\", nonce=\"n\", uri=\"{}\", response=\"[0-9a-f]{{32}}\", algorithm=MD5, qop=auth, nc=00000001, cnonce=\"[^\"]+\"$",
        uri.replace('?', "\\?")
    );
    server.mock(move |when, then| {
        when.path(path)
            .header_matches("authorization", value.as_str())
            .header_count("authorization", ".*", 1);
        then.status(200);
    })
}

#[test]
fn digest_sends_the_request_again() {
    let server = MockServer::start();
    let body = "x=1&z=2";
    let first = server.mock(|when, then| {
        when.path("/a").body(body).header_missing("authorization");
        then.status(401)
            .header("www-authenticate", "Basic realm=\"r\"")
            .header("www-authenticate", CHALLENGE);
    });
    let second = accepts(&server, "/a?q=1");
    let url = server.url("/a?q=1");
    let text = format!(
        "method: POST\nurl: {url}\nauth: {LOGIN}\nbody:\n  type: form-urlencoded\n  data: [{{name: x, value: '1'}}, {{name: z, value: '2'}}]\n"
    );
    let response = run(&text);
    assert_eq!(response.status, 200, "{response:?}");
    first.assert();
    second.assert();
}

#[test]
fn digest_shows_a_response_that_it_cannot_answer() {
    let server = MockServer::start();
    asks(&server, "/a", CHALLENGE);
    asks(&server, "/other", "Digest realm=r, nonce=n, algorithm=NEW");
    let wrong = server.mock(|when, then| {
        when.path("/a").header_exists("authorization");
        then.status(401).header("www-authenticate", CHALLENGE);
    });
    let status = |path: &str, auth: &str, more: &str| {
        run(&format!("url: {}\nauth: {auth}\n{more}", server.url(path))).status
    };
    assert_eq!(status("/other", LOGIN, ""), 401);
    assert_eq!(status("/a", "{type: digest, password: p}", ""), 401);
    wrong.assert_calls(0);
    assert_eq!(status("/a", LOGIN, ""), 401);
    wrong.assert_calls(1);
    let own = "headers: [{name: Authorization, value: own}]\n";
    assert_eq!(status("/a", LOGIN, own), 401);
    wrong.assert_calls(2);
}

#[test]
fn digest_after_a_redirect() {
    let server = MockServer::start();
    let other = MockServer::start();
    for (path, target) in [("/near", server.url("/b")), ("/far", other.url("/b"))] {
        server.mock(|when, then| {
            when.path(path);
            then.status(302).header("location", target);
        });
    }
    asks(&server, "/b", CHALLENGE);
    let near = accepts(&server, "/b");
    asks(&other, "/b", CHALLENGE);
    let far = accepts(&other, "/b");
    let status = |method: &str, path: &str| {
        let url = server.url(path);
        run(&format!("method: {method}\nurl: {url}\nauth: {LOGIN}\n")).status
    };
    assert_eq!(status("GET", "/near"), 200);
    assert_eq!(status("POST", "/near"), 401);
    assert_eq!(status("GET", "/far"), 401);
    near.assert_calls(1);
    far.assert_calls(0);
}

#[test]
fn digest_in_a_curl_command() {
    let server = MockServer::start();
    asks(&server, "/a", CHALLENGE);
    let accepted = server.mock(|when, then| {
        when.path("/a")
            .header_matches("authorization", "^Digest .*username=\"u\"");
        then.status(200);
    });
    let original = request(&format!(
        "method: GET\nurl: {}\nauth: {LOGIN}\n",
        server.url("/a")
    ));
    let options = Options::default();
    let copy = |http: &HttpDetails| {
        to_curl(http, Path::new("."), &options, &BTreeSet::new())
            .unwrap()
            .0
    };
    let text = copy(&original);
    assert!(text.contains("--digest") && text.contains("--user u:p"));
    let (imported, ignored) = from_curl(&text).unwrap();
    assert!(ignored.is_empty(), "{ignored:?}");
    assert_eq!(imported.auth, original.auth);
    let line = format!("{text} --silent --max-time 10 --output /dev/null");
    let status = Command::new("sh").args(["-c", &line]).status().unwrap();
    assert!(status.success(), "{text}");
    accepted.assert();
    let (imported, _) = from_curl("curl --digest http://x").unwrap();
    assert_eq!(imported.auth, None);
    let wsse = copy(&request("url: http://x\nauth: {type: wsse, username: u}"));
    assert!(!wsse.to_lowercase().contains("wsse"), "{wsse}");
}

#[test]
fn wsse_header() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header_count("x-wsse", ".*", 1).is_true(|request| {
            let headers = request.headers();
            let text = headers["x-wsse"].to_str().unwrap();
            let part = |name: &str| {
                let start = text.find(&format!("{name}=\"")).unwrap() + name.len() + 2;
                text[start..].split('"').next().unwrap().to_string()
            };
            let secret = format!("{}{}secret", part("Nonce"), part("Created"));
            let hash = aws_lc_rs::digest::digest(
                &aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY,
                secret.as_bytes(),
            );
            let hex: String = hash.as_ref().iter().map(|b| format!("{b:02x}")).collect();
            text.starts_with("UsernameToken Username=\"u\", PasswordDigest=")
                && part("Nonce").len() == 32
                && part("Created").ends_with('Z')
                && part("PasswordDigest") == STANDARD.encode(hex)
        });
        then.status(200);
    });
    let url = server.base_url();
    let own = "headers: [{name: x-wsse, value: own}]";
    run(&format!(
        "url: {url}\n{own}\nauth: {{type: wsse, username: u, password: '{{{{word}}}}'}}\n"
    ));
    mock.assert();
}
