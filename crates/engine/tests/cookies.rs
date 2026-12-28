use std::path::Path;

use collection::HttpDetails;
use engine::{Cookies, Options, send};
use httpmock::prelude::*;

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
