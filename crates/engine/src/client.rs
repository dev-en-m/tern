use std::fs;
use std::path::{Path, PathBuf};

use reqwest::blocking::{Client, ClientBuilder};
use reqwest::{Certificate, Identity, Proxy, Url};
use serde_json::Value;

use crate::{EngineError, NESTING, Options, certificate, component, each_string, replace};

const PROXY_PROTOCOLS: &[&str] = &["http", "https", "socks4", "socks4a", "socks5", "socks5h"];

#[derive(Debug, Clone, Default)]
pub struct Tls {
    pub ca_certificate: Option<PathBuf>,
    pub insecure: bool,
}

fn error(message: impl Into<String>) -> EngineError {
    EngineError::Network(message.into())
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.trim().to_string(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

fn is_true(value: &Value) -> bool {
    value.as_bool() == Some(true)
}

fn bypass(rules: &str, url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    rules
        .split([',', ';', ' ', '\t', '\n'])
        .filter(|rule| !rule.is_empty())
        .any(|rule| {
            let (rule, port) = match rule.rsplit_once(':') {
                Some((name, port)) if port.parse::<u16>().is_ok() => (name, port.parse().ok()),
                _ => (rule, None),
            };
            if port.is_some() && port != url.port_or_known_default() {
                return false;
            }
            match rule.strip_prefix('*') {
                Some(end) => host.ends_with(end),
                None if rule.starts_with('.') => host.ends_with(rule),
                None => host == rule,
            }
        })
}

fn proxy(config: &Value) -> Result<Proxy, EngineError> {
    let host = text(&config["hostname"]);
    if host.is_empty() {
        return Err(error("The proxy has no host name."));
    }
    let protocol = match text(&config["protocol"]) {
        protocol if protocol.is_empty() => "http".to_string(),
        protocol => protocol,
    };
    if !PROXY_PROTOCOLS.contains(&protocol.as_str()) {
        return Err(error(format!(
            "The proxy protocol is not supported: {protocol}"
        )));
    }
    let auth = &config["auth"];
    let username = text(&auth["username"]);
    let credentials = if is_true(&auth["disabled"]) || username.is_empty() {
        String::new()
    } else {
        let password = auth["password"].as_str().unwrap_or_default();
        format!("{}:{}@", component(&username), component(password))
    };
    let port = match text(&config["port"]) {
        port if port.is_empty() => port,
        port => format!(":{port}"),
    };
    let address = Url::parse(&format!("{protocol}://{credentials}{host}{port}"))
        .map_err(|_| error(format!("The proxy address is not valid: {host}")))?;
    let rules = text(&config["bypassProxy"]);
    Ok(Proxy::custom(move |url| {
        (!bypass(&rules, url)).then(|| address.clone())
    }))
}

fn matches(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((start, rest)) => text.strip_prefix(start).is_some_and(|text| {
            (0..=text.len())
                .filter(|i| text.is_char_boundary(*i))
                .any(|i| matches(rest, &text[i..]))
        }),
    }
}

fn read(path: PathBuf) -> Result<Vec<u8>, EngineError> {
    fs::read(&path).map_err(|_| EngineError::FileNotFound(path))
}

fn unreadable(path: &Path) -> EngineError {
    error(format!(
        "Tern cannot read {}. Check the file and the passphrase.",
        path.display()
    ))
}

fn identity(entry: &Value, base_dir: &Path) -> Result<Identity, EngineError> {
    let passphrase = entry["passphrase"].as_str().unwrap_or_default();
    if entry["type"] == "pkcs12" {
        let path = base_dir.join(text(&entry["pkcs12FilePath"]));
        return certificate::pkcs12_to_pem(&read(path.clone())?, passphrase)
            .and_then(|pem| Identity::from_pem(&pem).ok())
            .ok_or_else(|| unreadable(&path));
    }
    let mut pem = read(base_dir.join(text(&entry["certificateFilePath"])))?;
    let path = base_dir.join(text(&entry["privateKeyFilePath"]));
    let mut key = read(path.clone())?;
    if String::from_utf8_lossy(&key).contains("ENCRYPTED") {
        key = certificate::decrypt_key(&key, passphrase).ok_or_else(|| unreadable(&path))?;
    }
    pem.push(b'\n');
    pem.extend(key);
    Identity::from_pem(&pem).map_err(|_| {
        error(format!(
            "The client certificate for {} is not valid. Tern needs a PEM certificate and a PEM key.",
            text(&entry["domain"])
        ))
    })
}

fn client_certificate<'a>(config: &'a Value, url: &Url) -> Option<&'a Value> {
    let host = url.host_str()?;
    let with_port = format!("{host}:{}", url.port_or_known_default()?);
    config["clientCertificates"]
        .as_array()?
        .iter()
        .filter(|entry| url.scheme() == "https" && !is_true(&entry["disabled"]))
        .find(|entry| {
            let domain = text(&entry["domain"]).to_lowercase();
            matches(&domain, host) || matches(&domain, &with_port)
        })
}

pub(crate) fn client(
    url: &str,
    base_dir: &Path,
    options: &Options,
) -> Result<ClientBuilder, EngineError> {
    let mut config = options.config.clone();
    each_string(&mut config, &mut |text| {
        *text = replace(text, &options.variables, NESTING);
    });
    let mut builder = Client::builder()
        .referer(false)
        .timeout(options.timeout)
        .tls_danger_accept_invalid_certs(options.tls.insecure);
    let settings = &config["proxy"];
    if is_true(&settings["disabled"]) {
        builder = builder.no_proxy();
    } else if settings.is_object() && !is_true(&settings["inherit"]) {
        builder = builder.proxy(proxy(&settings["config"])?);
    }
    if let Some(path) = &options.tls.ca_certificate {
        let certificates = Certificate::from_pem_bundle(&read(path.clone())?)
            .ok()
            .filter(|list| !list.is_empty())
            .ok_or_else(|| error(format!("{} has no PEM certificate.", path.display())))?;
        builder = builder.tls_certs_merge(certificates);
    }
    if let Some(entry) = Url::parse(url)
        .ok()
        .as_ref()
        .and_then(|url| client_certificate(&config, url))
    {
        builder = builder.identity(identity(entry, base_dir)?);
    }
    Ok(builder)
}
