mod tls;

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::thread;
use std::time::Duration;

use collection::{HttpDetails, InfoFile};
use engine::{EngineError, Options, Response, Tls, send};
use httpmock::prelude::*;
use serde_json::{Value, json};

fn http(url: &str) -> HttpDetails {
    HttpDetails {
        url: Some(url.into()),
        ..Default::default()
    }
}

fn options(config: Value) -> Options {
    Options {
        config,
        timeout: Duration::from_secs(5),
        variables: [("pw", "p@:/w"), ("dir", "certs")]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .into(),
        ..Default::default()
    }
}

fn get(url: &str, config: Value) -> Result<Response, EngineError> {
    send(&http(url), Path::new("."), &options(config))
}

fn proxy(port: impl Into<Value>, extra: Value) -> Value {
    let mut config = json!({ "protocol": "http", "hostname": "127.0.0.1", "port": port.into() });
    for (key, value) in extra.as_object().unwrap() {
        config[key] = value.clone();
    }
    json!({ "proxy": { "inherit": false, "config": config } })
}

#[test]
fn proxy_round_trip() {
    let yaml = "info:\n  name: T\nconfig:\n  proxy:\n    disabled: false\n    inherit: false\n    new: 1\n    config:\n      protocol: http\n      hostname: h\n      port: \"{{port}}\"\n      auth:\n        disabled: true\n        username: u\n        password: p\n      bypassProxy: a,b\n  clientCertificates:\n    - domain: d\n      type: pem\n      certificateFilePath: c\n      privateKeyFilePath: k\n      passphrase: p\n      other: 2\n";
    let file: InfoFile = serde_saphyr::from_str(yaml).unwrap();
    let before: Value = serde_saphyr::from_str(yaml).unwrap();
    let after: Value = serde_saphyr::from_str(&serde_saphyr::to_string(&file).unwrap()).unwrap();
    assert_eq!(before, after);
}

#[test]
fn proxy_is_used() {
    let server = MockServer::start();
    let proxied = server.mock(|when, then| {
        when.path("/through")
            .header("proxy-authorization", "Basic dTpwQDovdw==");
        then.status(204);
    });
    let plain = server.mock(|when, then| {
        when.path("/plain").header_missing("proxy-authorization");
        then.status(202);
    });
    let auth = json!({ "auth": { "username": "u", "password": "{{pw}}" } });
    let status = |url: &str, config: Value| get(url, config).unwrap().status;
    assert_eq!(
        status("http://api.test/through", proxy(server.port(), auth)),
        204
    );
    for auth in [
        json!({}),
        json!({ "auth": { "username": "", "password": "" } }),
        json!({ "auth": { "disabled": true, "username": "u", "password": "p" } }),
    ] {
        let config = proxy(server.port().to_string(), auth);
        assert_eq!(status("http://api.test/plain", config), 202);
    }
    proxied.assert_calls(1);
    plain.assert_calls(3);

    let direct = format!("{}/plain", server.base_url());
    for config in [
        json!({ "proxy": { "disabled": true, "config": { "hostname": "x" } } }),
        json!({ "proxy": { "inherit": true, "config": { "hostname": "" } } }),
        json!({}),
        Value::Null,
        proxy(1, json!({ "bypassProxy": "127.0.0.1" })),
    ] {
        assert_eq!(status(&direct, config.clone()), 202, "{config}");
    }
}

#[test]
fn bypass_rules_are_those_of_bruno() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.any_request();
        then.status(200);
    });
    for (rule, url, direct) in [
        ("*", "http://a.invalid/", true),
        ("a.invalid", "http://a.invalid/", true),
        ("a.invalid", "http://b.a.invalid/", false),
        (".a.invalid", "http://b.a.invalid/", true),
        (".a.invalid", "http://a.invalid/", false),
        ("*.a.invalid", "http://b.a.invalid/", true),
        ("*a.invalid", "http://a.invalid/", true),
        ("x; a.invalid:80 y", "http://a.invalid/", true),
        ("a.invalid:81", "http://a.invalid/", false),
        ("a.invalid:81", "http://a.invalid:81/", true),
        (" , ", "http://a.invalid/", false),
    ] {
        let config = proxy(server.port(), json!({ "bypassProxy": rule }));
        assert_eq!(get(url, config).is_err(), direct, "{rule} {url}");
    }
}

