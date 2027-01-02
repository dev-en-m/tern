use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use convert::{Import, convert, convert_within, to_postman};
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
            "The file is not an OpenCollection, Postman, Insomnia, OpenAPI or WSDL file."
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
        convert::read(&path, &Value::Null)
            .unwrap_err()
            .starts_with("cannot import ")
    );
    fs::write(&path, r#"{"name":"E","values":[]}"#).unwrap();
    assert_eq!(
        convert::read(&path, &Value::Null).unwrap().environments[0].name,
        "E"
    );
}

const OPENAPI: &str = r##"openapi: 3.0.3
info: {title: Pets, version: 1.0.0}
x-common: &common
  responses: {default: {description: none}}
servers:
  - {url: "http://{region}.x", description: Live, variables: {region: {default: eu}}}
paths:
  /pets/{id}:
    get:
      tags: [pets]
      summary: Get a pet
      operationId: getPet
      parameters:
        - {name: id, in: path, schema: {type: integer}, example: 7}
      responses:
        "200": {description: OK, content: {application/json: {example: {born: 2020-01-02}}}}
    delete:
      summary: Remove
      <<: *common
security: [{key: []}]
components:
  securitySchemes:
    key: {type: apiKey, in: header, name: X-Key}
    other: {type: openIdConnect, openIdConnectUrl: http://o}
"##;

fn in_folder(files: &[(&str, &str)], options: Value) -> Result<Import, String> {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    convert::read(&dir.path().join(files[0].0), &options)
}

#[test]
fn openapi_files() {
    let import = convert(OPENAPI).unwrap();
    let document = import.collection.unwrap();
    assert_eq!(document["info"]["name"], "Pets");
    let get = &document["items"][0]["items"][0];
    assert_eq!(get["info"]["name"], "Get a pet");
    assert_eq!(get["http"]["url"], "{{baseUrl}}/pets/:id");
    assert_eq!(get["http"]["params"][0]["value"], "7");
    let example = get["examples"][0]["response"]["body"]["data"].as_str();
    assert!(example.unwrap().contains("2020-01-02"));
    let remove = &document["items"][1];
    assert_eq!(remove["http"]["method"], "DELETE");
    assert!(remove["examples"][0]["response"]["status"].is_null());
    assert_eq!(import.environments[0].name, "Live");
    let variables = &import.environments[0].variables;
    assert!(
        variables
            .iter()
            .any(|v| v.name.as_deref() == Some("baseUrl"))
    );
    assert_eq!(
        import.notes,
        ["The authentication other (openIdConnect) is not imported."]
    );

    let options = json!({"groupBy": "path", "authPlacement": "collection", "requestNameSource": "operationId"});
    let import = in_folder(&[("api.yml", OPENAPI)], options).unwrap();
    let document = import.collection.unwrap();
    assert_eq!(document["request"]["auth"]["type"], "apikey");
    let text = document["items"][0].to_string();
    assert_eq!(document["items"][0]["info"]["name"], "pets");
    assert!(text.contains("getPet"), "{text}");
}

#[test]
fn swagger_files() {
    let file = json!({
        "swagger": "2.0", "info": {"title": "Old"}, "host": "x.com", "schemes": ["https"],
        "securityDefinitions": {"b": {"type": "basic"}},
        "paths": {"/a": {"post": {"consumes": ["application/json"], "responses": {},
            "parameters": [{"in": "body", "name": "b", "schema": {"$ref": "#/definitions/D"}}]}}},
        "definitions": {"D": {"type": "object", "properties": {"n": {"type": "integer"}}}},
    });
    let import = convert(&file.to_string()).unwrap();
    let document = import.collection.unwrap();
    let body = document["items"][0]["http"]["body"]["data"].as_str();
    assert!(body.unwrap().contains("\"n\": 0"));
    assert!(import.notes.is_empty());
}

#[test]
fn a_specification_can_have_more_files() {
    let api = r##"{"openapi": "3.0.0", "info": {"title": "T"}, "paths": {
        "/a": {"$ref": "parts/a%20b.yml#/x~1y"},
        "/b": {"$ref": "parts/a b.yml#/none"},
        "/c": {"$ref": "parts/none%.yml"},
        "/d": {"$ref": "http://x/a.yml"},
        "/e": {"$ref": "../../../../../../../../../../../../etc/hosts"},
        "/f": {"$ref": "parts/big.yml"},
        "/g": {"$ref": "parts"}
    }, "components": {"schemas": {"S": {"type": "object", "properties": {"s": {"type": "string", "example": "deep"}}}}}}"##;
    let part = r##"
