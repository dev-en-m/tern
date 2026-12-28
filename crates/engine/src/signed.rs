use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use aws_lc_rs::{digest, hmac};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use collection::{Auth, AuthField, AwsV4, EdgeGrid, HttpDetails};
use reqwest::Url;
use reqwest::blocking::Request;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue};

use crate::{EngineError, component, dynamic, oauth1, request_error, target};

const AWS: &str = "AWS4-HMAC-SHA256";
const DATE: HeaderName = HeaderName::from_static("x-amz-date");
const TOKEN: HeaderName = HeaderName::from_static("x-amz-security-token");
const CONTENT_HASH: HeaderName = HeaderName::from_static("x-amz-content-sha256");
const NOT_SIGNED: [&str; 7] = [
    "authorization",
    "connection",
    "content-length",
    "expect",
    "range",
    "user-agent",
    "x-amzn-trace-id",
];
const MAX_BODY: usize = 131_072;

struct Keys {
    id: String,
    secret: String,
    token: Option<String>,
}

pub fn filled(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|text| !text.is_empty())
}

pub fn aws_files(variable: impl Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    [
        ("AWS_SHARED_CREDENTIALS_FILE", "credentials"),
        ("AWS_CONFIG_FILE", "config"),
    ]
    .into_iter()
    .filter_map(|(name, file)| {
        variable(name)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(variable("HOME")?).join(".aws").join(file)))
    })
    .collect()
}

fn profile(name: &str, files: &[PathBuf]) -> Result<Keys, EngineError> {
    files
        .iter()
        .filter_map(|path| profile_keys(name, &std::fs::read_to_string(path).ok()?))
        .next()
        .ok_or_else(|| {
            EngineError::Auth(format!(
                "Tern found no access key for the AWS profile {name}."
            ))
        })
}

fn profile_keys(name: &str, text: &str) -> Option<Keys> {
    let mut found = BTreeMap::new();
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.split(']').next()) {
            let section = section.trim();
            inside = section.strip_prefix("profile ").unwrap_or(section).trim() == name;
        } else if inside && let Some((key, value)) = line.split_once('=') {
            found.insert(key.trim().to_lowercase(), value.trim().to_string());
        }
    }
    Some(Keys {
        id: found.remove("aws_access_key_id")?,
        secret: found.remove("aws_secret_access_key")?,
        token: found.remove("aws_session_token"),
    })
}

pub fn command_keys(config: &AwsV4) -> Option<(&str, &str, Option<&str>)> {
    if filled(&config.profile_name).is_some() {
        return None;
    }
    Some((
        filled(&config.access_key_id)?,
        filled(&config.secret_access_key)?,
        filled(&config.session_token),
    ))
}

pub fn is_signed(http: &HttpDetails) -> bool {
    match &http.auth {
        Some(AuthField::Known(Auth::Awsv4(config))) => {
            filled(&config.profile_name).is_some() || command_keys(config).is_some()
        }
        Some(AuthField::Known(Auth::EdgeGrid(_) | Auth::Oauth1(_))) => true,
        _ => false,
    }
}

pub fn sign(
    http: &HttpDetails,
    request: &mut Request,
    base_dir: &Path,
    aws_files: &[PathBuf],
) -> Result<(), EngineError> {
    let answer = match &http.auth {
        Some(AuthField::Known(Auth::Oauth1(config))) => {
            return oauth1::place(config, request, base_dir);
        }
        Some(AuthField::Known(Auth::EdgeGrid(config))) => edgegrid(config, request)?,
        Some(AuthField::Known(Auth::Awsv4(config))) => {
            let keys = match filled(&config.profile_name) {
                Some(name) => Some(profile(name, aws_files)?),
                None => command_keys(config).map(|(id, secret, token)| Keys {
                    id: id.into(),
                    secret: secret.into(),
                    token: token.map(String::from),
                }),
            };
            let Some(keys) = keys else { return Ok(()) };
            aws(config, &keys, request)?
        }
        _ => return Ok(()),
    };
    insert(request.headers_mut(), AUTHORIZATION, &answer)
}

pub fn body_of(request: &mut Request) -> Result<Vec<u8>, EngineError> {
    match request.body_mut() {
        Some(body) => Ok(body.buffer().map_err(request_error)?.to_vec()),
        None => Ok(Vec::new()),
    }
}

