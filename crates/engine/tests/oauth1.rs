use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use collection::HttpDetails;
use engine::{EngineError, Options, send, to_curl};
use httpmock::prelude::*;

const KEYS: &str =
    "type: oauth1, consumerKey: ck, consumerSecret: c s&, accessToken: at, accessTokenSecret: ts!";
const FIXED: &str = "timestamp: '1318622958', nonce: N0";

fn run(text: &str, dir: &Path) -> Result<u16, EngineError> {
    let http: HttpDetails = serde_saphyr::from_str(text).unwrap();
    send(&http, dir, &Options::default()).map(|response| response.status)
}

fn openssl(dir: &Path, args: &str) {
    let mut command = Command::new("/usr/bin/openssl");
    let output = command.current_dir(dir).args(args.split(' ')).output();
    assert!(output.unwrap().status.success(), "{args}");
}

#[test]
fn oauth1_makes_its_own_nonce_and_time() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header_count("authorization", ".*", 1).header_matches(
            "authorization",
            "^OAuth oauth_consumer_key=\"ck\", oauth_nonce=\"[^\"]{43}\", oauth_signature=\"[^\"]+\", oauth_signature_method=\"HMAC-SHA1\", oauth_timestamp=\"[0-9]{10}\", oauth_token=\"at\", oauth_version=\"1.0\"$",
        );
        then.status(200);
    });
    let own = "headers: [{name: authorization, value: own}]";
    let text = format!("url: {}\n{own}\nauth: {{{KEYS}}}", server.base_url());
    assert_eq!(run(&text, Path::new(".")).unwrap(), 200);
    mock.assert();
}

#[test]
fn oauth1_adds_parameters_to_the_body() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.path("/form")
            .form_urlencoded_tuple("a", "1")
            .form_urlencoded_tuple("oauth_consumer_key", "ck")
            .form_urlencoded_tuple_exists("oauth_signature");
        then.status(200);
    });
    let request = |body: &str| {
        let auth = format!("auth: {{{KEYS}, placement: body}}");
        let url = server.url("/form");
        run(
            &format!("method: POST\nurl: {url}\n{auth}\nbody: {body}"),
            Path::new("."),
        )
    };
    let form = "{type: form-urlencoded, data: [{name: a, value: '1'}]}";
    assert_eq!(request(form).unwrap(), 200);
    mock.assert();
    let error = request("{type: text, data: x}").unwrap_err().to_string();
    assert_eq!(
        error,
        "OAuth 1 can add its parameters only to a form URL-encoded body."
    );
}

#[test]
fn oauth1_signs_with_a_private_key() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header_exists("authorization");
        then.status(200);
    });
    let folder = tempfile::tempdir().unwrap();
    openssl(folder.path(), "genrsa -out key.pem 2048");
    fs::write(folder.path().join("bad.pem"), "bad").unwrap();
    let pem = fs::read_to_string(folder.path().join("key.pem")).unwrap();
    let request = |method: &str, key: &str| {
        let auth = format!("{{{KEYS}, signatureMethod: {method}{key}}}");
        run(
            &format!("url: {}\nauth: {auth}", server.base_url()),
            folder.path(),
        )
    };
    let file = ", privateKey: {type: file, value: key.pem}";
    let text = format!(
        ", privateKey: {{type: text, value: '{}'}}",
        pem.trim().replace('\n', "\\n")
    );
    for method in ["RSA-SHA1", "RSA-SHA256", "RSA-SHA512"] {
        assert_eq!(request(method, file).unwrap(), 200);
        assert_eq!(request(method, &text).unwrap(), 200);
    }
    mock.assert_calls(6);
    for (method, key, expected) in [
        (
            "RSA-SHA1",
            "",
            "The signature method RSA-SHA1 needs a private key.",
        ),
        ("NEW", "", "Tern does not support the signature method NEW."),
        (
            "RSA-SHA1",
            ", privateKey: {type: file, value: bad.pem}",
            "Tern cannot use the private key of OAuth 1.",
        ),
    ] {
        assert_eq!(request(method, key).unwrap_err().to_string(), expected);
    }
    let missing = request("RSA-SHA1", ", privateKey: {type: file, value: no.pem}");
    assert!(matches!(missing, Err(EngineError::FileNotFound(_))));
}

#[test]
fn oauth1_is_not_in_a_curl_command() {
    let text = format!("url: http://x/\nauth: {{{KEYS}, {FIXED}, placement: query}}");
    let http: HttpDetails = serde_saphyr::from_str(&text).unwrap();
    let command = to_curl(&http, Path::new("."), &Options::default(), &BTreeSet::new());
    assert_eq!(command.unwrap().0, "curl http://x/");
}
