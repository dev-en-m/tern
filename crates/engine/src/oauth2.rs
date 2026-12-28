use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use collection::{
    Auth, AuthField, CredentialPlacement, HttpDetails, OAuth2, OAuth2Flow, Placement,
    TokenPlacement,
};
use serde_json::Value;

use crate::client::client;
use crate::{EngineError, Options, request_error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenState {
    Missing,
    Valid,
    Expired,
}

pub(crate) struct Token {
    pub access: String,
    pub refresh: Option<String>,
    pub expires: Option<Instant>,
}

static TOKENS: LazyLock<Mutex<BTreeMap<String, Token>>> = LazyLock::new(Default::default);

fn key(config: &OAuth2) -> String {
    let credentials = config.credentials.clone().unwrap_or_default();
    let owner = config.resource_owner.clone().unwrap_or_default();
    format!(
        "{:?}|{:?}|{:?}|{:?}|{:?}",
        config.flow,
        config.authorization_url,
        config.access_token_url,
        credentials.client_id,
        owner.username
    )
}

pub(crate) fn expires_at(seconds: u64) -> Option<Instant> {
    Instant::now().checked_add(Duration::from_secs(seconds))
}

fn expired(token: &Token) -> bool {
    token.expires.is_some_and(|at| at <= Instant::now())
}

pub(crate) fn error(message: impl Into<String>) -> EngineError {
    EngineError::OAuth2(message.into())
}

pub fn token_state(config: &OAuth2) -> TokenState {
    match TOKENS.lock().unwrap().get(&key(config)) {
        None => TokenState::Missing,
        Some(token) if expired(token) => TokenState::Expired,
        Some(_) => TokenState::Valid,
    }
}

pub fn clear_token(config: &OAuth2) {
    TOKENS.lock().unwrap().remove(&key(config));
}

pub fn get_token(config: &OAuth2, base_dir: &Path, options: &Options) -> Result<(), EngineError> {
    fetch_new(config, base_dir, options).map(drop)
}

pub(crate) fn store(config: &OAuth2, token: Token) -> String {
    let access = token.access.clone();
    TOKENS.lock().unwrap().insert(key(config), token);
    access
}

fn fetch_new(config: &OAuth2, base_dir: &Path, options: &Options) -> Result<String, EngineError> {
    let form = match config.flow {
        OAuth2Flow::AuthorizationCode | OAuth2Flow::Implicit => {
            return Err(error(
                "There is no token, and this flow needs a browser. Select Get token in the Auth tab.",
            ));
        }
        OAuth2Flow::ClientCredentials => vec![("grant_type", "client_credentials".into())],
        OAuth2Flow::ResourceOwnerPasswordCredentials => {
            let owner = config.resource_owner.clone().unwrap_or_default();
            vec![
                ("grant_type", "password".into()),
                ("username", owner.username.unwrap_or_default()),
                ("password", owner.password.unwrap_or_default()),
            ]
        }
    };
    let token = request(
        config,
        form,
        config.access_token_url.as_deref(),
        base_dir,
        options,
    )?;
    Ok(store(config, token))
}

fn access_token(
    config: &OAuth2,
    base_dir: &Path,
    options: &Options,
) -> Result<String, EngineError> {
    let current = TOKENS
        .lock()
        .unwrap()
        .get(&key(config))
        .map(|t| (t.access.clone(), t.refresh.clone(), expired(t)));
    let settings = config.settings.clone().unwrap_or_default();
    match current {
        Some((access, _, false)) => return Ok(access),
        Some((_, Some(refresh), true)) if settings.auto_refresh_token != Some(false) => {
            let url = config
                .refresh_token_url
                .as_deref()
                .or(config.access_token_url.as_deref());
            let form = vec![
                ("grant_type", "refresh_token".into()),
                ("refresh_token", refresh),
            ];
            let token = request(config, form, url, base_dir, options)?;
            return Ok(store(config, token));
        }
        _ => {}
    }
    if settings.auto_fetch_token == Some(false) {
        return Err(error(
            "There is no token. Select Get token in the Auth tab.",
        ));
    }
    fetch_new(config, base_dir, options)
}

pub(crate) fn request(
    config: &OAuth2,
    mut form: Vec<(&str, String)>,
    url: Option<&str>,
    base_dir: &Path,
    options: &Options,
) -> Result<Token, EngineError> {
    let url = url
        .filter(|u| !u.is_empty())
        .ok_or_else(|| error("The access token URL is empty."))?;
    let in_browser = config.flow == OAuth2Flow::AuthorizationCode;
    if let Some(scope) = config
        .scope
        .clone()
        .filter(|s| !s.is_empty() && !in_browser)
    {
        form.push(("scope", scope));
    }
    let credentials = config.credentials.clone().unwrap_or_default();
    let id = credentials.client_id.unwrap_or_default();
    let secret = credentials.client_secret.unwrap_or_default();
    let (status, body) = client(url, base_dir, options)?
        .build()
        .and_then(|client| {
            let request = client.post(url);
            let request = if in_browser && secret.is_empty() {
                form.push(("client_id", id));
                request
            } else if credentials.placement == Some(CredentialPlacement::Body) {
                form.push(("client_id", id));
                form.push(("client_secret", secret));
                request
            } else {
                request.basic_auth(id, Some(secret))
            };
            let response = request
                .header("accept", "application/json")
                .form(&form)
                .send()?;
            Ok((response.status(), response.text()?))
        })
        .map_err(request_error)?;
    if !status.is_success() {
        return Err(error(format!(
            "The token request failed with status {}: {body}",
            status.as_u16()
        )));
    }
    let json: Value = serde_json::from_str(&body).unwrap_or_default();
    let access = json["access_token"]
        .as_str()
        .ok_or_else(|| error("The token response has no access_token."))?;
    Ok(Token {
        access: access.into(),
        refresh: json["refresh_token"].as_str().map(Into::into),
        expires: json["expires_in"].as_u64().and_then(expires_at),
    })
}

pub(crate) fn authorize(
    http: &mut HttpDetails,
    base_dir: &Path,
    options: &Options,
) -> Result<(), EngineError> {
    if let Some(AuthField::Known(Auth::Oauth2(config))) = &http.auth {
        let token = access_token(config, base_dir, options)?;
        place_token(http, &token);
    }
    Ok(())
}

pub(crate) fn place_token(http: &mut HttpDetails, token: &str) {
    let Some(AuthField::Known(Auth::Oauth2(config))) = &http.auth else {
        return;
    };
    let placement = config
        .token_config
        .as_ref()
        .and_then(|c| c.placement.clone())
        .unwrap_or(TokenPlacement::Header("Bearer".into()));
    let (key, value, placement) = match placement {
        TokenPlacement::Query(name) => (name, token.to_string(), Placement::Query),
        TokenPlacement::Header(prefix) => (
            "Authorization".into(),
            format!("{prefix} {token}").trim_start().to_string(),
            Placement::Header,
        ),
    };
    http.auth = Some(AuthField::Known(Auth::Apikey {
        key: Some(key),
        value: Some(value),
        placement: Some(placement),
    }));
}