pub fn insert(headers: &mut HeaderMap, name: HeaderName, value: &str) -> Result<(), EngineError> {
    let value = HeaderValue::from_str(value)
        .map_err(|_| EngineError::Auth(format!("The value of the header {name} is not valid.")))?;
    headers.insert(name, value);
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256(data: &[u8]) -> digest::Digest {
    digest::digest(&digest::SHA256, data)
}

fn hmac256(key: &[u8], text: &str) -> hmac::Tag {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), text.as_bytes())
}

pub fn host_of(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.into(),
    }
}

fn one_line(value: &HeaderValue) -> String {
    let text = String::from_utf8_lossy(value.as_bytes()).into_owned();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn scope_of(host: &str) -> (&str, &str) {
    let host = host.strip_suffix(".cn").unwrap_or(host);
    let Some(name) = host.strip_suffix(".amazonaws.com") else {
        return ("", "");
    };
    let mut parts = name.rsplit('.');
    let last = parts.next().unwrap_or_default();
    let Some(before) = parts.next() else {
        return match last.strip_prefix("s3-") {
            Some(region) => ("s3", region),
            None => (last, ""),
        };
    };
    match (before, last) {
        (region, "es" | "aoss") => (last, region),
        (_, "s3") => ("s3", ""),
        _ => match last.strip_prefix("s3-") {
            Some(region) => ("s3", region),
            None => (before, last),
        },
    }
}

pub fn aws_scope(config: &AwsV4, url: &Url) -> (String, String) {
    let (service, region) = scope_of(url.host_str().unwrap_or_default());
    let service = match filled(&config.service).unwrap_or(service) {
        "email" => "ses",
        service => service,
    };
    let region = filled(&config.region).unwrap_or(match region {
        "" => "us-east-1",
        region => region,
    });
    (service.into(), region.into())
}

fn decoded(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let code = text
            .get(index + 1..index + 3)
            .and_then(|code| u8::from_str_radix(code, 16).ok());
        match (bytes[index], code) {
            (b'%', Some(byte)) => {
                out.push(byte);
                index += 2;
            }
            (b'+', _) => out.push(b' '),
            (byte, _) => out.push(byte),
        }
        index += 1;
    }
    out
}

fn canonical_path(path: &str, s3: bool) -> String {
    let parts: Vec<String> = path
        .split('/')
        .enumerate()
        .filter(|(index, part)| s3 || *index == 0 || !part.is_empty())
        .map(|(_, part)| {
            if s3 {
                component(&String::from_utf8_lossy(&decoded(part)))
            } else {
                component(part)
            }
        })
        .collect();
    let text = parts.join("/");
    if !s3 && path.ends_with('/') {
        text + "/"
    } else {
        text
    }
}

fn aws(config: &AwsV4, keys: &Keys, request: &mut Request) -> Result<String, EngineError> {
    let body = body_of(request)?;
    let method = request.method().to_string();
    let url = request.url().clone();
    let headers = request.headers_mut();
    let (service, region) = aws_scope(config, &url);
    if let Some(token) = &keys.token
        && !headers.contains_key(TOKEN)
    {
        insert(headers, TOKEN, token)?;
    }
    if !headers.contains_key(DATE) {
        let now = dynamic::iso_timestamp(dynamic::now_ms()).replace(['-', ':'], "");
        let now = now.split('.').next().unwrap_or_default();
        insert(headers, DATE, &format!("{now}Z"))?;
    }
    if service == "s3" && !headers.contains_key(CONTENT_HASH) {
        insert(headers, CONTENT_HASH, &hex(sha256(&body).as_ref()))?;
    }
    let mut signed: BTreeMap<&str, String> = BTreeMap::new();
    for name in headers.keys().map(HeaderName::as_str) {
        if !NOT_SIGNED.contains(&name) {
            let values: Vec<String> = headers.get_all(name).iter().map(one_line).collect();
            signed.insert(name, values.join(","));
        }
    }
    signed.entry("host").or_insert_with(|| host_of(&url));
    let body_hash = match signed.get(CONTENT_HASH.as_str()) {
        Some(hash) => hash.clone(),
        None => hex(sha256(&body).as_ref()),
    };
    let mut query: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(name, _)| !name.is_empty())
        .map(|(name, value)| (component(&name), component(&value)))
        .collect();
    query.sort();
    let query: Vec<String> = query.iter().map(|(n, v)| format!("{n}={v}")).collect();
    let lines: String = signed.iter().map(|(n, v)| format!("{n}:{v}\n")).collect();
    let names = signed.keys().copied().collect::<Vec<_>>().join(";");
    let path = canonical_path(url.path(), service == "s3");
    let query = query.join("&");
    let canonical = format!("{method}\n{path}\n{query}\n{lines}\n{names}\n{body_hash}");

    let time = &signed[DATE.as_str()];
    let day = time.get(..8).unwrap_or(time);
    let scope = format!("{day}/{region}/{service}/aws4_request");
    let hash = hex(sha256(canonical.as_bytes()).as_ref());
    let mut key = hmac256(format!("AWS4{}", keys.secret).as_bytes(), day);
    for part in [region.as_str(), &service, "aws4_request"] {
        key = hmac256(key.as_ref(), part);
    }
    let signature = hmac256(key.as_ref(), &format!("{AWS}\n{time}\n{scope}\n{hash}"));
    Ok(format!(
        "{AWS} Credential={}/{scope}, SignedHeaders={names}, Signature={}",
        keys.id,
        hex(signature.as_ref())
    ))
}

