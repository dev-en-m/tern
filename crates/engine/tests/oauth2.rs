use std::path::Path;
use std::time::Duration;

use collection::{Auth, AuthField, HttpDetails, OAuth2};
use engine::{EngineError, Options, TokenState, clear_token, get_token, send, token_state};
use httpmock::prelude::*;

const TIMEOUT: Duration = Duration::from_secs(5);

fn details(yaml: &str) -> HttpDetails {
    serde_saphyr::from_str(yaml).unwrap()
}

fn config(http: &HttpDetails) -> OAuth2 {
    match &http.auth {
        Some(AuthField::Known(Auth::Oauth2(config))) => (**config).clone(),
        other => panic!("{other:?}"),
    }
}

fn options(variables: &[(&str, &str)]) -> Options {
    Options {
        timeout: TIMEOUT,
        variables: variables
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        ..Options::default()
    }
}

fn send_http(http: &HttpDetails) -> Result<engine::Response, EngineError> {
    send(http, Path::new("."), &options(&[]))
}

#[test]
fn client_credentials_token_goes_in_the_header() {
    let server = MockServer::start();
    let token = server.mock(|when, then| {
        when.method(POST)
            .path("/token")
            .header("accept", "application/json")
            .header("authorization", "Basic aWQ6c2VjcmV0")
            .body_includes("grant_type=client_credentials")
            .body_includes("scope=read");
        then.status(200)
            .header("content-type", "application/json")
            .body(r#"{"access_token":"abc","token_type":"Bearer","expires_in":3600}"#);
    });
    let me = server.mock(|when, then| {
        when.path("/me").header("authorization", "Bearer abc");
        then.status(200);
    });
    let http = details(
        "url: \"{{base}}/me\"\nauth:\n  type: oauth2\n  flow: client_credentials\n  accessTokenUrl: \"{{base}}/token\"\n  credentials:\n    clientId: id\n    clientSecret: \"{{secret}}\"\n  scope: read\n",
    );
    let vars = [
        ("base", server.base_url()),
        ("secret", "secret".to_string()),
    ];
    let vars: Vec<(&str, &str)> = vars.iter().map(|(k, v)| (*k, v.as_str())).collect();
    for _ in 0..2 {
        send(&http, Path::new("."), &options(&vars)).unwrap();
    }
    token.assert_calls(1);
    me.assert_calls(2);
    let resolved = config(&engine::interpolate(&http, &options(&vars).variables));
    assert_eq!(token_state(&resolved), TokenState::Valid);
    clear_token(&resolved);
    assert_eq!(token_state(&resolved), TokenState::Missing);
}

#[test]
fn password_flow_sends_body_credentials_and_a_query_token() {
    let server = MockServer::start();
    let token = server.mock(|when, then| {
        when.method(POST)
            .path("/token")
            .header_missing("authorization")
            .body_includes("grant_type=password")
            .body_includes("username=ada")
            .body_includes("password=pw")
            .body_includes("client_id=id")
            .body_includes("client_secret=secret");
        then.status(200).body(r#"{"access_token":"xyz"}"#);
    });
    let me = server.mock(|when, then| {
        when.path("/me")
            .query_param("token", "xyz")
            .header_missing("authorization");
        then.status(200);
    });
    let http = details(&format!(
        "url: {0}/me\nauth:\n  type: oauth2\n  flow: resource_owner_password_credentials\n  accessTokenUrl: {0}/token\n  credentials:\n    clientId: id\n    clientSecret: secret\n    placement: body\n  resourceOwner:\n    username: ada\n    password: pw\n  tokenConfig:\n    placement:\n      query: token\n",
        server.base_url()
    ));
    send_http(&http).unwrap();
    token.assert();
    me.assert();
}

#[test]
fn expired_token_is_refreshed() {
    let server = MockServer::start();
    let token = server.mock(|when, then| {
        when.path("/token");
        then.status(200)
            .body(r#"{"access_token":"a1","refresh_token":"r1","expires_in":0}"#);
    });
    let refresh = server.mock(|when, then| {
        when.path("/refresh")
            .body_includes("grant_type=refresh_token")
            .body_includes("refresh_token=r1");
        then.status(200)
            .body(r#"{"access_token":"a2","expires_in":3600}"#);
    });
    let first = server.mock(|when, then| {
        when.path("/me").header("authorization", "Token a1");
        then.status(200);
    });
    let second = server.mock(|when, then| {
        when.path("/me").header("authorization", "Token a2");
        then.status(200);
    });
    let http = details(&format!(
        "url: {0}/me\nauth:\n  type: oauth2\n  flow: client_credentials\n  accessTokenUrl: {0}/token\n  refreshTokenUrl: {0}/refresh\n  credentials:\n    clientId: refresh\n  tokenConfig:\n    placement:\n      header: Token\n",
        server.base_url()
    ));
    send_http(&http).unwrap();
    assert_eq!(token_state(&config(&http)), TokenState::Expired);
    send_http(&http).unwrap();
    token.assert_calls(1);
    refresh.assert_calls(1);
    first.assert_calls(1);
    second.assert_calls(1);
}

#[test]
fn expired_token_without_auto_refresh_is_fetched_again() {
    let server = MockServer::start();
    let token = server.mock(|when, then| {
        when.path("/token");
        then.status(200)
            .body(r#"{"access_token":"a1","refresh_token":"r1","expires_in":0}"#);
    });
    let me = server.mock(|when, then| {
        when.path("/me").header("authorization", "a1");
        then.status(200);
    });
    let http = details(&format!(
        "url: {0}/me\nauth:\n  type: oauth2\n  flow: client_credentials\n  accessTokenUrl: {0}/token\n  credentials:\n    clientId: no-auto-refresh\n  tokenConfig:\n    placement:\n      header: \"\"\n  settings:\n    autoRefreshToken: false\n",
        server.base_url()
    ));
    send_http(&http).unwrap();
    send_http(&http).unwrap();
    token.assert_calls(2);
    me.assert_calls(2);
}

#[test]
fn without_auto_fetch_the_token_comes_from_get_token() {
    let server = MockServer::start();
    let token = server.mock(|when, then| {
        when.path("/token");
        then.status(200).body(r#"{"access_token":"t"}"#);
    });
    let me = server.mock(|when, then| {
        when.path("/me").header("authorization", "Bearer t");
        then.status(200);
    });
    let http = details(&format!(
        "url: {0}/me\nauth:\n  type: oauth2\n  flow: client_credentials\n  accessTokenUrl: {0}/token\n  credentials:\n    clientId: no-auto-fetch\n  settings:\n    autoFetchToken: false\n",
        server.base_url()
    ));
    let error = send_http(&http).unwrap_err();
    assert_eq!(
        error.to_string(),
        "OAuth 2: There is no token. Select Get token in the Auth tab."
    );
    get_token(&config(&http), Path::new("."), &options(&[])).unwrap();
    send_http(&http).unwrap();
    token.assert_calls(1);
    me.assert_calls(1);
}

#[test]
fn token_errors_are_shown() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.path("/denied");
        then.status(401).body("denied");
    });
    server.mock(|when, then| {
        when.path("/empty");
        then.status(200).body(r#"{"x":1}"#);
    });
    server.mock(|when, then| {
        when.path("/text");
        then.status(200).body("not json");
    });
    let error = |url: &str| {
        let http = details(&format!(
            "url: {0}/me\nauth:\n  type: oauth2\n  flow: client_credentials\n  accessTokenUrl: \"{url}\"\n  credentials:\n    clientId: errors\n",
            server.base_url()
        ));
        send_http(&http).unwrap_err().to_string()
    };
    assert_eq!(
        error(&server.url("/denied")),
        "OAuth 2: The token request failed with status 401: denied"
    );
    assert_eq!(
        error(&server.url("/empty")),
        "OAuth 2: The token response has no access_token."
    );
    assert_eq!(
        error(&server.url("/text")),
        "OAuth 2: The token response has no access_token."
    );
    assert_eq!(error(""), "OAuth 2: The access token URL is empty.");
    assert!(error("http://127.0.0.1:1/token").starts_with("Could not connect"));
}
