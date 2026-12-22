use std::time::{Duration, Instant};

use script::{
    ConsoleLine, Context, Level, Map, Request, Response, ScriptError, run, run_with_limit,
};

fn map(pairs: &[(&str, &str)]) -> Map {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn context() -> Context {
    Context {
        request: Request {
            method: "POST".into(),
            url: "{{host}}/users".into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: Some(r#"{"name":"ada"}"#.into()),
        },
        runtime: map(&[("a", "1")]),
        environment: Some(map(&[("host", "http://h")])),
        process_env: map(&[("SECRET", "p")]),
        ..Default::default()
    }
}

fn response() -> Response {
    Response {
        status: 201,
        headers: vec![
            ("Content-Type".into(), "application/json".into()),
            ("X-Id".into(), "7".into()),
        ],
        body: r#"{"token":"t1","user":{"id":7}}"#.into(),
        time_ms: 42,
    }
}

fn ok(code: &str, context: &mut Context) {
    if let Err(e) = run(code, context) {
        panic!("{e:?}");
    }
}

fn error(code: &str) -> ScriptError {
    run(code, &mut context()).unwrap_err()
}

#[test]
fn bru_variables() {
    let mut c = context();
    ok(
        r#"
        bru.setVar("b", bru.getVar("a") + "2");
        bru.setVar("n", 5);
        bru.setVar("o", { x: 1 });
        bru.setEnvVar("token", "e1");
        bru.setVar("p", bru.getProcessEnv("SECRET") + bru.getEnvVar("host"));
        bru.setVar("missing", String(bru.getVar("none")));
        "#,
        &mut c,
    );
    assert_eq!(
        c.runtime,
        map(&[
            ("a", "1"),
            ("b", "12"),
            ("n", "5"),
            ("o", r#"{"x":1}"#),
            ("p", "phttp://h"),
            ("missing", "undefined")
        ])
    );
    assert_eq!(c.env_changes, map(&[("token", "e1")]));
    assert_eq!(
        c.environment,
        Some(map(&[("host", "http://h"), ("token", "e1")]))
    );
}

#[test]
fn set_env_var_needs_an_environment() {
    let mut c = Context {
        environment: None,
        ..context()
    };
    let e = run(r#"bru.setEnvVar("a", "b")"#, &mut c).unwrap_err();
    assert_eq!(e.message, "Error: No environment is selected.");
    assert_eq!(c.env_changes, Map::new());
    let mut c = Context {
        environment: None,
        ..context()
    };
    ok(r#"bru.setVar("e", String(bru.getEnvVar("host")))"#, &mut c);
    assert_eq!(c.runtime["e"], "undefined");
}

#[test]
fn req_interface() {
    let mut c = context();
    ok(
        r#"
        bru.setVar("url", req.getUrl());
        bru.setVar("method", req.getMethod());
        bru.setVar("type", req.getHeader("content-type"));
        bru.setVar("none", String(req.getHeader("X-None")));
        bru.setVar("name", req.getBody().name);
        bru.setVar("raw", req.getBody({ raw: true }));
        req.setUrl("http://other/x");
        req.setMethod("put");
        req.setHeader("CONTENT-TYPE", "text/plain");
        req.setHeader("X-Trace", 9);
        req.setBody({ name: "grace" });
        "#,
        &mut c,
    );
    assert_eq!(c.runtime["url"], "{{host}}/users");
    assert_eq!(c.runtime["method"], "POST");
    assert_eq!(c.runtime["type"], "application/json");
    assert_eq!(c.runtime["none"], "undefined");
    assert_eq!(c.runtime["name"], "ada");
    assert_eq!(c.runtime["raw"], r#"{"name":"ada"}"#);
    assert_eq!(
        c.request,
        Request {
            method: "PUT".into(),
            url: "http://other/x".into(),
            headers: vec![
                ("Content-Type".into(), "text/plain".into()),
                ("X-Trace".into(), "9".into())
            ],
            body: Some(r#"{"name":"grace"}"#.into()),
        }
    );
    let mut c = Context::default();
    ok(
        r#"bru.setVar("b", String(req.getBody())); req.setBody("plain")"#,
        &mut c,
    );
    assert_eq!(c.runtime["b"], "undefined");
    assert_eq!(c.request.body.as_deref(), Some("plain"));
    ok(r#"bru.setVar("t", req.getBody())"#, &mut c);
    assert_eq!(c.runtime["t"], "plain");
}

#[test]
fn res_interface() {
    let mut c = Context {
        response: Some(response()),
        ..context()
    };
    ok(
        r#"
        bru.setVar("token", res.getBody().token);
        bru.setVar("id", res.body.user.id);
        bru.setVar("status", res.getStatus() + "/" + res.status);
        bru.setVar("header", res.getHeader("x-ID") + res.headers["x-id"] + res.getHeaders()["content-type"]);
        bru.setVar("time", res.getResponseTime() + "/" + res.responseTime);
        "#,
        &mut c,
    );
    assert_eq!(c.runtime["token"], "t1");
    assert_eq!(c.runtime["id"], "7");
    assert_eq!(c.runtime["status"], "201/201");
    assert_eq!(c.runtime["header"], "77application/json");
    assert_eq!(c.runtime["time"], "42/42");
    let mut c = Context {
        response: Some(Response {
            body: "not json".into(),
            ..response()
        }),
        ..context()
    };
    ok(r#"bru.setVar("b", res.getBody())"#, &mut c);
    assert_eq!(c.runtime["b"], "not json");
    let e = error("res.getStatus()");
    assert_eq!(e.message, "ReferenceError: res is not defined");
}

#[test]
fn console_lines() {
    let mut c = context();
    ok(
        r#"console.log("a", 1, { b: 2 }); console.info("i"); console.warn("w"); console.error("e");"#,
        &mut c,
    );
    let line = |level, text: &str| ConsoleLine {
        level,
        text: text.into(),
    };
    assert_eq!(
        c.console,
        [
            line(Level::Log, r#"a 1 {"b":2}"#),
            line(Level::Log, "i"),
            line(Level::Warn, "w"),
            line(Level::Error, "e")
        ]
    );
}

#[test]
fn script_error_has_line_and_keeps_console() {
    let mut c = context();
    let e = run(
        "console.log('before');\n\nthrow new Error('bad token');",
        &mut c,
    )
    .unwrap_err();
    assert_eq!(
        e,
        ScriptError {
            line: Some(3),
            message: "Error: bad token".into()
        }
    );
    assert_eq!(c.console.len(), 1);
    let e = error("let x = 1;\nlet = ;");
    assert_eq!(e.line, Some(2));
    assert!(e.message.starts_with("SyntaxError"), "{}", e.message);
    let e = error("throw 'text'");
    assert_eq!(
        e,
        ScriptError {
            line: None,
            message: "text".into()
        }
    );
}

#[test]
fn endless_script_stops() {
    let start = Instant::now();
    let e = run_with_limit(
        "while (true) {}",
        &mut context(),
        Duration::from_millis(200),
    )
    .unwrap_err();
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(e.message, "The script ran longer than 0.2 seconds.");
}

#[test]
fn no_file_or_network_access() {
    for name in [
        "require",
        "fetch",
        "process",
        "XMLHttpRequest",
        "std",
        "os",
        "setTimeout",
    ] {
        let mut c = context();
        ok(&format!("bru.setVar('t', typeof {name})"), &mut c);
        assert_eq!(c.runtime["t"], "undefined", "{name}");
    }
    let e = error("import os from 'os';");
    assert!(e.message.starts_with("SyntaxError"), "{}", e.message);
}

#[test]
fn scripts_do_not_share_state() {
    let mut c = context();
    ok("globalThis.leak = 1;", &mut c);
    ok("bru.setVar('t', typeof leak)", &mut c);
    assert_eq!(c.runtime["t"], "undefined");
}

#[test]
fn memory_is_limited() {
    let e = error("const a = []; while (true) { a.push(new Array(1000000).fill(1)); }");
    assert!(e.message.contains("memory"), "{}", e.message);
}
