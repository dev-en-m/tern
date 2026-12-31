use std::path::Path;

use collection::HttpDetails;
use engine::{Cookies, Options, send};
use httpmock::prelude::*;
use serde_json::json;

fn options(cookies: &Cookies) -> Options {
    Options {
        cookies: Some(cookies.clone()),
        ..Default::default()
    }
}

fn get(url: &str, header: &str, options: &Options) -> String {
    let headers = match header {
        "" => String::new(),
        value => format!("headers:\n  - {{name: cookie, value: \"{value}\"}}\n"),
    };
    let http: HttpDetails = serde_saphyr::from_str(&format!("url: \"{url}\"\n{headers}")).unwrap();
    let response = send(&http, Path::new("."), options).unwrap();
    String::from_utf8(response.body).unwrap()
}

fn server() -> MockServer {
    let server = MockServer::start();
    for (path, cookie) in [
        ("/set", "a=1; Path=/"),
        ("/deep/set", "b=2"),
        ("/old", "a=1; Path=/; Max-Age=0"),
        ("/secure", "s=3; Path=/; Secure; HttpOnly"),
        ("/year", "y=1; Path=/; Max-Age=31536000"),
    ] {
        server.mock(|when, then| {
            when.path(path);
            then.status(500).header("set-cookie", cookie);
        });
    }
    server.mock(|when, then| {
        when.path("/start");
        then.status(302)
            .header("set-cookie", "r=4; Path=/")
            .header("location", "/show");
    });
    server.mock(|when, then| {
        when.path_includes("show");
        then.respond_with(|request: &httpmock::HttpMockRequest| {
            let headers = request.headers_vec();
            let values: Vec<&str> = headers
                .iter()
                .filter(|(name, _)| name.eq_ignore_ascii_case("cookie"))
                .map(|(_, value)| value.as_str())
                .collect();
            httpmock::HttpMockResponse::builder()
                .status(200)
                .body(values.join("|"))
                .build()
        });
    });
    server
}

#[test]
fn cookies_are_sent_back() {
    let server = server();
    let cookies = Cookies::default();
    let on = options(&cookies);
    get(&server.url("/set"), "", &on);
    get(&server.url("/deep/set"), "", &on);
    assert_eq!(get(&server.url("/show"), "", &on), "a=1");
    assert_eq!(get(&server.url("/deep/show"), "", &on), "b=2; a=1");
    assert_eq!(get(&server.url("/show"), "", &Options::default()), "");
    let other = format!("http://localhost:{}/show", server.port());
    assert_eq!(get(&other, "", &on), "");
    get(&server.url("/old"), "", &on);
    assert_eq!(get(&server.url("/show"), "", &on), "");
    assert_eq!(get(&server.url("/start"), "", &on), "r=4");
}

#[test]
fn a_cookie_header_is_merged() {
    let server = server();
    let cookies = Cookies::default();
    let on = options(&cookies);
    assert_eq!(get(&server.url("/show"), "a=own; c=3", &on), "a=own; c=3");
    get(&server.url("/set"), "", &on);
    assert_eq!(get(&server.url("/show"), "a=own; c=3", &on), "a=1; c=3");
    assert_eq!(get(&server.url("/show"), "c=3;; x", &on), "c=3; a=1");
}

#[test]
fn stored_cookies_are_listed_and_deleted() {
    let server = server();
    let cookies = Cookies::default();
    let on = options(&cookies);
    for path in ["/set", "/deep/set", "/secure"] {
        get(&server.url(path), "", &on);
    }
    let rows = cookies.rows();
    let names: Vec<_> = rows
        .iter()
        .map(|r| (r.name.as_str(), r.value.as_str(), r.path.as_str()))
        .collect();
    assert_eq!(
        names,
        [("a", "1", "/"), ("b", "2", "/deep"), ("s", "3", "/")]
    );
    assert_eq!(rows[0].domain, "127.0.0.1");
    assert_eq!(rows[0].expires, "Session");
    assert!(rows[2].secure && rows[2].http_only);
    cookies.delete(&rows[0]);
    assert_eq!(cookies.rows(), rows[1..]);
    get(&server.url("/year"), "", &on);
    assert!(cookies.rows()[2].expires.ends_with(" UTC"));
    cookies.clear();
    assert!(cookies.rows().is_empty());
}

#[test]
fn scripts_change_cookies() {
    let cookies = Cookies::default();
    let call = |name: &str, input: serde_json::Value| cookies.from_script(name, &input);
    let names = |url: &str| -> Vec<String> {
        let found = call("cookies.get", json!({ "url": url })).unwrap();
        let found = found.as_array().unwrap().iter();
        found
            .map(|c| {
                format!(
                    "{}={}",
                    c["key"].as_str().unwrap(),
                    c["value"].as_str().unwrap()
                )
            })
            .collect()
    };
    let set = json!({"url": "api.example.com/a/b", "cookies": [
        {"key": "a", "value": "1"},
        {"key": "a", "value": "2", "path": "/"},
        {"key": "a", "value": "3", "path": "/a/b"},
        {"key": "__Host-h", "value": "4", "path": "/"},
        {"key": "wide", "value": "5", "domain": "example.com", "path": "/", "expires": 1900000000000i64},
        {"key": "wrong", "value": "6", "domain": "other.com"},
        {"key": "old", "value": "7", "maxAge": -1},
        {"key": "safe", "value": "8", "path": "/", "secure": true, "httpOnly": true},
    ]});
    call("cookies.set", set).unwrap();
    let all = ["a=3", "a=1", "a=2", "__Host-h=4", "wide=5"];
    assert_eq!(names("http://api.example.com/a/b"), all);
    assert_eq!(names("http://www.example.com"), ["wide=5"]);
    assert_eq!(names("http://sub.api.example.com"), ["a=2", "wide=5"]);
    let safe = call("cookies.get", json!({"url": "https://api.example.com"})).unwrap();
    let safe = safe.as_array().unwrap();
    let safe = safe.iter().find(|c| c["key"] == "safe").unwrap();
    let expected = json!({"key": "safe", "value": "8", "domain": "api.example.com", "path": "/", "secure": true, "httpOnly": true, "expires": null});
    assert_eq!(*safe, expected);
    let wide = call("cookies.get", json!({"url": "http://example.com"})).unwrap();
    assert_eq!(wide[0]["expires"], 1900000000000i64);
    let url = "http://api.example.com/a/b";
    call("cookies.delete", json!({"url": url, "name": "a"})).unwrap();
    assert_eq!(names(url), ["a=1", "a=2", "__Host-h=4", "wide=5"]);
    call("cookies.delete", json!({ "url": url })).unwrap();
    assert!(names(url).is_empty());
    call("cookies.clear", json!({})).unwrap();
    assert!(names("https://api.example.com").is_empty());
    call(
        "cookies.set",
        json!({"url": "http://127.0.0.1", "cookies": [{"key": "ip"}]}),
    )
    .unwrap();
    assert_eq!(names("http://127.0.0.1/x"), ["ip="]);
    let error = call("cookies.get", json!({"url": "http://"})).unwrap_err();
    assert!(error.starts_with("The URL is not valid"), "{error}");
}
