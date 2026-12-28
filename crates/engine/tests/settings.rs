use std::path::Path;
use std::time::Duration;

use collection::{HttpDetails, Settings};
use engine::{EngineError, Options, Variables, send};
use httpmock::prelude::*;
use serde_json::json;

fn get(url: String, options: &Options) -> Result<engine::Response, EngineError> {
    let http: HttpDetails = serde_saphyr::from_str(&format!("url: {url}\n")).unwrap();
    send(&http, Path::new("."), options)
}

fn from(settings: serde_json::Value) -> Options {
    let settings: Settings = serde_json::from_value(settings).unwrap();
    Options::new(Variables::new(), Some(&settings))
}

#[test]
fn options_from_settings() {
    let options = from(json!({ "timeout": 2500, "followRedirects": false, "maxRedirects": 2 }));
    assert_eq!(options.timeout, Duration::from_millis(2500));
    assert!(!options.follow_redirects);
    assert_eq!(options.max_redirects, 2);
    let options = from(json!({ "timeout": 0, "followRedirects": "inherit" }));
    assert_eq!(options.timeout, Duration::from_secs(30));
    assert!(options.follow_redirects);
    assert_eq!(options.max_redirects, 5);
    let variables = Variables::from([("a".to_string(), "b".to_string())]);
    assert_eq!(Options::new(variables.clone(), None).variables, variables);
}

#[test]
fn timeout_from_settings() {
    let server = MockServer::start();
    server.mock(|_, then| {
        then.status(200).delay(Duration::from_millis(500));
    });
    let err = get(server.base_url(), &from(json!({ "timeout": 50 }))).unwrap_err();
    assert!(matches!(err, EngineError::Timeout), "{err:?}");
}

fn redirects(server: &MockServer) {
    server.mock(|when, then| {
        when.path("/a");
        then.status(302).header("location", "/b");
    });
    server.mock(|when, then| {
        when.path("/b").header_missing("referer");
        then.status(302).header("location", "/c");
    });
    server.mock(|when, then| {
        when.path("/c");
        then.status(200).body("done");
    });
}

#[test]
fn follows_redirects_by_default() {
    let server = MockServer::start();
    redirects(&server);
    let response = get(server.url("/a"), &Options::default()).unwrap();
    assert_eq!(response.body, b"done");
}

#[test]
fn no_redirect_returns_the_redirect() {
    let server = MockServer::start();
    redirects(&server);
    let response = get(server.url("/a"), &from(json!({ "followRedirects": false }))).unwrap();
    assert_eq!(response.status, 302);
}

#[test]
fn too_many_redirects_is_an_error() {
    let server = MockServer::start();
    redirects(&server);
    let err = get(server.url("/a"), &from(json!({ "maxRedirects": 1 }))).unwrap_err();
    assert!(err.to_string().contains("redirect"), "{err}");
    let response = get(server.url("/a"), &from(json!({ "maxRedirects": 0 }))).unwrap();
    assert_eq!(response.status, 302);
}
