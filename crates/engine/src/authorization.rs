use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use aws_lc_rs::{digest, rand};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use collection::OAuth2;
use reqwest::Url;

use crate::oauth2::{error, request, store};
use crate::{EngineError, Options};

const REQUEST_LIMIT: usize = 16 * 1024;

pub struct Authorization {
    pub url: String,
    listener: TcpListener,
    callback: Url,
    state: String,
    verifier: Option<String>,
}

pub(crate) fn random() -> Result<String, EngineError> {
    let mut bytes = [0; 32];
    rand::fill(&mut bytes)
        .map_err(|_| EngineError::Request("The system gave no random data.".into()))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub fn code_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, verifier.as_bytes()))
}

fn callback_url(config: &OAuth2) -> Option<(Url, u16)> {
    let url = Url::parse(config.callback_url.as_deref()?).ok()?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1"));
    let port = url.port().filter(|_| local && url.scheme() == "http")?;
    Some((url, port))
}

pub fn start_authorization(config: &OAuth2) -> Result<Authorization, EngineError> {
    let mut url = Url::parse(config.authorization_url.as_deref().unwrap_or_default())
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .ok_or_else(|| error("The authorization URL must be an http or https address."))?;
    let (callback, port) = callback_url(config).ok_or_else(|| {
        error(
            "Tern needs a local callback URL with a port, for example http://localhost:9876/callback. Register the same URL with the provider.",
        )
    })?;
    let pkce = config.pkce.clone().unwrap_or_default();
    let method = pkce.method.unwrap_or_else(|| "S256".into());
    let verifier = match pkce.disabled {
        Some(true) => None,
        _ => Some(random()?),
    };
    let state = match config.state.clone().filter(|state| !state.is_empty()) {
        Some(state) => state,
        None => random()?,
    };
    {
        let mut query = url.query_pairs_mut();
        let client = config.credentials.clone().unwrap_or_default().client_id;
        query
            .append_pair("response_type", "code")
            .append_pair("client_id", &client.unwrap_or_default())
            .append_pair(
                "redirect_uri",
                config.callback_url.as_deref().unwrap_or_default(),
            );
        if let Some(scope) = config.scope.as_deref().filter(|scope| !scope.is_empty()) {
            query.append_pair("scope", scope);
        }
        query.append_pair("state", &state);
        if let Some(verifier) = &verifier {
            let challenge = match method.as_str() {
                "S256" => code_challenge(verifier),
                "plain" => verifier.clone(),
                other => {
                    return Err(error(format!("The PKCE method is not supported: {other}")));
                }
            };
            query
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", &method);
        }
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
        .map_err(|e| error(format!("Could not listen on port {port}: {e}")))?;
    Ok(Authorization {
        url: url.into(),
        listener,
        callback,
        state,
        verifier,
    })
}

fn read_target(stream: &mut TcpStream) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    let mut data = Vec::new();
    let mut buffer = [0; 1024];
    while !data.windows(4).any(|end| end == b"\r\n\r\n") && data.len() < REQUEST_LIMIT {
        match stream.read(&mut buffer) {
            Ok(count) if count > 0 => data.extend_from_slice(&buffer[..count]),
            _ => return None,
        }
    }
    let text = String::from_utf8_lossy(&data);
    let target = text.strip_prefix("GET ")?.split(' ').next()?;
    Some(target.to_string())
}

fn answer(stream: &mut TcpStream, status: &str, message: &str) {
    let page = format!("<!doctype html><title>Tern</title><p>{message}</p>");
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}",
        page.len()
    );
}

impl Authorization {
    fn code(&self, callback: &Url) -> Result<String, EngineError> {
        let value = |name: &str| {
            callback
                .query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
        };
        if value("state").as_ref() != Some(&self.state) {
            return Err(error(
                "The callback has the wrong state. Tern did not use it.",
            ));
        }
        if let Some(reason) = value("error") {
            let detail = value("error_description")
                .map(|text| format!(". {text}"))
                .unwrap_or_default();
            return Err(error(format!(
                "The provider refused the request: {reason}{detail}"
            )));
        }
        value("code").ok_or_else(|| error("The callback has no code."))
    }

    fn wait(&self, cancel: &AtomicBool, wait: Duration) -> Result<String, EngineError> {
        let start = Instant::now();
        while start.elapsed() < wait {
            if cancel.load(Ordering::Relaxed) {
                return Err(error("You stopped the sign-in."));
            }
            let Ok((mut stream, _)) = self.listener.accept() else {
                thread::sleep(Duration::from_millis(50));
                continue;
            };
            let Some(url) =
                read_target(&mut stream).and_then(|target| self.callback.join(&target).ok())
            else {
                continue;
            };
            if url.path() != self.callback.path() {
                answer(&mut stream, "404 Not Found", "This is not the callback.");
                continue;
            }
            let code = self.code(&url);
            let (status, message) = match &code {
                Ok(_) => ("200 OK", "Go back to Tern. You can close this page."),
                Err(_) => (
                    "400 Bad Request",
                    "The sign-in failed. Go back to Tern to see the reason.",
                ),
            };
            answer(&mut stream, status, message);
            return code;
        }
        Err(error("No callback came from the browser in time."))
    }

    pub fn finish(
        self,
        config: &OAuth2,
        base_dir: &Path,
        options: &Options,
        cancel: &AtomicBool,
        wait: Duration,
    ) -> Result<(), EngineError> {
        let code = self.wait(cancel, wait)?;
        let mut form = vec![
            ("grant_type", "authorization_code".to_string()),
            ("code", code),
            (
                "redirect_uri",
                config.callback_url.clone().unwrap_or_default(),
            ),
        ];
        if let Some(verifier) = self.verifier {
            form.push(("code_verifier", verifier));
        }
        let url = config.access_token_url.as_deref();
        let token = request(config, form, url, base_dir, options)?;
        store(config, token);
        Ok(())
    }
}