x/y:
  post:
    summary: From a file
    requestBody: {content: {application/json: {schema: {$ref: "#/list"}}}}
    responses: {}
list:
  type: array
  items: {$ref: "circle.json", description: more}
"##;
    let circle = r##"{"type": "object", "properties": {
        "next": {"$ref": "circle.json"}, "s": {"$ref": "../api.json#/components/schemas/S"}, "self": {"$ref": "#/loop"}
    }, "loop": {"$ref": "#/loop"}}"##;
    let big = " ".repeat(10 * 1024 * 1024 + 1);
    let files = [
        ("api.json", api),
        ("parts/a b.yml", part),
        ("parts/circle.json", circle),
        ("parts/big.yml", &big),
    ];
    let import = in_folder(&files, Value::Null).unwrap();
    let document = import.collection.unwrap();
    assert_eq!(document["items"].as_array().unwrap().len(), 1);
    let post = &document["items"][0];
    assert_eq!(post["info"]["name"], "From a file");
    let body = post["http"]["body"]["data"].as_str().unwrap();
    assert!(body.contains("\"s\": \"deep\""), "{body}");
    let notes = import.notes.join("\n");
    for text in [
        "parts/a b.yml#/none is not imported: the place does not exist.",
        "parts/none%.yml is not imported: the file does not exist.",
        "http://x/a.yml is not imported: Tern reads local files only.",
        "etc/hosts is not imported: the file is outside the folder of the specification.",
        "parts/big.yml is not imported: the file is larger than 10 MB.",
        "parts is not imported: Is a directory",
    ] {
        assert!(notes.contains(text), "{text}\n{notes}");
    }
    assert_eq!(import.notes.len(), 6, "{notes}");
}

const WSDL: &str = r#"<?xml version="1.0"?>
<definitions name="Calc" targetNamespace="urn:c" xmlns:tns="urn:c" xmlns:t="urn:t" xmlns="http://schemas.xmlsoap.org/wsdl/" xmlns:soap="http://schemas.xmlsoap.org/wsdl/soap/" xmlns:xsd="http://www.w3.org/2001/XMLSchema">
<types><xsd:schema targetNamespace="urn:c"><xsd:import namespace="urn:t" schemaLocation="../types.xsd"/><xsd:import namespace="urn:n" schemaLocation="none.xsd"/>
<xsd:element name="Add"><xsd:complexType><xsd:sequence><xsd:element name="b" type="t:Num"/></xsd:sequence></xsd:complexType></xsd:element></xsd:schema></types>
<message name="AddIn"><part name="p" element="tns:Add"/></message>
<portType name="P"><operation name="Add"><input message="tns:AddIn"/></operation></portType>
<binding name="B" type="tns:P"><soap:binding transport="http://schemas.xmlsoap.org/soap/http"/><operation name="Add"><soap:operation soapAction="urn:c/Add"/><input><soap:body use="literal"/></input></operation></binding>
<service name="Calc"><port name="P" binding="tns:B"><soap:address location="http://x/calc"/></port></service></definitions>"#;