#[test]
fn bypass_applies_to_redirects() {
    let target = MockServer::start();
    target.mock(|when, then| {
        when.path("/end");
        then.status(201);
    });
    let server = MockServer::start();
    server.mock(|when, then| {
        when.path("/start");
        then.status(302).header("location", target.url("/end"));
    });
    let config = proxy(server.port(), json!({ "bypassProxy": "127.0.0.1" }));
    assert_eq!(get("http://a.invalid/start", config).unwrap().status, 201);
}

#[test]
fn socks_proxy_is_used() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0; 1024];
        assert!(stream.read(&mut buffer).unwrap() > 0);
        stream.write_all(&[5, 0]).unwrap();
        assert!(stream.read(&mut buffer).unwrap() > 0);
        stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
        let count = stream.read(&mut buffer).unwrap();
        assert!(buffer[..count].starts_with(b"GET /s "));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")
            .unwrap();
    });
    let config = proxy(port, json!({ "protocol": "socks5" }));
    assert_eq!(get("http://127.0.0.1:1/s", config).unwrap().status, 200);
    server.join().unwrap();
}

#[test]
fn proxy_errors() {
    for (extra, message) in [
        (json!({ "hostname": "" }), "The proxy has no host name."),
        (
            json!({ "protocol": "ftp" }),
            "The proxy protocol is not supported: ftp",
        ),
        (
            json!({ "hostname": "{{missing}} x" }),
            "The proxy address is not valid: {{missing}} x",
        ),
    ] {
        assert_eq!(
            get("http://a.test", proxy(1, extra))
                .unwrap_err()
                .to_string(),
            message
        );
    }
}

