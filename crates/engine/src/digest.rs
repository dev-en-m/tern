use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use collection::{Auth, AuthField, HttpDetails};
use reqwest::blocking::Response;
use reqwest::header::WWW_AUTHENTICATE;
use reqwest::{StatusCode, Url};

use crate::authorization::random;
use crate::hash::{Hash, hex};
use crate::{EngineError, dynamic, enabled, string_end};

#[derive(Debug, PartialEq, Eq)]
struct Challenge {
    realm: String,
    nonce: String,
    opaque: Option<String>,
    algorithm: String,
    hash: Hash,
    session: bool,
    qop: bool,
}

fn fields(text: &str) -> BTreeMap<String, String> {
    let mut fields = BTreeMap::new();
    let mut rest = text;
    while let Some((name, value)) = rest.split_once('=') {
        let name = name.trim_matches([',', ' ', '\t']).to_lowercase();
        let value = value.trim_start();
        let (text, end) = if value.starts_with('"') {
            let end = string_end(value);
            (value[1..end].trim_end_matches('"'), end)
        } else {
            let end = value.find(',').unwrap_or(value.len());
            (value[..end].trim(), end)
        };
        fields.insert(name, text.to_string());
        rest = &value[end..];
    }
    fields
}

impl Challenge {
    fn parse(header: &str) -> Option<Self> {
        let (scheme, rest) = header.trim().split_once(' ')?;
        if !scheme.eq_ignore_ascii_case("digest") {
            return None;
        }
        let mut fields = fields(rest);
        let algorithm = fields.remove("algorithm").unwrap_or_else(|| "MD5".into());
        let upper = algorithm.to_uppercase();
        let name = upper.strip_suffix("-SESS");
        let hash = match name.unwrap_or(&upper) {
            "MD5" => Hash::Md5,
            "SHA-256" => Hash::Sha256,
            _ => return None,
        };
        let qop = fields.remove("qop").filter(|qop| !qop.is_empty());
        let auth = |qop: &String| {
            qop.split(',')
                .any(|q| q.trim().eq_ignore_ascii_case("auth"))
        };
        if qop.as_ref().is_some_and(|qop| !auth(qop)) {
            return None;
        }
        Some(Self {
            realm: fields.remove("realm")?,
            nonce: fields.remove("nonce")?,
            opaque: fields.remove("opaque"),
            session: name.is_some(),
            qop: qop.is_some(),
            algorithm,
            hash,
        })
    }

    fn answer(
        &self,
        (username, password): (&str, &str),
        method: &str,
        uri: &str,
        cnonce: &str,
    ) -> String {
        let hex = |text: String| hex(self.hash, &text);
        let Self { realm, nonce, .. } = self;
        let mut secret = hex(format!("{username}:{realm}:{password}"));
        if self.session {
            secret = hex(format!("{secret}:{nonce}:{cnonce}"));
        }
        let request = hex(format!("{method}:{uri}"));
        let response = if self.qop {
            hex(format!("{secret}:{nonce}:00000001:{cnonce}:auth:{request}"))
        } else {
            hex(format!("{secret}:{nonce}:{request}"))
        };
        let username = username.replace('\\', "\\\\").replace('"', "\\\"");
        let mut text = format!(
            "Digest username=\"{username}\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"{uri}\", response=\"{response}\""
        );
        if self.qop || self.algorithm != "MD5" {
            text += &format!(", algorithm={}", self.algorithm);
        }
        if self.qop {
            text += ", qop=auth, nc=00000001";
        }
        if self.qop || self.session {
            text += &format!(", cnonce=\"{cnonce}\"");
        }
        if let Some(opaque) = &self.opaque {
            text += &format!(", opaque=\"{opaque}\"");
        }
        text
    }
}

