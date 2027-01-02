use std::fs;
use std::path::Path;
use std::process::Command;

use script::{Context, Response, run};
use serde_json::{Value, json};

fn value(code: &str, context: &mut Context) -> Value {
    if let Err(e) = run(&format!("bru.setVar('out', {code})"), context) {
        panic!("{code}: {e:?}");
    }
    context.scopes.runtime["out"].clone()
}

fn error(code: &str, context: &mut Context) -> String {
    run(code, context).unwrap_err().message
}

fn folder(files: &[(&str, &str)]) -> (tempfile::TempDir, Context) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("collection");
    fs::create_dir_all(root.join("lib")).unwrap();
    for (name, text) in files {
        fs::write(root.join(name), text).unwrap();
    }
    let mut context = Context::default();
    context.info.folder = root.to_str().unwrap().into();
    (dir, context)
}

#[test]
fn scripts_load_libraries() {
    let mut c = Context::default();
    let id = "886313e1-3b8a-5372-9b90-0c9aee199e5d";
    for (code, expected) in [
        (
            "require('crypto-js').MD5('a').toString()",
            json!("0cc175b9c0f1b6a831c399e269772661"),
        ),
        (
            "require('moment').utc(0).format('YYYY-MM-DD')",
            json!("1970-01-01"),
        ),
        ("moment === require('moment')", json!(true)),
        (
            "require('tv4').validate(1, { type: 'string' })",
            json!(false),
        ),
        ("new Ajv().compile({ type: 'string' })(1)", json!(false)),
        (
            "(() => { const a = new Ajv(); addFormats(a); return a.validate({ type: 'string', format: 'email' }, 'x'); })()",
            json!(false),
        ),
        ("uuid.v5('python.org', uuid.v5.DNS)", json!(id)),
        ("uuid.version(uuid.v4())", json!(4)),
        ("/^[\\w-]{21}$/.test(nanoid.nanoid())", json!(true)),
        ("path.resolve('/a/b', '..', 'c')", json!("/a/c")),
        (
            "[btoa('a\u{ff}'), atob('Yf8=')]",
            json!(["Yf8=", "a\u{ff}"]),
        ),
        ("Buffer.from('é').toString('hex')", json!("c3a9")),
        ("require('buffer').Buffer === Buffer", json!(true)),
        ("require('chai').expect === expect", json!(true)),
        ("typeof require('axios').get", json!("function")),
        ("crypto.randomBytes(4).length", json!(4)),
        ("(() => { Buffer = 5; return Buffer; })()", json!(5)),
        (
            "crypto.getRandomValues(new Uint32Array(8)).some((n) => n > 65535)",
            json!(true),
        ),
    ] {
        assert_eq!(value(code, &mut c), expected, "{code}");
    }
    let e = error("require('fs')", &mut c);
    assert_eq!(e, "Error: Cannot find module fs");
    let e = error("crypto.randomBytes(65537)", &mut c);
    assert_eq!(e, "Error: The size must be from 0 to 65536.");
}