#[test]
fn token_request_uses_the_proxy() {
    let server = MockServer::start();
    let token = server.mock(|when, then| {
        when.path("/token").host("auth.invalid");
        then.status(200).body(r#"{"access_token":"t"}"#);
    });
    server.mock(|when, then| {
        when.path("/me").header("authorization", "Bearer t");
        then.status(200);
    });
    let request: HttpDetails = serde_saphyr::from_str(
        "url: http://api.invalid/me\nauth:\n  type: oauth2\n  flow: client_credentials\n  accessTokenUrl: http://auth.invalid/token\n  credentials:\n    clientId: through-the-proxy\n",
    )
    .unwrap();
    let options = options(proxy(server.port(), json!({})));
    let response = send(&request, Path::new("."), &options).unwrap();
    assert_eq!(response.status, 200);
    token.assert_calls(1);
}

fn tls_options(ca: Option<&Path>, config: Value) -> Options {
    Options {
        tls: Tls {
            ca_certificate: ca.map(Path::to_path_buf),
            insecure: false,
        },
        ..options(config)
    }
}

#[test]
fn ca_certificate() {
    let dir = tempfile::tempdir().unwrap();
    let ca = tls::certificates(dir.path());
    let server = tls::serve(dir.path(), false);
    let request = http(&server.url());
    let get = |options: &Options| send(&request, dir.path(), options);
    assert!(get(&tls_options(None, json!({}))).is_err());
    assert_eq!(get(&tls_options(Some(&ca), json!({}))).unwrap().status, 200);
    let mut insecure = options(json!({}));
    insecure.tls.insecure = true;
    assert_eq!(get(&insecure).unwrap().status, 200);
    let missing = dir.path().join("none.pem");
    assert_eq!(
        get(&tls_options(Some(&missing), json!({})))
            .unwrap_err()
            .to_string(),
        format!("The file was not found: {}", missing.display())
    );
    let config = dir.path().join("c.cnf");
    assert_eq!(
        get(&tls_options(Some(&config), json!({})))
            .unwrap_err()
            .to_string(),
        format!("{} has no PEM certificate.", config.display())
    );
}

#[test]
fn client_certificate() {
    let dir = tempfile::tempdir().unwrap();
    let certs = dir.path().join("certs");
    fs::create_dir(&certs).unwrap();
    let ca = tls::certificates(&certs);
    let server = tls::serve(&certs, true);
    let request = http(&server.url());
    let with = |list: Value| {
        let config = json!({ "clientCertificates": list });
        send(&request, dir.path(), &tls_options(Some(&ca), config))
    };
    let entry = |domain: &str| {
        json!({
            "domain": domain,
            "type": "pem",
            "certificateFilePath": "{{dir}}/client.pem",
            "privateKeyFilePath": "{{dir}}/client.key",
        })
    };
    assert!(with(json!([])).is_err());
    for domain in [
        "localhost".to_string(),
        "LOCAL*".into(),
        "*".into(),
        "*host".into(),
        format!("localhost:{}", server.port),
    ] {
        assert_eq!(
            with(json!([entry(&domain)])).unwrap().status,
            200,
            "{domain}"
        );
    }
    for domain in ["other", "", "local", "*.localhost", "localhost:1", "l*l*x"] {
        assert!(with(json!([entry(domain)])).is_err(), "{domain}");
    }
    let mut disabled = entry("localhost");
    disabled["disabled"] = json!(true);
    disabled["certificateFilePath"] = json!("missing");
    assert!(with(json!([disabled, entry("localhost")])).is_ok());

    let changed = |key: &str, value: &str| {
        let mut entry = entry("localhost");
        entry[key] = json!(value);
        with(json!([entry])).unwrap_err().to_string()
    };
    assert!(changed("privateKeyFilePath", "none").starts_with("The file was not found: "));
    assert_eq!(
        changed("privateKeyFilePath", "certs/c.cnf"),
        "The client certificate for localhost is not valid. Tern needs a PEM certificate and a PEM key."
    );
}

#[test]
fn pkcs12_certificate() {
    let dir = tempfile::tempdir().unwrap();
    let ca = tls::certificates(dir.path());
    let export = "pkcs12 -export -inkey client.key -in client.pem -certfile ca.pem";
    tls::openssl(
        dir.path(),
        &format!("{export} -passout pass:secret -out old.p12"),
    );
    tls::openssl(
        dir.path(),
        &format!(
            "{export} -passout pass:secret -keypbe AES-256-CBC -certpbe AES-256-CBC -out new.p12"
        ),
    );
    tls::openssl(
        dir.path(),
        &format!("{export} -passout pass: -out open.p12"),
    );
    tls::openssl(
        dir.path(),
        "pkcs12 -export -nokeys -in client.pem -passout pass:secret -out nokey.p12",
    );
    let server = tls::serve(dir.path(), true);
    let request = http(&server.url());
    let with = |file: &str, passphrase: Value| {
        let entry = json!({
            "domain": "localhost",
            "type": "pkcs12",
            "pkcs12FilePath": file,
            "passphrase": passphrase,
        });
        let config = json!({ "clientCertificates": [entry] });
        send(&request, dir.path(), &tls_options(Some(&ca), config))
    };
    for (file, passphrase) in [
        ("old.p12", json!("secret")),
        ("new.p12", json!("secret")),
        ("open.p12", json!("")),
        ("open.p12", Value::Null),
    ] {
        assert_eq!(with(file, passphrase).unwrap().status, 200, "{file}");
    }
    for (file, passphrase) in [
        ("old.p12", "wrong"),
        ("old.p12", "a\0b"),
        ("client.pem", "secret"),
        ("nokey.p12", "secret"),
    ] {
        let message = with(file, json!(passphrase)).unwrap_err().to_string();
        assert_eq!(
            message,
            format!(
                "Tern cannot read {}. Check the file and the passphrase.",
                dir.path().join(file).display()
            )
        );
    }
}

#[test]
fn encrypted_private_key() {
    let dir = tempfile::tempdir().unwrap();
    let ca = tls::certificates(dir.path());
    tls::openssl(
        dir.path(),
        "pkcs8 -topk8 -v2 aes-256-cbc -in client.key -passout pass:secret -out pkcs8.key",
    );
    tls::openssl(
        dir.path(),
        "rsa -aes256 -in client.key -passout pass:secret -out rsa.key",
    );
    let server = tls::serve(dir.path(), true);
    let request = http(&server.url());
    let with = |file: &str, passphrase: Value| {
        let entry = json!({
            "domain": "localhost",
            "type": "pem",
            "certificateFilePath": "client.pem",
            "privateKeyFilePath": file,
            "passphrase": passphrase,
        });
        let config = json!({ "clientCertificates": [entry] });
        send(&request, dir.path(), &tls_options(Some(&ca), config))
    };
    for file in ["pkcs8.key", "rsa.key"] {
        let key = fs::read_to_string(dir.path().join(file)).unwrap();
        assert!(key.contains("ENCRYPTED"), "{key}");
        assert_eq!(with(file, json!("secret")).unwrap().status, 200, "{file}");
        for passphrase in [json!("wrong"), Value::Null] {
            let message = with(file, passphrase).unwrap_err().to_string();
            assert!(message.starts_with("Tern cannot read "), "{message}");
        }
    }
}

#[test]
fn client_certificate_is_for_https_only() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.any_request();
        then.status(200);
    });
    let config = json!({ "clientCertificates": [{ "domain": "*", "type": "pkcs12" }] });
    assert_eq!(get(&server.base_url(), config).unwrap().status, 200);
}
