use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use collection::{Auth, AuthField, HttpDetails, OAuth2};
use engine::{
    Authorization, EngineError, Options, TokenState, clear_token, code_challenge, get_token, send,
    start_authorization, token_state,
};
use httpmock::prelude::*;

const WAIT: Duration = Duration::from_secs(5);

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn http(client: &str, port: u16, base: &str, extra: &str) -> HttpDetails {
    serde_saphyr::from_str(&format!(
        "url: {base}/me\nauth:\n  type: oauth2\n  flow: authorization_code\n  authorizationUrl: https://auth.test/authorize?tenant=1\n  accessTokenUrl: {base}/token\n  callbackUrl: http://localhost:{port}/callback\n  scope: read write\n  credentials:\n    clientId: {client}\n{extra}"
    ))
    .unwrap()
}

fn config(http: &HttpDetails) -> OAuth2 {
    match &http.auth {
        Some(AuthField::Known(Auth::Oauth2(config))) => (**config).clone(),
        other => panic!("{other:?}"),
    }
}

fn parameter(authorization: &Authorization, name: &str) -> Option<String> {
    let (_, query) = authorization.url.split_once('?').unwrap();
    query
        .split('&')
        .filter_map(|p| p.split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_string())
}

fn visit(port: u16, target: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(stream, "GET {target} HTTP/1.1\r\nhost: localhost\r\n\r\n").unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    text
}

fn implicit(client: &str, port: u16, base: &str) -> HttpDetails {
    serde_saphyr::from_str(&format!(
        "url: {base}/me\nauth:\n  type: oauth2\n  flow: implicit\n  authorizationUrl: https://auth.test/authorize\n  callbackUrl: http://localhost:{port}/callback\n  scope: read\n  state: fixed\n  credentials:\n    clientId: {client}\n"
    ))
    .unwrap()
}

fn finish(
    authorization: Authorization,
    config: &OAuth2,
    wait: Duration,
    browser: impl FnOnce() + Send + 'static,
) -> Result<(), EngineError> {
    let browser = thread::spawn(browser);
    let result = authorization.finish(
        config,
        Path::new("."),
        &Options::default(),
        &AtomicBool::new(false),
        wait,
    );
    browser.join().unwrap();
    result
}