fn edgegrid(config: &EdgeGrid, request: &mut Request) -> Result<String, EngineError> {
    let body = body_of(request)?;
    let method = request.method().as_str();
    let url = request.url();
    let (Some(access), Some(client), Some(secret)) = (
        filled(&config.access_token),
        filled(&config.client_token),
        filled(&config.client_secret),
    ) else {
        return Err(EngineError::Auth(
            "Akamai EdgeGrid needs an access token, a client token and a client secret.".into(),
        ));
    };
    let base = match filled(&config.base_url).map(str::trim) {
        Some(text) => {
            let text = if text.contains("://") {
                text.to_string()
            } else {
                format!("{}://{text}", url.scheme())
            };
            Url::parse(&text).map_err(|e| EngineError::BadUrl(format!("{text} ({e})")))?
        }
        None => url.clone(),
    };
    let time = match filled(&config.timestamp) {
        Some(time) => time.to_string(),
        None => {
            let now = dynamic::iso_timestamp(dynamic::now_ms()).replace('-', "");
            format!("{}+0000", now.split('.').next().unwrap_or_default())
        }
    };
    let nonce = filled(&config.nonce).map_or_else(dynamic::uuid, String::from);
    let limit = match &config.max_body_size {
        Some(size) => size.as_u64().unwrap_or(0) as usize,
        None => 0,
    };
    let limit = if limit == 0 { MAX_BODY } else { limit };
    let hash = if method == "POST" && !body.is_empty() {
        STANDARD.encode(sha256(&body[..body.len().min(limit)]))
    } else {
        String::new()
    };
    let signed: Vec<String> = filled(&config.headers_to_sign)
        .unwrap_or_default()
        .split(',')
        .filter_map(|name| {
            let name = name.trim().to_lowercase();
            let value = one_line(request.headers().get(&name)?);
            Some(format!("{name}:{value}"))
        })
        .collect();
    let answer = format!(
        "EG1-HMAC-SHA256 client_token={client};access_token={access};timestamp={time};nonce={nonce};"
    );
    let text = [
        method,
        base.scheme(),
        &host_of(&base),
        &target(url),
        &signed.join("\t"),
        &hash,
        &answer,
    ]
    .join("\t");
    let key = STANDARD.encode(hmac256(secret.as_bytes(), &time));
    let signature = STANDARD.encode(hmac256(key.as_bytes(), &text));
    Ok(format!("{answer}signature={signature}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::Method;
    use reqwest::blocking::Client;

    fn signature(
        auth: &str,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> String {
        let http: HttpDetails = serde_saphyr::from_str(&format!("auth: {auth}")).unwrap();
        let method = Method::from_bytes(method.as_bytes()).unwrap();
        let mut request = Client::new().request(method, url).body(body.to_string());
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let mut request = request.build().unwrap();
        sign(&http, &mut request, Path::new("."), &[]).unwrap();
        request.headers()[AUTHORIZATION].to_str().unwrap().into()
    }

    fn aws_signature(
        more: &str,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> String {
        let auth = format!(
            "{{type: awsv4, accessKeyId: AKIDEXAMPLE, secretAccessKey: wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY{more}}}"
        );
        let mut all = vec![("x-amz-date", "20150830T123600Z")];
        all.extend(headers);
        signature(&auth, method, url, &all, body)
    }

    #[test]
    fn aws_signatures_of_the_reference_library() {
        let more = ", region: us-east-1, service: service";
        let host = "https://example.amazonaws.com";
        let start = "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1";
        assert_eq!(
            aws_signature(more, "GET", &format!("{host}/"), &[("user-agent", "x")], ""),
            format!(
                "{start}/service/aws4_request, SignedHeaders=host;x-amz-date, Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
            )
        );
        let url = format!("{host}/a%20b//c/?b=2&a=x%2Fy&a=1+2&flag");
        assert_eq!(
            aws_signature(more, "GET", &url, &[("X-Two", "  a   b ")], ""),
            format!(
                "{start}/service/aws4_request, SignedHeaders=host;x-amz-date;x-two, Signature=2a04c0a541eddcad0e505980b65210c4c1514785f81d6fa4188649dffabafa94"
            )
        );
        let json = [("content-type", "application/json")];
        assert_eq!(
            aws_signature(
                &format!("{more}, sessionToken: TOKEN"),
                "POST",
                &format!("{host}/p"),
                &json,
                "{\"a\":1}"
            ),
            format!(
                "{start}/service/aws4_request, SignedHeaders=content-type;host;x-amz-date;x-amz-security-token, Signature=bf8a9c002ac25c05c99d91ea4d0e4130e0e4f7cf16ecfb587b74390e5aa7e729"
            )
        );
        assert_eq!(
            aws_signature(", service: email", "GET", "http://localhost:8080/", &[], ""),
            format!(
                "{start}/ses/aws4_request, SignedHeaders=host;x-amz-date, Signature=5c8c4019bd618fcf327c0dbbc67b313c5268bbda27b97911a431ea074080b9a7"
            )
        );
        let url = "https://bucket.s3.us-west-2.amazonaws.com/a%20b//k(1).txt?x=1";
        assert_eq!(
            aws_signature("", "PUT", url, &[("content-type", "text/plain")], "data"),
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-west-2/s3/aws4_request, SignedHeaders=content-type;host;x-amz-content-sha256;x-amz-date, Signature=d33b9088a35077fc1f348b4df1f89773e25fa06fa104062e62e39e7cfe703f5d"
        );
    }

    #[test]
    fn service_and_region_come_from_the_host() {
        for (host, service, region) in [
            ("s3.amazonaws.com", "s3", "us-east-1"),
            ("bucket.s3.amazonaws.com", "s3", "us-east-1"),
            ("s3-eu-west-1.amazonaws.com", "s3", "eu-west-1"),
            ("b.s3-eu-west-1.amazonaws.com", "s3", "eu-west-1"),
            ("search-x.us-east-1.es.amazonaws.com", "es", "us-east-1"),
            (
                "id.execute-api.eu-west-1.amazonaws.com",
                "execute-api",
                "eu-west-1",
            ),
            ("iam.amazonaws.com", "iam", "us-east-1"),
            ("sqs.cn-north-1.amazonaws.com.cn", "sqs", "cn-north-1"),
            ("example.com", "", "us-east-1"),
        ] {
            let url = Url::parse(&format!("https://{host}/")).unwrap();
            let expected = (service.to_string(), region.to_string());
            assert_eq!(aws_scope(&AwsV4::default(), &url), expected, "{host}");
        }
    }

    #[test]
    fn encoded_text_is_decoded() {
        assert_eq!(decoded("a+b%2Fc%zz%"), b"a b/c%zz%");
        assert_eq!(decoded("%é1"), "%é1".as_bytes());
    }

    #[test]
    fn edgegrid_signatures_of_akamai() {
        let host = "https://akaa-baseurl-xxxxxxxxxxx-xxxxxxxxxxxxx.luna.akamaiapis.net";
        let auth = |more: &str| {
            format!(
                "{{type: akamai-edgegrid, clientToken: akab-client-token-xxx-xxxxxxxxxxxxxxxx, accessToken: akab-access-token-xxx-xxxxxxxxxxxxxxxx, clientSecret: xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx=, nonce: nonce-xx-xxxx-xxxx-xxxx-xxxxxxxxxxxx, timestamp: '20140321T19:34:21+0000'{more}}}"
            )
        };
        let check = |more: &str,
                     method: &str,
                     path: &str,
                     headers: &[(&str, &str)],
                     body: &str,
                     expected: &str| {
            let text = signature(&auth(more), method, &format!("{host}{path}"), headers, body);
            assert_eq!(text.split("signature=").nth(1), Some(expected), "{path}");
        };
        check(
            "",
            "GET",
            "/",
            &[],
            "",
            "tL+y4hxyHxgWVD30X3pWnGKHcPzmrIF+LThiAOhMxYU=",
        );
        check(
            "",
            "GET",
            "/testapi/v1/t1?p1=1&p2=2",
            &[],
            "",
            "hKDH1UlnQySSHjvIcZpDMbQHihTQ0XyVAKZaApabdeA=",
        );
        check(
            "",
            "POST",
            "/testapi/v1/t3",
            &[],
            "datadatadatadatadatadatadatadata",
            "hXm4iCxtpN22m4cbZb4lVLW5rhX8Ca82vCFqXzSTPe4=",
        );
        check(
            "",
            "POST",
            "/testapi/v1/t6",
            &[],
            "",
            "1gEDxeQGD5GovIkJJGcBaKnZ+VaPtrc4qBUHixjsPCQ=",
        );
        check(
            "",
            "PUT",
            "/testapi/v1/t6",
            &[],
            "PPPPPPPPPPPPPPPPPPPPPPPPPPPPPPP",
            "GNBWEYSEWOLtu+7dD52da2C39aX/Jchpon3K/AmBqBU=",
        );
        let signed = ", headersToSign: 'X-Test1,X-Test2,X-Test3', maxBodySize: 2048";
        let spaces = [("X-Test1", "\"     test-header-with-spaces     \"")];
        check(
            signed,
            "GET",
            "/testapi/v1/t4",
            &spaces,
            "",
            "ucq2AbjCNtobHfCTuS38fdkl5UDdWHZhQX46fYR8CqI=",
        );
        let many = [
            ("X-Test2", "t2"),
            ("X-Test1", "t1"),
            ("X-Test3", "t3"),
            ("X-Extra", "no"),
        ];
        check(
            signed,
            "GET",
            "/testapi/v1/t5",
            &many,
            "",
            "Knd/jc0A5Ghhizjayr0AUUvl2MZjBpS3FDSzvtq4Ixc=",
        );

        let post =
            |more: &str, url: &str, body: &str| signature(&auth(more), "POST", url, &[], body);
        let small = ", maxBodySize: 4";
        assert_eq!(post(small, host, "dataA"), post(small, host, "dataB"));
        assert_ne!(post("", host, "dataA"), post("", host, "dataB"));
        let local = "http://localhost:9999/a?b=1";
        assert_eq!(
            post(&format!(", baseURL: '{host}'"), local, "x"),
            post("", &format!("{host}/a?b=1"), "x")
        );
        assert_eq!(
            post(", baseURL: 'localhost:6000'", local, "x"),
            post("", "http://localhost:6000/a?b=1", "x")
        );
    }

    #[test]
    fn the_places_of_the_aws_files() {
        let files = |values: &[(&str, &str)]| {
            aws_files(|name| {
                let found = values.iter().find(|(n, _)| *n == name);
                found.map(|(_, value)| value.to_string())
            })
        };
        assert!(files(&[]).is_empty());
        let home = ("HOME", "/h");
        let default = [
            PathBuf::from("/h/.aws/credentials"),
            PathBuf::from("/h/.aws/config"),
        ];
        assert_eq!(files(&[home, ("AWS_CONFIG_FILE", "")]), default);
        let own = [
            home,
            ("AWS_SHARED_CREDENTIALS_FILE", "/c"),
            ("AWS_CONFIG_FILE", "/d"),
        ];
        assert_eq!(files(&own), [PathBuf::from("/c"), PathBuf::from("/d")]);
    }
}
