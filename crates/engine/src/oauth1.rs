use std::path::Path;

use aws_lc_rs::hmac;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use collection::{OAuth1, PrivateKeyKind};
use reqwest::Url;
use reqwest::blocking::Request;
use reqwest::header::{AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, HeaderValue};

use crate::authorization::random;
use crate::hash::{Hash, hash};
use crate::signed::{body_of, filled, host_of, insert};
use crate::{EngineError, certificate, component, dynamic};

const FORM: &str = "application/x-www-form-urlencoded";

fn empty_url() -> Url {
    Url::parse("http://form").expect("the URL is valid")
}

fn pairs(query: &str) -> Vec<(String, String)> {
    let mut url = empty_url();
    url.set_query(Some(query));
    url.query_pairs().into_owned().collect()
}

fn private_key(config: &OAuth1, method: &str, base_dir: &Path) -> Result<Vec<u8>, EngineError> {
    match config.private_key.as_ref().filter(|k| !k.value.is_empty()) {
        Some(key) if key.kind == PrivateKeyKind::File => {
            let path = base_dir.join(&key.value);
            std::fs::read(&path).map_err(|_| EngineError::FileNotFound(path))
        }
        Some(key) => Ok(key.value.replace("\\n", "\n").into_bytes()),
        None => Err(EngineError::Auth(format!(
            "The signature method {method} needs a private key."
        ))),
    }
}

fn hash_of(method: &str) -> Hash {
    match method.rsplit('-').next() {
        Some("SHA512") => Hash::Sha512,
        Some("SHA256") => Hash::Sha256,
        _ => Hash::Sha1,
    }
}

fn signature(
    config: &OAuth1,
    method: &str,
    text: &str,
    base_dir: &Path,
) -> Result<String, EngineError> {
    let secret = |value: &Option<String>| component(value.as_deref().unwrap_or_default());
    let token_secret = match filled(&config.access_token) {
        Some(_) => secret(&config.access_token_secret),
        None => String::new(),
    };
    let key = format!("{}&{token_secret}", secret(&config.consumer_secret));
    let algorithm = match method {
        "PLAINTEXT" => return Ok(key),
        "HMAC-SHA1" => hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
        "HMAC-SHA256" => hmac::HMAC_SHA256,
        "HMAC-SHA512" => hmac::HMAC_SHA512,
        "RSA-SHA1" | "RSA-SHA256" | "RSA-SHA512" => {
            let key = private_key(config, method, base_dir)?;
            return certificate::sign(hash_of(method), &key, text.as_bytes())
                .map(|bytes| STANDARD.encode(bytes))
                .ok_or_else(|| {
                    EngineError::Auth("Tern cannot use the private key of OAuth 1.".into())
                });
        }
        _ => {
            return Err(EngineError::Auth(format!(
                "Tern does not support the signature method {method}."
            )));
        }
    };
    let key = hmac::Key::new(algorithm, key.as_bytes());
    Ok(STANDARD.encode(hmac::sign(&key, text.as_bytes())))
}