#[test]
fn pkce_challenge() {
    assert_eq!(
        code_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn authorization_url() {
    let port = free_port();
    let first = start_authorization(&config(&http("a b", port, "http://x", ""))).unwrap();
    assert!(
        first.url.starts_with(&format!(
            "https://auth.test/authorize?tenant=1&response_type=code&client_id=a+b&redirect_uri=http%3A%2F%2Flocalhost%3A{port}%2Fcallback&scope=read+write&state="
        )),
        "{}",
        first.url
    );
    assert_eq!(
        parameter(&first, "code_challenge_method").as_deref(),
        Some("S256")
    );
    assert_eq!(parameter(&first, "code_challenge").unwrap().len(), 43);
    let state = parameter(&first, "state").unwrap();
    assert!(state.len() >= 22);
    drop(first);
    let second = start_authorization(&config(&http("a b", port, "http://x", ""))).unwrap();
    assert_ne!(parameter(&second, "state").unwrap(), state);
    drop(second);

    let plain = "  state: fixed\n  pkce: { method: plain }\n";
    let plain = start_authorization(&config(&http("a", port, "http://x", plain))).unwrap();
    assert_eq!(parameter(&plain, "state").as_deref(), Some("fixed"));
    assert_eq!(
        parameter(&plain, "code_challenge_method").as_deref(),
        Some("plain")
    );
    drop(plain);
    let off = "  pkce: { disabled: true }\n";
    let off = start_authorization(&config(&http("a", port, "http://x", off))).unwrap();
    assert_eq!(parameter(&off, "code_challenge"), None);
}

#[test]
fn settings_that_cannot_work() {
    let error = |change: &dyn Fn(&mut OAuth2)| {
        let mut config = config(&http("a", free_port(), "http://x", ""));
        change(&mut config);
        start_authorization(&config).err().unwrap().to_string()
    };
    for url in ["", "file:///etc/passwd", "app://x", "{{url}}"] {
        assert_eq!(
            error(&|c| c.authorization_url = Some(url.into())),
            "OAuth 2: The authorization URL must be an http or https address."
        );
    }
    for url in [
        "",
        "https://oauth.usebruno.com/callback",
        "https://localhost:9876/callback",
        "http://localhost/callback",
        "http://example.com:9876/callback",
    ] {
        assert_eq!(
            error(&|c| c.callback_url = Some(url.into())),
            "OAuth 2: Tern needs a local callback URL with a port, for example http://localhost:9876/callback. Register the same URL with the provider."
        );
    }
    assert!(
        error(&|c| c.pkce = serde_json::from_str(r#"{"method":"S512"}"#).unwrap()).contains("S512")
    );
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let message = error(&|c| c.callback_url = Some(format!("http://127.0.0.1:{port}/")));
    assert!(message.starts_with(&format!("OAuth 2: Could not listen on port {port}")));
}

#[test]
fn callback() {
    let server = MockServer::start();
    let token = server.mock(|when, then| {
        when.path("/token")
            .header_missing("authorization")
            .form_urlencoded_tuple("grant_type", "authorization_code")
            .form_urlencoded_tuple("code", "c+1")
            .form_urlencoded_tuple("client_id", "public")
            .form_urlencoded_tuple_exists("code_verifier")
            .form_urlencoded_tuple_missing("client_secret")
            .form_urlencoded_tuple_missing("scope");
        then.status(200)
            .body(r#"{"access_token":"t","expires_in":3600}"#);
    });
    server.mock(|when, then| {
        when.path("/me").header("authorization", "Bearer t");
        then.status(200);
    });
    let port = free_port();
    let request = http("public", port, &server.base_url(), "");
    let config = config(&request);
    let authorization = start_authorization(&config).unwrap();
    let state = parameter(&authorization, "state").unwrap();
    finish(authorization, &config, WAIT, move || {
        drop(TcpStream::connect(("127.0.0.1", port)).unwrap());
        assert!(visit(port, "/favicon.ico").starts_with("HTTP/1.1 404"));
        let page = visit(port, &format!("/callback?code=c%2B1&state={state}"));
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        assert!(page.contains("Go back to Tern"), "{page}");
    })
    .unwrap();
    token.assert_calls(1);
    assert_eq!(token_state(&config), TokenState::Valid);
    let response = send(&request, Path::new("."), &Options::default()).unwrap();
    assert_eq!(response.status, 200);
    clear_token(&config);
}

#[test]
fn confidential_client_uses_its_secret() {
    let server = MockServer::start();
    let token = server.mock(|when, then| {
        when.path("/token")
            .header("authorization", "Basic aWQ6cw==")
            .form_urlencoded_tuple_missing("code_verifier");
        then.status(200).body(r#"{"access_token":"t"}"#);
    });
    let port = free_port();
    let mut config = config(&http(
        "id",
        port,
        &server.base_url(),
        "  state: fixed\n  pkce: { disabled: true }\n",
    ));
    config.credentials.as_mut().unwrap().client_secret = Some("s".into());
    let authorization = start_authorization(&config).unwrap();
    finish(authorization, &config, WAIT, move || {
        visit(port, "/callback?state=fixed&code=c");
    })
    .unwrap();
    token.assert_calls(1);
}

#[test]
fn callback_errors() {
    for (query, message) in [
        (
            "code=c&state=other",
            "OAuth 2: The callback has the wrong state. Tern did not use it.",
        ),
        (
            "code=c",
            "OAuth 2: The callback has the wrong state. Tern did not use it.",
        ),
        (
            "error=access_denied&error_description=The+user+said+%3Cno%3E&state=fixed",
            "OAuth 2: The provider refused the request: access_denied. The user said <no>",
        ),
        (
            "error=access_denied&state=fixed",
            "OAuth 2: The provider refused the request: access_denied",
        ),
        ("state=fixed", "OAuth 2: The callback has no code."),
    ] {
        let port = free_port();
        let config = config(&http("bad", port, "http://127.0.0.1:1", "  state: fixed\n"));
        let authorization = start_authorization(&config).unwrap();
        let result = finish(authorization, &config, WAIT, move || {
            let page = visit(port, &format!("/callback?{query}"));
            assert!(!page.contains("<no>"), "{page}");
        });
        assert_eq!(result.unwrap_err().to_string(), message);
        assert_eq!(token_state(&config), TokenState::Missing);
    }
}

#[test]
fn the_wait_ends() {
    let port = free_port();
    let config = config(&http("wait", port, "http://127.0.0.1:1", ""));
    let authorization = start_authorization(&config).unwrap();
    let result = finish(authorization, &config, Duration::from_millis(100), || {});
    assert_eq!(
        result.unwrap_err().to_string(),
        "OAuth 2: No callback came from the browser in time."
    );

    let authorization = start_authorization(&config).unwrap();
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let result = thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(100));
            cancel.store(true, Ordering::Relaxed);
        });
        authorization.finish(&config, Path::new("."), &Options::default(), &cancel, WAIT)
    });
    assert!(start.elapsed() < WAIT);
    assert_eq!(
        result.unwrap_err().to_string(),
        "OAuth 2: You stopped the sign-in."
    );
    assert!(TcpListener::bind(("127.0.0.1", port)).is_ok());
}

#[test]
fn send_does_not_open_a_browser() {
    let request = http("no-token", free_port(), "http://127.0.0.1:1", "");
    let message = "OAuth 2: There is no token, and this flow needs a browser. Select Get token in the Auth tab.";
    let options = Options::default();
    let error = send(&request, Path::new("."), &options).unwrap_err();
    assert_eq!(error.to_string(), message);
    let error = get_token(&config(&request), Path::new("."), &options).unwrap_err();
    assert_eq!(error.to_string(), message);
}

#[test]
fn implicit_flow() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.path("/me").header("authorization", "Bearer a+b");
        then.status(200);
    });
    let port = free_port();
    let request = implicit("implicit", port, &server.base_url());
    let config = config(&request);
    let authorization = start_authorization(&config).unwrap();
    assert_eq!(
        authorization.url,
        format!(
            "https://auth.test/authorize?response_type=token&client_id=implicit&redirect_uri=http%3A%2F%2Flocalhost%3A{port}%2Fcallback&scope=read&state=fixed"
        )
    );
    finish(authorization, &config, WAIT, move || {
        let page = visit(port, "/callback");
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        assert!(page.contains("?fragment&"), "{page}");
        let page = visit(
            port,
            "/callback?fragment&access_token=a%2Bb&token_type=Bearer&expires_in=3600&state=fixed",
        );
        assert!(page.contains("Go back to Tern"), "{page}");
        assert!(!page.contains("a%2Bb") && !page.contains("a+b"), "{page}");
    })
    .unwrap();
    assert_eq!(token_state(&config), TokenState::Valid);
    let response = send(&request, Path::new("."), &Options::default()).unwrap();
    assert_eq!(response.status, 200);
    let mut other = config.clone();
    other.authorization_url = Some("https://other.test/authorize".into());
    assert_eq!(token_state(&other), TokenState::Missing);
    clear_token(&config);
}

