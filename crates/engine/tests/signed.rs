use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use collection::{Auth, AuthField, HttpDetails, from_curl};
use engine::{EngineError, Options, Response, send, to_curl};
use httpmock::prelude::*;

const KEYS: &str = "type: awsv4, accessKeyId: ID, secretAccessKey: '{{word}}'";
const EDGE: &str =
    "type: akamai-edgegrid, accessToken: a, clientToken: c, clientSecret: '{{word}}'";

fn request(text: &str) -> HttpDetails {
    serde_saphyr::from_str(text).unwrap()
}

fn options() -> Options {
    Options {
        variables: [("word".to_string(), "secret".to_string())].into(),
        ..Options::default()
    }
}

fn run(text: &str) -> Result<Response, EngineError> {
    send(&request(text), Path::new("."), &options())
}

#[test]
fn aws_signs_the_request() {
    let server = MockServer::start();
    let signed = server.mock(|when, then| {
        when.path("/a")
            .body_includes("name=\"f\"")
            .header("x-amz-security-token", "T")
            .header_matches("x-amz-date", "^[0-9]{8}T[0-9]{6}Z$")
            .header_count("authorization", ".*", 1)
            .header_matches(
                "authorization",
                "^AWS4-HMAC-SHA256 Credential=ID/[0-9]{8}/r/s/aws4_request, SignedHeaders=content-type;host;x-amz-date;x-amz-security-token, Signature=[0-9a-f]{64}$",
            );
        then.status(200);
    });
    let own = "headers: [{name: authorization, value: own}]";
    let body = "body: {type: multipart-form, data: [{name: f, type: text, value: v}]}";
    let auth = format!("auth: {{{KEYS}, sessionToken: T, service: s, region: r}}");
    let url = server.url("/a");
    let text = format!("method: POST\nurl: {url}\n{own}\n{auth}\n{body}\n");
    assert_eq!(run(&text).unwrap().status, 200);
    signed.assert();
}

#[test]
fn aws_without_keys_sends_no_signature() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header("authorization", "own")
            .header_missing("x-amz-date");
        then.status(200);
    });
    let own = "headers: [{name: Authorization, value: own}]";
    let auth = "auth: {type: awsv4, accessKeyId: ID, secretAccessKey: ''}";
    run(&format!("url: {}\n{own}\n{auth}", server.base_url())).unwrap();
    mock.assert();
}

#[test]
fn aws_reads_the_keys_of_a_profile() {
    let server = MockServer::start();
    let folder = tempfile::tempdir().unwrap();
    let credentials = folder.path().join("credentials");
    let config = folder.path().join("config");
    fs::write(
        &credentials,
        "# keys\n[default]\naws_access_key_id = D\naws_secret_access_key = x\n[dev]\naws_access_key_id=DEV\naws_secret_access_key=a=b\naws_session_token = T\n[half]\naws_access_key_id = H\n",
    )
    .unwrap();
    fs::write(
        &config,
        "[profile team]\nregion = eu\naws_access_key_id = TEAM\naws_secret_access_key = x\n",
    )
    .unwrap();
    let options = Options {
        aws_files: vec![folder.path().join("missing"), credentials, config],
        ..options()
    };
    let run = |name: &str| {
        let auth = format!("{{{KEYS}, profileName: {name}}}");
        let text = format!("url: {}\nauth: {auth}", server.base_url());
        send(&request(&text), Path::new("."), &options)
    };
    for (name, id, token) in [
        ("default", "D", false),
        ("dev", "DEV", true),
        ("team", "TEAM", false),
    ] {
        let mut mock = server.mock(|when, then| {
            let start = format!("AWS4-HMAC-SHA256 Credential={id}/");
            let when = when.header_prefix("authorization", start);
            if token {
                when.header("x-amz-security-token", "T");
            } else {
                when.header_missing("x-amz-security-token");
            }
            then.status(200);
        });
        assert_eq!(run(name).unwrap().status, 200, "{name}");
        mock.delete();
    }
    for name in ["half", "none"] {
        let error = run(name).unwrap_err().to_string();
        assert_eq!(
            error,
            format!("Tern found no access key for the AWS profile {name}.")
        );
    }
}

