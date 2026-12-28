use std::fs;
use std::path::PathBuf;

use collection::{
    Auth, AuthField, Body, BodyField, CredentialPlacement, GraphqlBody, HttpDetails, LoadError,
    MultipartKind, MultipartValue, OAuth2Flow, ParamKind, Placement, RequestFile, TokenPlacement,
    load_request, save_request,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn request(name: &str) -> RequestFile {
    load_request(&fixture(&format!("requests/{name}"))).unwrap()
}

fn body(name: &str) -> BodyField {
    request(name).http.unwrap().body.unwrap()
}

fn auth(name: &str) -> AuthField {
    request(name).http.unwrap().auth.unwrap()
}

#[test]
fn loads_request_details() {
    let file = request("json-body.yml");
    assert_eq!(
        file.info.as_ref().unwrap().name.as_deref(),
        Some("Create User")
    );
    assert_eq!(file.info.unwrap().seq, Some(2));

    let http = file.http.unwrap();
    assert_eq!(http.method.as_deref(), Some("POST"));
    assert_eq!(
        http.url.as_deref(),
        Some("https://api.example.com/users/:id")
    );
    assert_eq!(http.params.len(), 2);
    assert_eq!(http.params[0].name, "limit");
    assert_eq!(http.params[0].value, "10");
    assert_eq!(http.params[0].kind, ParamKind::Query);
    assert_eq!(http.params[1].kind, ParamKind::Path);
    assert_eq!(http.headers.len(), 2);
    assert_eq!(http.headers[0].name, "Content-Type");
    assert_eq!(http.headers[0].disabled, None);
    assert_eq!(http.headers[1].disabled, Some(true));
}

#[test]
fn loads_each_body_type() {
    match body("json-body.yml") {
        BodyField::Known(Body::Json { data }) => assert_eq!(data, r#"{ "name": "John Doe" }"#),
        other => panic!("{other:?}"),
    }
    match body("text-body.yml") {
        BodyField::Known(Body::Text { data }) => assert_eq!(data, "hello world"),
        other => panic!("{other:?}"),
    }
    match body("xml-body.yml") {
        BodyField::Known(Body::Xml { data }) => assert_eq!(data, "<note><to>Tove</to></note>"),
        other => panic!("{other:?}"),
    }
    match body("form-urlencoded-body.yml") {
        BodyField::Known(Body::FormUrlencoded { data }) => {
            assert_eq!(data.len(), 2);
            assert_eq!(
                (data[0].name.as_str(), data[0].value.as_str()),
                ("user", "john")
            );
            assert_eq!(data[1].disabled, Some(true));
        }
        other => panic!("{other:?}"),
    }
    match body("multipart-form-body.yml") {
        BodyField::Known(Body::MultipartForm { data }) => {
            assert_eq!(data.len(), 3);
            assert_eq!(data[0].kind, MultipartKind::Text);
            assert_eq!(data[0].value, MultipartValue::One("My avatar".into()));
            assert_eq!(data[1].kind, MultipartKind::File);
            assert_eq!(data[1].content_type.as_deref(), Some("image/png"));
            assert_eq!(
                data[2].value,
                MultipartValue::Many(vec!["files/a.txt".into(), "files/b.txt".into()])
            );
            assert_eq!(data[2].disabled, Some(false));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn loads_each_auth_type() {
    match auth("text-body.yml") {
        AuthField::Known(Auth::Basic { username, password }) => {
            assert_eq!(username.as_deref(), Some("admin"));
            assert_eq!(password.as_deref(), Some("secret"));
        }
        other => panic!("{other:?}"),
    }
    match auth("json-body.yml") {
        AuthField::Known(Auth::Bearer { token }) => assert_eq!(token.as_deref(), Some("abc123")),
        other => panic!("{other:?}"),
    }
    match auth("xml-body.yml") {
        AuthField::Known(Auth::Apikey {
            key,
            value,
            placement,
        }) => {
            assert_eq!(key.as_deref(), Some("x-api-key"));
            assert_eq!(value.as_deref(), Some("abc123"));
            assert_eq!(placement, Some(Placement::Header));
        }
        other => panic!("{other:?}"),
    }
    match auth("form-urlencoded-body.yml") {
        AuthField::Known(Auth::Apikey { placement, .. }) => {
            assert_eq!(placement, Some(Placement::Query))
        }
        other => panic!("{other:?}"),
    }
    match auth("multipart-form-body.yml") {
        AuthField::Keyword(word) => assert_eq!(word, "inherit"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn unknown_auth_does_not_fail() {
    let auth: AuthField = serde_saphyr::from_str("type: oauth2\nflow: device\n").unwrap();
    match auth {
        AuthField::Unsupported(value) => assert_eq!(value["flow"], "device"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn oauth2_implicit() {
    let AuthField::Known(Auth::Oauth2(config)) = auth("oauth2-implicit.yml") else {
        panic!("not oauth2");
    };
    assert_eq!(config.flow, OAuth2Flow::Implicit);
    assert_eq!(
        config.authorization_url.as_deref(),
        Some("https://auth.example.com/authorize")
    );
}

#[test]
fn oauth2_client_credentials_loads() {
    let AuthField::Known(Auth::Oauth2(config)) = auth("oauth2-auth.yml") else {
        panic!("not oauth2");
    };
    assert_eq!(config.flow, OAuth2Flow::ClientCredentials);
    assert_eq!(
        config.access_token_url.as_deref(),
        Some("https://auth.example.com/token")
    );
    let credentials = config.credentials.unwrap();
    assert_eq!(credentials.client_id.as_deref(), Some("id"));
    assert_eq!(credentials.client_secret.as_deref(), Some("secret"));
    assert_eq!(credentials.placement, None);
    assert_eq!(config.settings.unwrap().auto_fetch_token, Some(true));
}

#[test]
fn oauth2_password_loads() {
    let AuthField::Known(Auth::Oauth2(config)) = auth("oauth2-password.yml") else {
        panic!("not oauth2");
    };
    assert_eq!(config.flow, OAuth2Flow::ResourceOwnerPasswordCredentials);
    assert_eq!(
        config.refresh_token_url.as_deref(),
        Some("https://auth.example.com/refresh")
    );
    assert_eq!(
        config.credentials.unwrap().placement,
        Some(CredentialPlacement::Body)
    );
    let owner = config.resource_owner.unwrap();
    assert_eq!(owner.username.as_deref(), Some("ada"));
    assert_eq!(owner.password.as_deref(), Some("pw"));
    assert_eq!(config.scope.as_deref(), Some("read write"));
    assert_eq!(
        config.token_config.unwrap().placement,
        Some(TokenPlacement::Query("token".into()))
    );
    let settings = config.settings.unwrap();
    assert_eq!(settings.auto_fetch_token, Some(false));
    assert_eq!(settings.auto_refresh_token, Some(true));
}

#[test]
fn unknown_body_does_not_fail() {
    let list = "[{title: A, body: {type: new}}, {title: B, body: {type: text, data: x}}]";
    for text in ["{type: new, data: x}", list] {
        let field: BodyField = serde_saphyr::from_str(text).unwrap();
        assert!(matches!(field, BodyField::Unsupported(_)), "{field:?}");
        assert_eq!(field.clone().selected(), Some(field));
    }
}

#[test]
fn request_without_http_loads() {
    let file = request("info-only.yml");
    assert!(file.http.is_none());
    assert_eq!(file.info.unwrap().name.as_deref(), Some("Empty"));
}

#[test]
fn round_trip_keeps_unknown_fields() {
    let dir = fixture("requests");
    let mut count = 0;
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let text = fs::read_to_string(&path).unwrap();
        let original: serde_json::Value = serde_saphyr::from_str(&text).unwrap();
        let yaml = serde_saphyr::to_string(&load_request(&path).unwrap()).unwrap();
        let saved: serde_json::Value = serde_saphyr::from_str(&yaml).unwrap();
        assert_eq!(original, saved, "{}\n{yaml}", path.display());
        count += 1;
    }
    assert_eq!(count, 11);
}

#[test]
fn bad_yaml_gives_parse_error() {
    let path = fixture("broken.yml");
    match load_request(&path) {
        Err(LoadError::Parse { path: p, .. }) => assert_eq!(p, path),
        other => panic!("{other:?}"),
    }
}

#[test]
fn missing_file_gives_io_error() {
    let path = fixture("missing.yml");
    let err = load_request(&path).unwrap_err();
    assert!(matches!(err, LoadError::Io { .. }));
    assert!(err.to_string().contains("missing.yml"));
}

#[test]
fn oauth2_authorization_code_keeps_every_key() {
    let yaml = "type: oauth2\nflow: authorization_code\nauthorizationUrl: https://a/authorize\naccessTokenUrl: https://a/token\ncallbackUrl: http://localhost:9876/callback\nstate: s\npkce:\n  disabled: false\n  method: plain\n  new: 1\nother: 2\n";
    let auth: AuthField = serde_saphyr::from_str(yaml).unwrap();
    let AuthField::Known(Auth::Oauth2(config)) = &auth else {
        panic!("not oauth2");
    };
    assert_eq!(config.flow, OAuth2Flow::AuthorizationCode);
    assert_eq!(
        config.authorization_url.as_deref(),
        Some("https://a/authorize")
    );
    assert_eq!(
        config.callback_url.as_deref(),
        Some("http://localhost:9876/callback")
    );
    assert_eq!(config.state.as_deref(), Some("s"));
    assert_eq!(
        config.pkce.as_ref().unwrap().method.as_deref(),
        Some("plain")
    );
    let before: serde_json::Value = serde_saphyr::from_str(yaml).unwrap();
    assert_eq!(serde_json::to_value(&auth).unwrap(), before);
}

#[test]
fn file_and_sparql_bodies_load_and_save() {
    let sparql = body("sparql-body.yml");
    assert!(matches!(&sparql, BodyField::Known(Body::Sparql { data }) if data.contains("SELECT")));
    let text = "{type: file, data: [{filePath: a.png, contentType: image/png, selected: true, description: d}, {filePath: b, new: 1}]}";
    let field: BodyField = serde_saphyr::from_str(text).unwrap();
    let BodyField::Known(Body::File { data }) = &field else {
        panic!("{field:?}");
    };
    assert_eq!(data[0].file_path, "a.png");
    assert_eq!(data[0].content_type, "image/png");
    assert!(data[0].selected && !data[1].selected);
    assert_eq!(
        serde_json::to_value(&field).unwrap(),
        serde_json::json!({"type": "file", "data": [
            {"filePath": "a.png", "contentType": "image/png", "selected": true, "description": "d"},
            {"filePath": "b", "contentType": "", "selected": false, "new": 1},
        ]})
    );
}

#[test]
fn an_empty_form_has_no_data() {
    for kind in ["form-urlencoded", "multipart-form", "file"] {
        let value = serde_json::json!({ "type": kind });
        let field: BodyField = serde_json::from_value(value.clone()).unwrap();
        assert!(matches!(field, BodyField::Known(_)), "{field:?}");
        assert_eq!(serde_json::to_value(&field).unwrap(), value);
    }
}

#[test]
fn variants_give_the_selected_body() {
    let text = |data: &str| Some(BodyField::Known(Body::Text { data: data.into() }));
    for (list, expected) in [
        (
            "[{title: A, body: {type: text, data: a}}, {title: B, selected: true, body: {type: text, data: b}}]",
            text("b"),
        ),
        (
            "[{title: A, body: {type: text, data: a}}, {title: B, selected: false, body: {type: text, data: b}}]",
            text("a"),
        ),
        ("[]", None),
    ] {
        let field: BodyField = serde_saphyr::from_str(list).unwrap();
        assert!(matches!(field, BodyField::Variants(_)), "{field:?}");
        assert_eq!(field.selected(), expected);
    }
    assert!(
        matches!(body("body-variants.yml").selected(), Some(BodyField::Known(Body::Json { data })) if data.contains("\"A\""))
    );
}

#[test]
fn graphql_requests_load_and_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("q.yml");
    let empty = Some(BodyField::Known(Body::Graphql(GraphqlBody::default())));
    for (graphql, query) in [
        (
            "{url: u, new: 1, body: {query: a, variables: '{}', more: 2}, auth: inherit}",
            Some("a"),
        ),
        ("{url: u, method: GET, body: {variables: '{}'}}", None),
        (
            "{body: [{title: A, body: {query: a}}, {title: B, selected: true, body: {query: b}}]}",
            Some("b"),
        ),
        ("{url: u}", None),
    ] {
        let text = format!("info: {{name: q, type: graphql}}\ngraphql: {graphql}\nruntime: {{}}\n");
        std::fs::write(&path, &text).unwrap();
        let file = load_request(&path).unwrap();
        assert!(file.is_graphql() && file.http.is_none());
        let request = file.request();
        let method = if graphql.contains("GET") {
            "GET"
        } else {
            "POST"
        };
        assert_eq!(request.method.as_deref(), Some(method));
        let Some(BodyField::Known(Body::Graphql(body))) =
            request.body.clone().and_then(BodyField::selected)
        else {
            panic!("{request:?}");
        };
        assert_eq!(body.query.as_deref(), query);
        save_request(&path, &file).unwrap();
        let read = |text: &str| serde_saphyr::from_str::<serde_json::Value>(text).unwrap();
        assert_eq!(read(&std::fs::read_to_string(&path).unwrap()), read(&text));
    }
    let mut file: RequestFile =
        serde_saphyr::from_str("info: {name: q, type: graphql}\ngraphql: {body: 5}\n").unwrap();
    assert!(matches!(
        file.request().body,
        Some(BodyField::Unsupported(_))
    ));
    file.set_request(HttpDetails {
        body: empty,
        ..Default::default()
    });
    save_request(&path, &file).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("body"));
    let error = serde_saphyr::from_str::<RequestFile>("graphql: {url: [1]}\n").unwrap_err();
    assert!(!error.to_string().is_empty());
}

#[test]
fn a_new_graphql_request_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = collection::create_graphql_request(dir.path(), "All Users").unwrap();
    assert!(path.ends_with("all-users.yml"));
    let mut file = load_request(&path).unwrap();
    assert!(file.is_graphql());
    assert_eq!(file.graphql.as_ref().unwrap().url.as_deref(), Some(""));
    let request = HttpDetails::default();
    file.set_request(request.clone());
    assert_eq!(file.graphql, Some(request.clone()));
    let mut http = RequestFile::default();
    http.set_request(request.clone());
    assert_eq!(http.http, Some(request));
}
