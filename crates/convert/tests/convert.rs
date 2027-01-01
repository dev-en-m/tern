use std::time::Duration;

use convert::{Import, convert, convert_within};
use serde_json::{Value, json};

fn postman(items: Value, more: Value) -> Import {
    let mut file = json!({
        "info": {"name": "Shop", "description": "About", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
        "item": items,
    });
    for (name, value) in more.as_object().unwrap() {
        file[name] = value.clone();
    }
    convert(&format!("\u{feff}{file}")).unwrap()
}

#[test]
fn postman_collections() {
    let import = postman(
        json!([{"name": "Users", "item": [{
            "name": "Get",
            "event": [{"listen": "test", "script": {"exec": [
                "pm.test('ok', () => pm.response.to.have.status(200));",
                "const _ = require('lodash'); require('moment');",
                "pm.vault.get('x');",
            ]}}],
            "request": {"method": "GET", "url": {"raw": "{{base}}/:id?x=1", "query": [{"key": "x", "value": "1"}], "variable": [{"key": "id", "value": "7"}]}},
            "response": [{"name": "OK", "code": 200, "body": "{}", "originalRequest": {"method": "GET", "url": "/1"}}],
        }, {"name": "Broken", "request": {"url": "x"}}]}]),
        json!({
            "variable": [{"key": "base", "value": "http://x"}],
            "auth": {"type": "hawk"},
            "event": [{"listen": "prerequest", "script": {"exec": ["pm.environment.set('a', 1);"]}}],
        }),
    );
    let document = import.collection.unwrap();
    assert_eq!(document["info"]["name"], "Shop");
    assert_eq!(document["docs"]["content"], "About");
    assert_eq!(
        document["request"]["variables"],
        json!([{"name": "base", "value": "http://x"}])
    );
    assert_eq!(
        document["request"]["scripts"][0]["code"],
        "bru.setEnvVar('a', 1);"
    );
    let get = &document["items"][0]["items"][0];
    assert_eq!(get["http"]["url"], "{{base}}/:id?x=1");
    assert_eq!(get["http"]["params"][1]["type"], "path");
    assert_eq!(get["examples"][0]["response"]["status"], 200);
    let code = get["runtime"]["scripts"][0]["code"].as_str().unwrap();
    assert!(
        code.contains("test('ok', () => expect(res.getStatus()).to.equal(200));"),
        "{code}"
    );
    assert!(import.environments.is_empty());
    assert_eq!(
        import.notes,
        [
            "Users / Broken: Missing or invalid request method",
            "The authentication hawk is not imported.",
            "The scripts use functions that are not translated: pm.vault.get.",
            "The scripts use packages that Tern does not have: lodash.",
        ]
    );
}

#[test]
fn postman_environments() {
    let file = json!({"name": "Stage", "values": [
        {"key": "host", "value": "http://x", "enabled": true},
        {"key": "pass word", "value": "s3", "type": "secret"},
        {"key": "pass word", "value": "", "type": "secret"},
        {"key": "off", "value": 1, "enabled": false},
    ]});
    let import = convert(&file.to_string()).unwrap();
    assert!(import.collection.is_none() && import.notes.is_empty());
    assert_eq!(
        serde_json::to_value(&import.environments).unwrap(),
        json!([{"name": "Stage", "variables": [
            {"name": "host", "value": "http://x"},
            {"secret": true, "name": "pass_word", "value": "s3"},
            {"name": "off", "value": "1", "disabled": true},
        ]}])
    );
}

const INSOMNIA_5: &str = r#"type: spec.insomnia.rest/5.0
name: Shop
collection:
  - name: Users
    headers: [{name: A, value: b}]
    environment: {a: 1}
    scripts: {preRequest: x}
    authentication: {type: basic}
    children:
      - name: List
        url: "{{ _.base }}/users"
        method: GET
        authentication: {type: bearer, token: "{{ _.token }}"}
      - name: Send
        url: "{{ _.base }}/{% uuid %}"
        method: POST
        authentication: {type: oauth2}
        body: {mimeType: multipart/form-data, params: [{name: f, type: file, fileName: /a}]}
      - name: Yaml
        url: http://x
        method: POST
        body: {mimeType: text/yaml, text: "a: 1"}
  - name: Socket
    url: ws://x
environments:
  name: Base
  data: {base: "http://x", deep: {a: 1}}
  subEnvironments:
    - name: Stage
      data: {token: t}
"#;

#[test]
fn insomnia_exports() {
    let import = convert(INSOMNIA_5).unwrap();
    let document = import.collection.unwrap();
    let list = &document["items"][0]["items"][0]["http"];
    assert_eq!(list["url"], "{{base}}/users");
    assert_eq!(
        list["auth"],
        json!({"type": "bearer", "token": "{{token}}"})
    );
    assert!(document["config"].is_null());
    let names: Vec<_> = import.environments.iter().map(|e| &e.name).collect();
    assert_eq!(names, ["Base", "Stage"]);
    let values: Vec<_> = import.environments[1]
        .variables
        .iter()
        .map(|v| (v.name.clone().unwrap(), v.text().unwrap()))
        .collect();
    assert_eq!(
        values,
        [("base", "http://x"), ("deep.a", "1"), ("token", "t")]
            .map(|(name, value)| (name.to_string(), value.to_string()))
    );
    assert_eq!(
        import.notes,
        [
            "Users: Not imported: the authentication basic, the scripts, the headers, the variables.",
            "Users / Send: Not imported: the authentication oauth2, the files of the body.",
            "Users / Send: Template tags ({% ... %}) have no function.",
            "Users / Yaml: Not imported: the body text/yaml.",
            "Socket: Only HTTP and GraphQL requests are imported.",
        ]
    );

    let file = json!({"_type": "export", "__export_format": 4, "resources": [
        {"_id": "w", "_type": "workspace", "name": "Shop"},
        {"_id": "w2", "_type": "workspace", "name": "Other"},
        {"_id": "f", "_type": "request_group", "parentId": "w", "name": "Users"},
        {"_id": "r", "_type": "request", "parentId": "f", "name": "List", "method": "GET", "url": "{{ _.base }}/users",
         "authentication": {}, "preRequestScript": "x", "body": {}},
        {"_id": "g", "_type": "grpc_request", "parentId": "w", "name": "Rpc"},
        {"_id": "e", "_type": "environment", "parentId": "w", "name": "Base", "data": {"base": "http://x"}},
    ]});
    let import = convert(&file.to_string()).unwrap();
    let document = import.collection.unwrap();
    assert_eq!(
        document["items"][0]["items"][0]["http"]["url"],
        "{{base}}/users"
    );
    assert_eq!(import.environments.len(), 1);
    assert_eq!(
        import.notes,
        [
            "The file has 2 collections. Only Shop is imported.",
            "Users / List: Not imported: the scripts.",
            "Rpc: Only HTTP and GraphQL requests are imported.",
        ]
    );
}

#[test]
fn files_that_are_not_valid() {
    for text in ["", "{}", "[1]", "a: [", "text", "null"] {
        assert_eq!(
            convert(text).unwrap_err(),
            "The file is not a Postman collection, a Postman environment or an Insomnia export."
        );
    }
    let old = json!({"info": {"schema": "https://schema.getpostman.com/json/collection/v1.0.0/collection.json"}});
    let error = convert(&old.to_string()).unwrap_err();
    assert!(error.contains("Only Postman Collection v2.0 and v2.1 are supported"));
    let long = format!("{{\"a\":[{}0]}}", "0,".repeat(200_000));
    let error = convert_within(&long.replace("0", "{a: 1}"), Duration::ZERO).unwrap_err();
    assert_eq!(error, "The conversion takes too long.");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.json");
    assert!(
        convert::read(&path)
            .unwrap_err()
            .starts_with("cannot import ")
    );
    std::fs::write(&path, r#"{"name":"E","values":[]}"#).unwrap();
    assert_eq!(convert::read(&path).unwrap().environments[0].name, "E");
}