#[test]
fn edgegrid_signs_the_request() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header_count("authorization", ".*", 1).header_matches(
            "authorization",
            "^EG1-HMAC-SHA256 client_token=c;access_token=a;timestamp=[0-9]{8}T[0-9]{2}:[0-9]{2}:[0-9]{2}\\+0000;nonce=[0-9a-f-]{36};signature=[A-Za-z0-9+/]{43}=$",
        );
        then.status(200);
    });
    let url = server.base_url();
    let own = "headers: [{name: Authorization, value: own}]";
    run(&format!("url: {url}\n{own}\nauth: {{{EDGE}}}")).unwrap();
    mock.assert();
    let error = run(&format!(
        "url: {url}\nauth: {{type: akamai-edgegrid, accessToken: a}}"
    ));
    assert!(error.unwrap_err().to_string().contains("client secret"));
    let error = run(&format!(
        "url: {url}\nauth: {{{EDGE}, baseURL: 'http://['}}"
    ));
    assert!(matches!(error, Err(EngineError::BadUrl(_))));
    let error = run(&format!("url: {url}\nauth: {{{EDGE}, nonce: \"a\\nb\"}}"));
    assert!(matches!(error, Err(EngineError::Auth(_))));
}

#[test]
fn a_signed_request_follows_no_redirect() {
    let server = MockServer::start();
    let end = server.mock(|when, then| {
        when.path("/end");
        then.status(200);
    });
    server.mock(|when, then| {
        when.path("/start");
        then.status(302).header("location", "/end");
    });
    let url = server.url("/start");
    for auth in [KEYS, EDGE] {
        let response = run(&format!("url: {url}\nauth: {{{auth}}}")).unwrap();
        assert_eq!(response.status, 302);
    }
    end.assert_calls(0);
}

#[test]
fn aws_in_a_curl_command() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.header("x-amz-security-token", "T").header_matches(
            "authorization",
            "^AWS4-HMAC-SHA256 Credential=ID/[0-9]{8}/eu-west-1/sqs/aws4_request, ?SignedHeaders=.*Signature=[0-9a-f]{64}$",
        );
        then.status(200);
    });
    let copy = |auth: &str| {
        let http = request(&format!("url: {}\nauth: {{{auth}}}", server.base_url()));
        to_curl(&http, Path::new("."), &options(), &BTreeSet::new())
            .unwrap()
            .0
    };
    let text = copy(&format!(
        "{KEYS}, sessionToken: T, service: sqs, region: eu-west-1"
    ));
    assert!(text.contains("--user ID:secret"), "{text}");
    assert!(!text.contains("--location"), "{text}");
    let line = format!("{text} --silent --max-time 10 --output /dev/null");
    let status = Command::new("sh").args(["-c", &line]).status().unwrap();
    assert!(status.success(), "{text}");
    mock.assert();
    let (imported, ignored) = from_curl(&text).unwrap();
    assert!(ignored.is_empty(), "{ignored:?}");
    let Some(AuthField::Known(Auth::Awsv4(config))) = imported.auth else {
        panic!("{:?}", imported.auth);
    };
    assert_eq!(config.access_key_id.as_deref(), Some("ID"));
    assert_eq!(config.secret_access_key.as_deref(), Some("secret"));
    assert_eq!(config.region.as_deref(), Some("eu-west-1"));
    assert_eq!(config.service.as_deref(), Some("sqs"));
    assert_eq!(imported.headers[0].name, "X-Amz-Security-Token");
    assert!(copy(KEYS).contains("--aws-sigv4"));
    assert!(!copy(&format!("{KEYS}, profileName: dev")).contains("--aws-sigv4"));
    assert!(!copy(EDGE).contains("secret"));
}