#[test]
fn implicit_flow_expires_and_fails() {
    for (query, message) in [
        (
            "fragment&access_token=t&state=other",
            "OAuth 2: The callback has the wrong state. Tern did not use it.",
        ),
        (
            "fragment&",
            "OAuth 2: The callback has the wrong state. Tern did not use it.",
        ),
        (
            "error=access_denied&state=fixed",
            "OAuth 2: The provider refused the request: access_denied",
        ),
        (
            "fragment&state=fixed",
            "OAuth 2: The callback has no access_token.",
        ),
    ] {
        let port = free_port();
        let config = config(&implicit("implicit-bad", port, "http://127.0.0.1:1"));
        let authorization = start_authorization(&config).unwrap();
        let result = finish(authorization, &config, WAIT, move || {
            visit(port, &format!("/callback?{query}"));
        });
        assert_eq!(result.unwrap_err().to_string(), message);
        assert_eq!(token_state(&config), TokenState::Missing);
    }

    let port = free_port();
    let request = implicit("implicit-old", port, "http://127.0.0.1:1");
    let config = config(&request);
    let authorization = start_authorization(&config).unwrap();
    finish(authorization, &config, WAIT, move || {
        visit(
            port,
            "/callback?fragment&access_token=t&expires_in=0&state=fixed",
        );
    })
    .unwrap();
    assert_eq!(token_state(&config), TokenState::Expired);
    let error = send(&request, Path::new("."), &Options::default()).unwrap_err();
    assert!(error.to_string().contains("needs a browser"), "{error}");
    clear_token(&config);
}