#[test]
fn wsdl_files() {
    let types = r#"<schema xmlns="http://www.w3.org/2001/XMLSchema" targetNamespace="urn:t"><complexType name="Num"><sequence><element name="amount" type="decimal"/></sequence></complexType></schema>"#;
    let files = [("service/s.wsdl", WSDL), ("types.xsd", types)];
    let import = in_folder(&files, Value::Null).unwrap();
    let document = import.collection.unwrap();
    let add = &document["items"][0]["items"][0];
    assert_eq!(add["info"]["name"], "Add");
    assert_eq!(add["http"]["url"], "http://x/calc");
    let body = add["http"]["body"]["data"].as_str().unwrap();
    assert!(body.contains("<amount>"), "{body}");
    assert_eq!(import.notes.len(), 1);
    assert!(import.notes[0].starts_with("could not resolve schema \"none.xsd\""));
    assert!(import.notes[0].ends_with("the file does not exist"));

    assert_eq!(convert(WSDL).unwrap().notes.len(), 2);
    for (text, message) in [("<a", "not valid XML"), ("<a/>", "No definitions")] {
        let error = convert(text).unwrap_err();
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn opencollection_files() {
    let file = "
opencollection: 1.0.0
info: {name: Shop}
bundled: true
config:
  proxy: {inherit: true}
  environments:
    - {name: Stage, color: red, variables: [{name: a, value: b}, {name: k, secret: true}]}
    - {}
items:
  - {info: {name: Get, type: http}, http: {url: http://x}, more: 2020-01-01, status: 0}
";
    let import = convert(file).unwrap();
    let document = import.collection.unwrap();
    assert_eq!(document["config"], json!({"proxy": {"inherit": true}}));
    assert_eq!(document["items"][0]["more"], "2020-01-01");
    assert_eq!(document["items"][0]["status"], 0);
    assert_eq!(import.environments[0].variables.len(), 2);
    assert_eq!(import.environments[0].other["color"], "red");
    assert_eq!(import.environments[1].name, "Environment");
    assert!(import.notes.is_empty());

    let error = convert("opencollection: 1.0.0\nbundled: false").unwrap_err();
    let message = "The file is a part of a collection. Use Open collection for its folder.";
    assert_eq!(error, message);
    let import =
        convert("{opencollection: 1.0.0, bundled: true, config: {environments: []}}").unwrap();
    assert!(import.collection.unwrap().get("config").is_none());
}

fn script(kind: &str, code: &str) -> Value {
    json!({"type": kind, "code": code})
}

#[test]
fn a_collection_for_postman() {
    let http = |name: &str, http: Value, runtime: Value| json!({"info": {"name": name, "type": "http"}, "http": http, "runtime": runtime});
    let get = |url: &str| json!({"method": "GET", "url": url});
    let many = (0..12).map(|n| {
        let assertion = json!([{"expression": "res.status", "operator": "eq", "value": "200"}]);
        http(
            &format!("N{n}"),
            get("http://x"),
            json!({"assertions": assertion}),
        )
    });
    let document = json!({
        "opencollection": "1.0.0",
        "info": {"name": "Shop"},
        "docs": "About",
        "config": {"environments": [{"name": "Stage"}]},
        "request": {
            "headers": [{"name": "H", "value": "1"}],
            "variables": [{"name": "host", "value": "http://x"}],
            "auth": {"type": "bearer", "token": "{{token}}"},
        },
        "items": [
            http("Broken", get("https://a.com/p?next=https://b.com"), json!({"scripts": [script("before-request", "this is (broken")]})),
            http("Get", json!({
                "method": "GET",
                "url": "{{host}}/:id?a=1",
                "params": [
                    {"name": "a", "value": "1", "type": "query"},
                    {"name": "b", "value": "2", "type": "query", "disabled": true},
                    {"name": "id", "value": "7", "type": "path"},
                ],
            }), json!({"scripts": [
                script("before-request", "bru.setVar('a', 1); bru.sleep(5); req.setTimeout(9);"),
                script("tests", "test('ok', () => expect(res.getStatus()).to.equal(res.body.code));"),
            ]})),
            {"info": {"name": "Users", "type": "folder"}, "docs": "d", "request": {
                "headers": [{"name": "H", "value": "1"}],
                "variables": [{"name": "v", "value": "1"}],
                "actions": [{"type": "set-variable"}],
            }, "items": [
                http("File", json!({"method": "POST", "url": "http://x", "auth": {"type": "wsse"}, "body": {"type": "file", "data": []}}), json!({"variables": [{"name": "r", "value": "1"}]})),
                http("Two", json!({"method": "POST", "url": "http://x", "body": [
                    {"title": "A", "body": {"type": "text", "data": "a"}},
                    {"title": "B", "selected": true, "body": {"type": "json", "data": "{}"}},
                ]}), json!({})),
                http("First", json!({"method": "POST", "url": "http://x", "body": [{"title": "A", "body": {"type": "text", "data": "a"}}]}), json!({})),
            ]},
            {"info": {"name": "Empty", "type": "folder"}},
            {"info": {"name": "Query", "type": "graphql"}, "graphql": {"method": "POST", "url": "http://g", "body": {"query": "{a}"}}},
            {"info": {"name": "Rpc", "type": "grpc"}, "grpc": {"url": "x"}},
            {"info": {"name": "lib.js", "type": "script"}, "script": "a();"},
            {"info": {"type": "websocket"}, "websocket": {"url": "ws://x"}},
        ],
    });
    let result = to_postman(&document).unwrap();
    let file: Value = serde_json::from_str(&result.file).unwrap();
    assert!(result.file.starts_with("{\n  \"info\""));
    assert_eq!(file["info"]["name"], "Shop");
    assert_eq!(file["info"]["description"], "About");
    assert_eq!(file["auth"]["bearer"][0]["value"], "{{token}}");
    assert_eq!(file["variable"][0]["value"], "http://x");
    let items = file["item"].as_array().unwrap();
    let names: Vec<_> = items.iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Empty", "Users", "Broken", "Get", "Query"]);
    assert_eq!(items[1]["item"][1]["request"]["body"]["raw"], "{}");
    assert_eq!(items[1]["item"][2]["request"]["body"]["raw"], "a");
    let url = &items[2]["request"]["url"];
    assert_eq!(url["raw"], "https://a.com/p?next=https://b.com");
    assert_eq!(url["host"], json!(["a", "com"]));
    let get = &items[3];
    assert_eq!(
        get["request"]["url"]["query"],
        json!([
            {"key": "a", "value": "1"},
            {"key": "b", "value": "2", "disabled": true},
        ])
    );
    assert_eq!(get["request"]["url"]["path"], json!([":id"]));
    assert_eq!(get["request"]["url"]["variable"][0]["value"], "7");
    let code = get["event"].to_string();
    assert!(code.contains("pm.variables.set('a', 1)"), "{code}");
    assert!(code.contains("pm.test('ok'"), "{code}");
    assert!(code.contains("pm.response.json().code"), "{code}");
    assert_eq!(
        result.notes,
        [
            "Not in the file: headers of the collection, Users.",
            "Not in the file: variables of Users, File.",
            "Not in the file: documentation of Users.",
            "Not in the file: actions of Users.",
            "Not in the file: body (file) of File.",
            "Not in the file: WSSE authentication of File.",
            "Not in the file: other bodies of Two.",
            "Not in the file: gRPC request Rpc.",
            "Not in the file: script file lib.js.",
            "Not in the file: WebSocket request Untitled.",
            "Not in the file: environment Stage.",
            "Scripts with a syntax error, which are not translated: 1.",
            "The scripts use functions that Postman does not have: bru.sleep, req.setTimeout.",
        ]
    );

    let items: Vec<Value> = many.collect();
    let notes = to_postman(&json!({"items": items})).unwrap().notes;
    assert_eq!(
        notes,
        ["Not in the file: assertions of N0, N1, N2, N3, N4, N5, N6, N7, N8, N9 and 2 more."]
    );
}

#[test]
fn a_bru_folder_is_converted() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old");
    let write = |path: &str, text: &str| {
        let path = old.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write(
        "bruno.json",
        "\u{feff}{\"version\": \"1\", \"name\": \"My Shop\", \"type\": \"collection\", \"ignore\": [\"node_modules\", \".git\", \"dist\"],
        \"proxy\": {\"enabled\": true, \"protocol\": \"http\", \"hostname\": \"p\", \"port\": 80, \"auth\": {\"enabled\": false}}}",
    );
    write(
        "collection.bru",
        "headers {\n  X-All: 1\n}\n\nauth {\n  mode: bearer\n}\n\nauth:bearer {\n  token: {{key}}\n}\n",
    );
    write(
        "environments/Stage.bru",
        "vars {\n  host: http://x\n}\nvars:secret [\n  key,\n  ~old\n]\n",
    );
    write(
        "Users/folder.bru",
        "meta {\n  name: All users\n  seq: 2\n}\n\nheaders {\n  X-Folder: 1\n}\n",
    );
    write("Plain/folder.bru", "headers {\n  A: b\n}\n");
    write(
        "Users/Get user.bru",
        "\u{feff}meta {\n  name: Get\n  type: http\n  seq: 3\n}\n\npost {\n  url: {{host}}/:id?a=1\n  body: json\n  auth: inherit\n}\n\nparams:query {\n  a: 1\n  ~b: 2\n}\n\nparams:path {\n  id: 7\n}\n\nbody:json {\n  {\"a\": 1}\n}\n\nscript:pre-request {\n  require('./lib.js');\n  await bru.runRequest('a.bru');\n}\n\nassert {\n  res.status: eq 200\n}\n\ntests {\n  test('ok', () => {});\n}\n",
    );
    write(
        "opencollection.bru",
        "meta {\n  name: Odd\n  type: graphql\n}\n\npost {\n  url: http://g\n  body: graphql\n}\n\nbody:graphql {\n  {a}\n}\n",
    );
    write("Users/lib.js", "module.exports = 1;");
    write("Users/collection.bru", "");
    write("empty/.keep", "");
    write("node_modules/a.js", "");
    write("dist/a.bru", "");
    write("api.yml", "openapi: 3.0.0");
    write("broken.bru", "meta {\n  name: x\n");
    std::os::unix::fs::symlink(&old, old.join("loop")).unwrap();

    let import = convert::read(&old, &Value::Null).unwrap();
    let store = collection::MemoryStore::default();
    for parent in [old.clone(), old.join("Users")] {
        let error = import.save(&parent, &store).unwrap_err();
        assert_eq!(error, "Select a folder that is not in the .bru collection.");
    }
    assert!(import.save(&dir.path().join("none"), &store).is_err());
    let root = import.save(dir.path(), &store).unwrap();
    assert_eq!(root, dir.path().join("my-shop"));
    assert_eq!(
        import.notes,
        [
            "Not converted: broken.bru: Line 3, col 1: Expected \"\\n\"",
            "These files contain the name of a .bru file. Change it to .yml: Users/Get user.bru.",
            "Set the values of these secret variables again: Stage: key, Stage: old.",
            "Not copied: Users/collection.bru, api.yml, dist, loop.",
        ]
    );

    let loaded = collection::load_collection(&root).unwrap();
    assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
    assert_eq!(loaded.name(), "My Shop");
    let document = collection::export_collection(&loaded).unwrap();
    let config = &document["config"];
    assert_eq!(config["proxy"]["inherit"], false);
    assert_eq!(config["proxy"]["config"]["hostname"], "p");
    assert_eq!(config["proxy"]["config"]["auth"]["disabled"], true);
    assert_eq!(
        config["environments"],
        json!([{"name": "Stage", "variables": [
            {"name": "host", "value": "http://x"},
            {"secret": true, "name": "key"},
            {"secret": true, "name": "old", "disabled": true},
        ]}])
    );
    assert_eq!(
        document["request"]["auth"],
        json!({"type": "bearer", "token": "{{key}}"})
    );
    assert_eq!(
        document["request"]["headers"],
        json!([{"name": "X-All", "value": "1"}])
    );
    let request = loaded.find(&root.join("Users/Get user.yml")).unwrap();
    let request = serde_json::to_value(request).unwrap();
    assert_eq!(
        request["info"],
        json!({"name": "Get", "seq": 3, "type": "http"})
    );
    assert_eq!(
        request["http"],
        json!({
            "method": "POST",
            "url": "{{host}}/:id?a=1",
            "params": [
                {"name": "a", "value": "1", "type": "query"},
                {"name": "b", "value": "2", "type": "query", "disabled": true},
                {"name": "id", "value": "7", "type": "path"},
            ],
            "body": {"type": "json", "data": "{\"a\": 1}"},
            "auth": "inherit",
        })
    );
    assert_eq!(request["settings"]["encodeUrl"], false);
    assert_eq!(
        request["runtime"],
        json!({
            "scripts": [
                {"type": "before-request", "code": "require('./lib.js');\nawait bru.runRequest('a.bru');"},
                {"type": "tests", "code": "test('ok', () => {});"},
            ],
            "assertions": [{"expression": "res.status", "operator": "eq", "value": "200"}],
        })
    );
    assert!(
        loaded
            .find(&root.join("opencollection-2.yml"))
            .unwrap()
            .is_graphql()
    );
    let folder = fs::read_to_string(root.join("Users/folder.yml")).unwrap();
    assert!(folder.contains("All users") && folder.contains("X-Folder"));
    let folder = fs::read_to_string(root.join("Plain/folder.yml")).unwrap();
    assert!(folder.contains("name: Plain"), "{folder}");
    assert!(root.join("Users/lib.js").exists() && root.join("empty/.keep").exists());
    for name in ["dist", "node_modules", "bruno.json", "api.yml", "loop"] {
        assert!(
            !root.join(name).exists() && old.join(name).exists(),
            "{name}"
        );
    }

    fs::remove_file(old.join("Users/lib.js")).unwrap();
    let error = import.save(dir.path(), &store).unwrap_err();
    assert!(error.contains("my-shop-2"), "{error}");
    assert!(!dir.path().join("my-shop-2").exists());
}

#[test]
fn broken_bru_folders() {
    let dir = tempfile::tempdir().unwrap();
    let error = || convert::read(dir.path(), &Value::Null).unwrap_err();
    assert!(error().contains("bruno.json: No such file"));
    fs::write(dir.path().join("bruno.json"), "{").unwrap();
    assert!(error().contains("bruno.json: EOF"));
    fs::write(dir.path().join("bruno.json"), "{}").unwrap();
    let import = convert::read(dir.path(), &Value::Null).unwrap();
    assert_eq!(
        import.collection.unwrap()["info"]["name"],
        "Untitled Collection"
    );
    let closed = dir.path().join("closed");
    fs::create_dir(&closed).unwrap();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let message = error();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(message.contains("Permission denied"), "{message}");
    let environment = convert(r#"{"name":"E","values":[]}"#).unwrap();
    let store = collection::MemoryStore::default();
    assert!(environment.save(dir.path(), &store).is_err());
}

#[test]
fn large_bru_blocks_are_converted() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old");
    fs::create_dir(&old).unwrap();
    let line = "    \"name\": \"a { b } 'c'\",\n";
    let large = line.repeat(30_000);
    let text = |body: &str| {
        format!(
            "meta {{\n  name: R\n  type: http\n}}\n\npost {{\n  url: http://x\n  body: json\n}}\n\nbody:json {{\n{body}\n}}\n\ntests {{\n  test('a', () => {{\n    expect(1).to.equal(1);\n  }});\n}}\n"
        )
    };
    fs::write(old.join("bruno.json"), "{\"name\": \"Large\"}").unwrap();
    fs::write(old.join("large.bru"), text(&format!("  {{\n{large}  }}"))).unwrap();
    fs::write(
        old.join("windows.bru"),
        text(&format!("  {{\n{}  }}", line.repeat(3))).replace('\n', "\r\n"),
    )
    .unwrap();
    fs::write(
        old.join("mark.bru"),
        text("  {\"mark\": \"\u{e000}0\", \"more\": \"0123456789012345678901234567890\"}"),
    )
    .unwrap();

    let import = convert::read(&old, &Value::Null).unwrap();
    assert!(import.notes.is_empty(), "{:?}", import.notes);
    let root = import
        .save(dir.path(), &collection::MemoryStore::default())
        .unwrap();
    let request = |name: &str| {
        let file = collection::load_request(&root.join(name)).unwrap();
        let code = file.runtime.as_ref().unwrap().scripts[0].code.clone();
        assert_eq!(code, "test('a', () => {\n  expect(1).to.equal(1);\n});");
        match file.http.unwrap().body {
            Some(collection::BodyField::Known(collection::Body::Json { data })) => data,
            other => panic!("{other:?}"),
        }
    };
    let outdented = line.strip_prefix("  ").unwrap();
    assert_eq!(
        request("large.yml"),
        format!("{{\n{}}}", outdented.repeat(30_000))
    );
    assert_eq!(
        request("windows.yml"),
        format!("{{\n{}}}", outdented.repeat(3))
    );
    assert!(request("mark.yml").contains("\u{e000}0"));
}