pub fn place(config: &OAuth1, request: &mut Request, base_dir: &Path) -> Result<(), EngineError> {
    let body = body_of(request)?;
    let is_form = request.headers().get(CONTENT_TYPE).is_some_and(|value| {
        let kind = value.to_str().unwrap_or_default().split(';').next();
        kind.is_some_and(|kind| kind.trim().eq_ignore_ascii_case(FORM))
    });
    let placement = filled(&config.placement).unwrap_or("header");
    if placement == "body" && !is_form && !body.is_empty() {
        return Err(EngineError::Auth(
            "OAuth 1 can add its parameters only to a form URL-encoded body.".into(),
        ));
    }

    let method = filled(&config.signature_method).unwrap_or("HMAC-SHA1");
    let text = |value: &Option<String>| value.clone().unwrap_or_default();
    let nonce = match filled(&config.nonce) {
        Some(nonce) => nonce.to_string(),
        None => random()?,
    };
    let time = filled(&config.timestamp)
        .map_or_else(|| (dynamic::now_ms() / 1000).to_string(), String::from);
    let version = filled(&config.version).unwrap_or("1.0");
    let mut oauth = vec![
        ("oauth_consumer_key", text(&config.consumer_key)),
        ("oauth_nonce", nonce),
        ("oauth_signature_method", method.to_string()),
        ("oauth_timestamp", time),
        ("oauth_version", version.to_string()),
    ];
    for (name, value) in [
        ("oauth_token", &config.access_token),
        ("oauth_callback", &config.callback_url),
        ("oauth_verifier", &config.verifier),
    ] {
        oauth.extend(filled(value).map(|value| (name, value.to_string())));
    }
    if config.include_body_hash == Some(true) && !is_form {
        let digest = STANDARD.encode(hash(hash_of(method), &body));
        oauth.push(("oauth_body_hash", digest));
    }

    let url = request.url();
    let mut signed = pairs(&url.query().unwrap_or_default().replace('+', "%2B"));
    let form = String::from_utf8_lossy(&body).into_owned();
    let has_body = !matches!(request.method().as_str(), "GET" | "HEAD");
    if is_form && (has_body || placement == "body") {
        signed.extend(pairs(&form));
    }
    signed.extend(oauth.iter().map(|(n, v)| (n.to_string(), v.clone())));
    let mut signed: Vec<_> = signed
        .iter()
        .map(|(name, value)| (component(name), component(value)))
        .collect();
    signed.sort();
    let signed: Vec<String> = signed.iter().map(|(n, v)| format!("{n}={v}")).collect();
    let address = format!("{}://{}{}", url.scheme(), host_of(url), url.path());
    let base = format!(
        "{}&{}&{}",
        request.method(),
        component(&address),
        component(&signed.join("&"))
    );
    oauth.push((
        "oauth_signature",
        signature(config, method, &base, base_dir)?,
    ));

    match placement {
        "query" => {
            oauth.retain(|(_, value)| !value.is_empty());
            request.url_mut().query_pairs_mut().extend_pairs(&oauth);
        }
        "body" => {
            let mut url = empty_url();
            url.query_pairs_mut().extend_pairs(&oauth);
            let added = url.query().unwrap_or_default();
            let form = if form.is_empty() {
                added.to_string()
            } else {
                format!("{form}&{added}")
            };
            *request.body_mut() = Some(form.into());
            let headers = request.headers_mut();
            headers.remove(CONTENT_LENGTH);
            headers
                .entry(CONTENT_TYPE)
                .or_insert(HeaderValue::from_static(FORM));
        }
        _ => {
            oauth.sort();
            let mut parts: Vec<String> = Vec::new();
            if let Some(realm) = filled(&config.realm) {
                let realm = realm.replace('\\', "\\\\").replace('"', "\\\"");
                parts.push(format!("realm=\"{realm}\""));
            }
            let part = |(name, value): &(&str, String)| format!("{name}=\"{}\"", component(value));
            parts.extend(oauth.iter().map(part));
            let answer = format!("OAuth {}", parts.join(", "));
            insert(request.headers_mut(), AUTHORIZATION, &answer)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::Method;
    use reqwest::blocking::Client;

    const FIXED: &str = "consumerKey: ck, consumerSecret: c s&, accessToken: at, accessTokenSecret: ts!, timestamp: '1318622958', nonce: N0";

    fn placed(
        method: &str,
        url: &str,
        form: Option<(&str, &str)>,
        more: &str,
        dir: &Path,
    ) -> Request {
        let config: OAuth1 = serde_saphyr::from_str(&format!("{{{FIXED}{more}}}")).unwrap();
        let method = Method::from_bytes(method.as_bytes()).unwrap();
        let mut request = Client::new().request(method, url);
        if let Some((kind, body)) = form {
            request = request.header(CONTENT_TYPE, kind).body(body.to_string());
        }
        let mut request = request.build().unwrap();
        place(&config, &mut request, dir).unwrap();
        request
    }

    fn header(request: &Request) -> &str {
        request.headers()[AUTHORIZATION].to_str().unwrap()
    }

    fn body(request: &Request) -> &str {
        let bytes = request.body().unwrap().as_bytes().unwrap();
        std::str::from_utf8(bytes).unwrap()
    }

    #[test]
    fn oauth1_signatures_of_the_reference_library() {
        let dir = Path::new(".");
        let url = "http://EXAMPLE.com:80/a%20b?z=1+2&a=%C3%A9&a=*";
        assert_eq!(
            header(&placed("GET", url, None, "", dir)),
            r#"OAuth oauth_consumer_key="ck", oauth_nonce="N0", oauth_signature="4gFw8AQ8J3O8hZ%2B1ApZTehd%2Bwj0%3D", oauth_signature_method="HMAC-SHA1", oauth_timestamp="1318622958", oauth_token="at", oauth_version="1.0""#
        );
        let more = r#", signatureMethod: HMAC-SHA256, realm: 'r"1', callbackUrl: 'http://cb/x?y', verifier: v"#;
        let form = Some((FORM, "b=1+2&a=x%26"));
        assert_eq!(
            header(&placed("POST", "https://h:8443/p", form, more, dir)),
            r#"OAuth realm="r\"1", oauth_callback="http%3A%2F%2Fcb%2Fx%3Fy", oauth_consumer_key="ck", oauth_nonce="N0", oauth_signature="nc0q8U6AlALuexQfjJc0j7l%2FquDYc9vlNc5TM6qKH8w%3D", oauth_signature_method="HMAC-SHA256", oauth_timestamp="1318622958", oauth_token="at", oauth_verifier="v", oauth_version="1.0""#
        );
        let more = ", signatureMethod: HMAC-SHA512, includeBodyHash: true, version: 1.0a";
        let json = Some(("application/json", "{\"a\":1}"));
        assert_eq!(
            header(&placed("POST", "https://h/p", json, more, dir)),
            r#"OAuth oauth_body_hash="77eoKY%2BQWudD2%2BIVLhYkFfYqFtLVrFx4gW3NVxFOeldHKbgTmI8dCYTPbzjE%2FMmjfqn%2Bw9o1GYNTb3J4XXq3Bw%3D%3D", oauth_consumer_key="ck", oauth_nonce="N0", oauth_signature="MpAuZ06TN5h2uvNIC9eC8gLcn3sFC1OXSJuLJQVhFzK1MAxfKtTbe2CfAOuBCcbW2i%2F1jLJNfwx5XKWoT%2BV2ew%3D%3D", oauth_signature_method="HMAC-SHA512", oauth_timestamp="1318622958", oauth_token="at", oauth_version="1.0a""#
        );
    }

    #[test]
    fn oauth1_parameters_in_the_query_and_the_body() {
        let dir = Path::new(".");
        let start = "oauth_consumer_key=ck&oauth_nonce=N0&oauth_signature_method=HMAC-SHA1&oauth_timestamp=1318622958&oauth_version=1.0&oauth_token=at&oauth_signature=";
        let place = ", placement: body";
        let form = placed("POST", "https://h/p", Some((FORM, "a=1")), place, dir);
        assert_eq!(
            body(&form),
            format!("a=1&{start}ZmekPj4Yltt8EofZxUImzfE3G4Y%3D")
        );
        let empty = placed("GET", "https://h/p", None, place, dir);
        assert_eq!(
            body(&empty),
            format!("{start}de%2FG764cXowRVIHb9m1sORytn9M%3D")
        );
        assert_eq!(empty.headers()[CONTENT_TYPE], FORM);
        let more = ", signatureMethod: PLAINTEXT, placement: query, includeBodyHash: true";
        let query = placed("GET", "https://h/p?q=1", None, more, dir);
        assert_eq!(
            query.url().as_str(),
            "https://h/p?q=1&oauth_consumer_key=ck&oauth_nonce=N0&oauth_signature_method=PLAINTEXT&oauth_timestamp=1318622958&oauth_version=1.0&oauth_token=at&oauth_body_hash=2jmj7l5rSw0yVb%2FvlWAYkK%2FYBwk%3D&oauth_signature=c%2520s%2526%26ts%2521"
        );
        let config: OAuth1 = serde_saphyr::from_str("{accessTokenSecret: unused}").unwrap();
        assert_eq!(signature(&config, "PLAINTEXT", "", dir).unwrap(), "&");
    }

    #[test]
    fn rsa_signatures_agree_with_openssl() {
        let folder = tempfile::tempdir().unwrap();
        let run = |args: &str| {
            let mut command = std::process::Command::new("/usr/bin/openssl");
            let output = command.current_dir(folder.path()).args(args.split(' '));
            assert!(output.output().unwrap().status.success(), "{args}");
        };
        run("genrsa -out key.pem 2048");
        std::fs::write(folder.path().join("text"), "base").unwrap();
        let config = "{privateKey: {type: file, value: key.pem}}";
        let config: OAuth1 = serde_saphyr::from_str(config).unwrap();
        for name in ["SHA1", "SHA256", "SHA512"] {
            run(&format!(
                "dgst -{} -sign key.pem -out sign text",
                name.to_lowercase()
            ));
            let expected = std::fs::read(folder.path().join("sign")).unwrap();
            let found = signature(&config, &format!("RSA-{name}"), "base", folder.path());
            assert_eq!(found.unwrap(), STANDARD.encode(expected), "{name}");
        }
    }
}