pub fn answer(
    http: &HttpDetails,
    method: &str,
    url: &Url,
    response: &Response,
) -> Result<Option<String>, EngineError> {
    let Some(AuthField::Known(Auth::Digest { username, password })) = &http.auth else {
        return Ok(None);
    };
    let username = username.as_deref().unwrap_or_default();
    let asked = response.url();
    let own_header = http
        .headers
        .iter()
        .any(|h| enabled(h.disabled) && h.name.eq_ignore_ascii_case("authorization"));
    let redirected = asked != url && (method != "GET" || asked.origin() != url.origin());
    if response.status() != StatusCode::UNAUTHORIZED
        || own_header
        || redirected
        || username.is_empty()
    {
        return Ok(None);
    }
    let challenge = response
        .headers()
        .get_all(WWW_AUTHENTICATE)
        .iter()
        .find_map(|header| Challenge::parse(&String::from_utf8_lossy(header.as_bytes())));
    let Some(challenge) = challenge else {
        return Ok(None);
    };
    let uri = match asked.query() {
        Some(query) => format!("{}?{query}", asked.path()),
        None => asked.path().to_string(),
    };
    let login = (username, password.as_deref().unwrap_or_default());
    Ok(Some(challenge.answer(login, method, &uri, &random()?)))
}

pub fn wsse(username: &str, password: &str) -> Result<String, EngineError> {
    let nonce = hex(Hash::Md5, &random()?);
    let created = dynamic::iso_timestamp(dynamic::now_ms());
    let digest = STANDARD.encode(hex(Hash::Sha1, &format!("{nonce}{created}{password}")));
    Ok(format!(
        "UsernameToken Username=\"{username}\", PasswordDigest=\"{digest}\", Nonce=\"{nonce}\", Created=\"{created}\""
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(challenge: &str, password: &str, uri: &str, cnonce: &str) -> String {
        let challenge = Challenge::parse(challenge).unwrap();
        let answer = challenge.answer(("Mufasa", password), "GET", uri, cnonce);
        fields(answer.strip_prefix("Digest ").unwrap())["response"].clone()
    }

    #[test]
    fn the_examples_of_the_standards() {
        let old = "Digest realm=\"testrealm@host.com\", qop=\"auth,auth-int\", nonce=\"dcd98b7102dd2f0e8b11d0f600bfb0c093\", opaque=\"5ccc069c403ebaf9f0171e9517f40e41\"";
        assert_eq!(
            response(old, "Circle Of Life", "/dir/index.html", "0a4f113b"),
            "6629fae49393a05397450978507c4ef1"
        );
        for (algorithm, expected) in [
            ("MD5", "8ca523f5e9506fed4657c9700eebdbec"),
            (
                "SHA-256",
                "753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1",
            ),
        ] {
            let new = format!(
                "digest realm=\"http-auth@example.org\", qop=\"auth, auth-int\", algorithm={algorithm}, nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\""
            );
            let cnonce = "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ";
            let text = response(&new, "Circle of Life", "/dir/index.html", cnonce);
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn the_form_of_the_answer() {
        let answer = |challenge: &str| {
            Challenge::parse(challenge)
                .unwrap()
                .answer(("a\"b", "p"), "GET", "/x", "c")
        };
        let secret = hex(Hash::Md5, "a\"b:r, \\\"s:p");
        let request = hex(Hash::Md5, "GET:/x");
        let plain = hex(Hash::Md5, &format!("{secret}:n:{request}"));
        assert_eq!(
            answer("Digest realm=\"r, \\\"s\",nonce=n"),
            format!(
                "Digest username=\"a\\\"b\", realm=\"r, \\\"s\", nonce=\"n\", uri=\"/x\", response=\"{plain}\""
            )
        );
        let secret = hex(Hash::Md5, "a\"b:r:p");
        let secret = hex(Hash::Md5, &format!("{secret}:n:c"));
        let session = hex(Hash::Md5, &format!("{secret}:n:{request}"));
        let text = answer("Digest realm=r, nonce=n, algorithm=MD5-sess, opaque=\"o\"");
        let end = format!("response=\"{session}\", algorithm=MD5-sess, cnonce=\"c\", opaque=\"o\"");
        assert!(text.ends_with(&end), "{text}");
    }

    #[test]
    fn challenges_that_tern_cannot_answer() {
        for header in [
            "",
            "Digest",
            "Basic realm=\"a\"",
            "Digest realm=\"a\"",
            "Digest nonce=\"a\"",
            "Digest realm=a, nonce=b, algorithm=SHA-512-256",
            "Digest realm=a, nonce=b, qop=\"auth-int\"",
            "Digest realm=\"",
        ] {
            assert_eq!(Challenge::parse(header), None, "{header}");
        }
    }
}