#[test]
fn scripts_load_files_of_the_collection() {
    let (dir, mut c) = folder(&[
        (
            "lib/a.js",
            "const { b } = require('./b'); exports.sum = (n) => n + b; bru.setVar('loads', (bru.getVar('loads') || 0) + 1);",
        ),
        ("lib/b.js", "exports.b = 2; exports.a = require('./a');"),
        ("data.json", r#"{"x": 1}"#),
        ("syntax.js", "const = 1;"),
        ("throws.js", "throw new Error('bad');"),
        ("text.js", "throw 'text';"),
    ]);
    fs::write(dir.path().join("secret.js"), "").unwrap();
    let link = Path::new(&c.info.folder).join("link.js");
    std::os::unix::fs::symlink(dir.path().join("secret.js"), link).unwrap();
    let code = "[require('./lib/a').sum(1), require('./lib/a.js').sum(2), require('./data.json').x, require(`${bru.cwd()}/lib/b`).b]";
    assert_eq!(value(code, &mut c), json!([3, 4, 1, 2]));
    assert_eq!(c.scopes.runtime["loads"], 1);
    for (name, message) in [
        ("./none", "Error: Cannot find module ./none"),
        (
            "../secret",
            "Error: The module ../secret is outside the collection.",
        ),
        (
            "./link",
            "Error: The module ./link is outside the collection.",
        ),
        ("./lib", "Error: Cannot find module ./lib"),
        ("./throws", "Error: ./throws: bad"),
        ("./text", "text"),
    ] {
        assert_eq!(error(&format!("require('{name}')"), &mut c), message);
    }
    let e = error("require('./syntax')", &mut c);
    assert!(e.starts_with("SyntaxError: ./syntax: "), "{e}");
    let e = run("\nrequire('./throws')", &mut c).unwrap_err();
    assert_eq!(e.line, Some(2));
    c.info.folder = "/none".into();
    assert_eq!(
        error("require('./a')", &mut c),
        "Error: Cannot find module ./a"
    );
}

#[test]
fn scripts_make_tokens() {
    let mut c = Context::default();
    let token = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJpYXQiOjF9.ZlWJfeQ8dQT6M-iHJ9EvN6Xd-0QgMav0YVfBIidljf0";
    assert_eq!(value("jwt.sign({ iat: 1 }, 's')", &mut c), token);
    let dir = tempfile::tempdir().unwrap();
    for args in [
        "genrsa -out rsa.pem 2048",
        "rsa -in rsa.pem -pubout -out rsa.pub",
        "ecparam -name prime256v1 -genkey -noout -out ec.pem",
        "ec -in ec.pem -pubout -out ec.pub",
    ] {
        let mut command = Command::new("/usr/bin/openssl");
        command.args(args.split(' ')).current_dir(dir.path());
        assert!(command.output().unwrap().status.success(), "{args}");
    }
    for name in ["rsa.pem", "rsa.pub", "ec.pem", "ec.pub"] {
        let text = fs::read_to_string(dir.path().join(name)).unwrap();
        c.scopes.runtime.insert(name.replace('.', "_"), json!(text));
    }
    for (alg, kind) in [("RS256", "rsa"), ("PS512", "rsa"), ("ES256", "ec")] {
        let code = format!(
            "jwt.verify(jwt.sign({{ iat: 1 }}, {{ key: bru.getVar('{kind}_pem') }}, {{ algorithm: '{alg}' }}), bru.getVar('{kind}_pub'))"
        );
        assert_eq!(value(&code, &mut c), json!({"iat": 1}), "{alg}");
    }
    for (code, message) in [
        (
            "jwt.sign({}, bru.getVar('rsa_pem'))",
            "secretOrPrivateKey must be a symmetric key when using HS256",
        ),
        (
            "jwt.sign({}, 's', { algorithm: 'RS256' })",
            "secretOrPrivateKey must be an asymmetric key when using RS256",
        ),
    ] {
        assert_eq!(error(code, &mut c), format!("Error: {message}"));
    }
    for (code, expected) in [
        (
            "(() => { let r; jwt.sign({ iat: 1 }, 's', (e, t) => { r = [e, t]; }); return r; })()",
            json!([null, token]),
        ),
        (
            "(() => { let r; jwt.verify('x', 's', {}, (e) => { r = e.message; }); return r; })()",
            json!("jwt malformed"),
        ),
        ("jwt.verify(jwt.sign('text', 's'), 's')", json!("text")),
        ("jwt.decode('a.b.c')", json!(null)),
        ("jwt.decode('x')", json!(null)),
        (
            "jwt.verify(jwt.sign({ iat: 1 }, '', { algorithm: 'none' }), '', { algorithms: ['none'] })",
            json!({"iat": 1}),
        ),
    ] {
        assert_eq!(value(code, &mut c), expected, "{code}");
    }
}

#[test]
fn axios_sends_with_the_host() {
    let host = |_: &str, input: &Value| {
        let status = if input["url"] == "bad" { 404 } else { 200 };
        Ok(json!({"status": status, "headers": [], "body": input.to_string()}))
    };
    let mut c = Context {
        host: Some(std::rc::Rc::new(host)),
        ..Default::default()
    };
    for (code, method, body) in [
        ("axios('u')", "GET", json!(null)),
        (
            "axios({ url: 'u', method: 'post', data: 'x' })",
            "POST",
            json!("x"),
        ),
        ("axios.get('u')", "GET", json!(null)),
        ("axios.delete('u', { timeout: 1 })", "DELETE", json!(null)),
        ("axios.put('u', { a: 1 })", "PUT", json!(r#"{"a":1}"#)),
    ] {
        let answer = value(&format!("await {code}"), &mut c);
        assert_eq!(answer["status"], 200);
        assert_eq!(answer["data"]["url"], "u");
        assert_eq!(answer["data"]["method"], method);
        assert_eq!(answer["data"]["body"], body);
    }
    let code = "await axios('bad').catch((e) => [e.isAxiosError, e.response.status, e.config])";
    assert_eq!(
        value(code, &mut c),
        json!([true, 404, {"url": "bad", "method": "get"}])
    );
}

#[test]
fn scripts_read_the_bytes_of_the_response() {
    let mut c = Context {
        response: Some(Response {
            body: "a\u{fffd}".into(),
            bytes: [97, 255].as_slice().into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let code = "res.getDataBuffer().toString('hex')";
    assert_eq!(value(code, &mut c), "61ff");
    assert_eq!(
        value(&format!("(res.setBody('hi'), {code})"), &mut c),
        "6869"
    );
    assert_eq!(value(code, &mut c), "6869");
}

#[test]
fn json_checks() {
    let mut c = Context::default();
    let long = "expected \"x\" to match JSON schema, validation errors: [{";
    for (code, message) in [
        ("expect({}).to.be.json", ""),
        ("expect([]).to.not.be.json", "expected [] not to be JSON"),
        (
            "expect({ a: [{ 'b.c': 1 }] }).to.have.jsonBody('a[0][\"b.c\"]', 1)",
            "",
        ),
        (
            "expect({ 'x\"y': { \"q'r\": 1 } }).to.have.jsonBody('[\"x\\\\\"y\"]').and.jsonBody(\"['x\\\"y']['q\\\\'r']\", 1)",
            "",
        ),
        (
            "expect({ a: 1 }).to.have.jsonBody('a', 2)",
            "expected body to have nested property 'a' equal to given value",
        ),
        (
            "expect({ a: null }).to.have.jsonBody('a.b')",
            "expected body to have nested property 'a.b'",
        ),
        ("expect({ a: 1 }).to.have.jsonBody({ a: 1 })", ""),
        (
            "expect({ a: 1 }).to.have.jsonBody({ a: 2 })",
            "expected body to deeply equal given object",
        ),
        (
            "expect(1).to.have.jsonBody()",
            "expected value to be a JSON body (object or array)",
        ),
        ("expect(1).to.have.jsonSchema({ type: 'integer' })", ""),
        (
            "expect('x').to.have.jsonSchema({ type: 'string', format: 'uuid' })",
            long,
        ),
        (
            "expect(1).to.have.jsonSchema({ type: 'wrong' })",
            "JSON schema compile error: schema is invalid",
        ),
        (
            "expect(1).to.have.jsonSchema({ $schema: 'https://json-schema.org/draft/2020-12/schema' })",
            "Unsupported JSON Schema version",
        ),
        (
            "expect(1).to.have.jsonSchema({ minimum: 'x' }, { validateSchema: false })",
            "JSON schema compile error",
        ),
    ] {
        let found = match run(code, &mut c) {
            Ok(()) => String::new(),
            Err(e) => e.message.split_once(": ").unwrap().1.to_string(),
        };
        assert!(
            found.starts_with(message) && found.is_empty() == message.is_empty(),
            "{code}: {found}"
        );
    }
}

#[test]
fn scripts_make_visualizations() {
    let mut c = Context::default();
    let table = json!({"provider": "ag-grid", "props": {"rowData": [{"a": 1}], "columnDefinitions": [{"field": "a"}]}});
    run(
        &format!("const t = {table}; bru.visualize('table', t); t.props = 0; bru.visualize('table', {{ provider: 'x' }}); bru.visualize('other', {{}});"),
        &mut c,
    )
    .unwrap();
    assert_eq!(c.visuals, [json!({"type": "table", "data": table})]);
    run(
        "bru.visualize('html', { name: 'n', content: '<b>1</b>' });
         bru.visualize('html', { template: '{{#each l}}<i>{{this}}</i>{{/each}}', data: { l: ['<', 2] } });
         bru.visualize('html', { template: '{{a}}', data: { a: '<' }, options: { noEscape: true, compat: true } });
         bru.visualize('html', { template: '{{#with b}}{{a}}{{/with}}', data: { a: 1, b: {} }, options: { compat: true, dangerouslyAllowAllOptions: true } });
         bru.visualize('html', { template: '' });",
        &mut c,
    )
    .unwrap();
    let content = c.visuals[1..].iter().map(|v| v["data"]["content"].clone());
    let content: Vec<_> = content.collect();
    assert_eq!(content, ["<b>1</b>", "<i>&lt;</i><i>2</i>", "<", "1", ""]);
    assert_eq!(c.visuals[1]["data"]["name"], "n");
    assert_eq!(c.console.len(), 1);
    assert!(c.console[0].text.contains("ignores the options compat."));
    for (code, message) in [
        ("bru.visualize()", "visualization type is required"),
        (
            "bru.visualize('html')",
            "html content or template is required",
        ),
        (
            "bru.visualize('html', { template: 'x'.repeat(1000001) })",
            "template exceeds maximum length of 1000000 characters",
        ),
    ] {
        assert!(error(code, &mut c).contains(message), "{code}");
    }
    run("bru.clearVisualizations()", &mut c).unwrap();
    assert!(c.visuals.is_empty());
}
