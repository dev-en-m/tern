use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use collection::{Scopes, Values};
use script::{
    Check, ConsoleLine, Context, Flow, Info, Level, Outcome, Request, Response, ScriptError, run,
    run_before, run_with_limit,
};
use serde_json::{Value, json};

fn map<const N: usize>(pairs: [(&str, Value); N]) -> Values {
    pairs.map(|(k, v)| (k.to_string(), v)).into()
}

fn context() -> Context {
    Context {
        request: Request {
            method: "POST".into(),
            url: "{{host}}/users".into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: Some(r#"{"name":"ada"}"#.into()),
            timeout_ms: 3000,
            ..Default::default()
        },
        scopes: Scopes {
            process_env: [("SECRET".into(), "p".into())].into(),
            global: None,
            collection: map([("team", json!("{{host}}/t")), ("over", json!("low"))]),
            environment: Some(map([("host", json!("http://h")), ("over", json!("env"))])),
            folder: map([("f", json!("1"))]),
            request: map([("over", json!("own"))]),
            runtime: map([("a", json!("1"))]),
            iteration: Values::new(),
            prompts: [("?Pin".into(), "9".into())].into(),
        },
        info: Info {
            name: "Create".into(),
            tags: vec!["smoke".into()],
            auth: "basic".into(),
            mode: "cli".into(),
            path_params: vec![("id".into(), "7".into()), ("empty".into(), "".into())],
            environment: Some("local".into()),
            collection: "Shop".into(),
            folder: "/shop".into(),
            iteration: None,
        },
        ..Default::default()
    }
}

fn response() -> Response {
    Response {
        status: 201,
        status_text: "Created".into(),
        url: "http://h/users".into(),
        headers: vec![
            ("Content-Type".into(), "application/json".into()),
            ("X-Id".into(), "7".into()),
        ],
        body: r#"{"token":"t1","user":{"id":7}}"#.into(),
        bytes: r#"{"token":"t1","user":{"id":7}}"#.as_bytes().into(),
        time_ms: 42,
        size: 30,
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
        bru.setVar("n", bru.getVar("n") + 1);
        bru.setVar("o", { x: 1 });
        bru.setVar("yes", true);
        bru.setVar("nothing", null);
        bru.setVar("gone", undefined);
        bru.setVar("a", "1");
        bru.setEnvVar("token", "e1");
        bru.setEnvVar("host", "http://h");
        bru.setCollectionVar("list", [1, "{{a}}"]);
        bru.setVar("p", bru.getProcessEnv("SECRET") + bru.getEnvVar("host"));
        bru.setVar("missing", String(bru.getVar("none")));
        "#,
        &mut c,
    );
    let changed = [
        ("b", json!("12")),
        ("n", json!(6)),
        ("o", json!({"x": 1})),
        ("yes", json!(true)),
        ("nothing", json!(null)),
        ("p", json!("phttp://h")),
        ("missing", json!("undefined")),
    ];
    let mut expected = map(changed);
    let mut found = c.changes.runtime.clone();
    assert_eq!(found.remove("gone"), Some(None));
    let found: Values = found.into_iter().map(|(k, v)| (k, v.unwrap())).collect();
    assert_eq!(found, expected);
    expected.insert("a".into(), json!("1"));
    assert_eq!(c.scopes.runtime, expected);
    assert_eq!(
        c.changes.environment,
        [("token".into(), Some(json!("e1")))].into()
    );
    assert_eq!(
        c.changes.collection,
        [("list".into(), Some(json!([1, "{{a}}"])))].into()
    );
    assert_eq!(
        log(
            "bru.getVar('n') + 1, bru.getVar('o').x + 1, bru.getCollectionVar('list')",
            &mut c
        ),
        r#"7 2 [1,"1"]"#
    );
    assert_eq!(
        log(
            "bru.interpolate('{{n}} {{o}} {{yes}} {{nothing}} {{?Pin}}')",
            &mut c
        ),
        r#"6 {"x":1} true null 9"#
    );
}

#[test]
fn variables_are_checked_listed_and_deleted() {
    for (level, scope) in [("", "a"), ("Env", "host"), ("Collection", "team")] {
        let mut c = context();
        let code = format!(
            "bru.set{level}Var('o', {{ x: 1 }}); const o = bru.getAll{level}Vars(); o.o.x = 2; \
             bru.delete{level}Var('none'); \
             console.log(bru.has{level}Var('o'), bru.has{level}Var('toString'), bru.get{level}Var('o'), Object.keys(o)); \
             bru.delete{level}Var('o'); console.log(bru.has{level}Var('o')); \
             bru.deleteAll{level}Vars(); console.log(bru.getAll{level}Vars());"
        );
        ok(&code, &mut c);
        let lines: Vec<&str> = c.console.iter().map(|line| line.text.as_str()).collect();
        assert!(lines[0].starts_with(r#"true false {"x":1} ["#), "{lines:?}");
        assert!(lines[0].contains(&format!("\"{scope}\"")), "{lines:?}");
        assert_eq!(lines[1..], ["false", "{}"]);
        let changes = match level {
            "" => c.changes.runtime,
            "Env" => c.changes.environment,
            _ => c.changes.collection,
        };
        assert!(changes.values().all(Option::is_none), "{changes:?}");
        assert!(changes.contains_key(scope) && !changes.contains_key("none"));
    }
    let mut c = context();
    let code =
        "bru.deleteEnvVar('host'); bru.setCollectionVar('host', 'low'); bru.deleteEnvVar('over')";
    ok(code, &mut c);
    assert_eq!(
        log(
            "bru.interpolate('{{team}} {{over}}'), bru.getEnvVar('over')",
            &mut c
        ),
        "low/t own undefined"
    );
}

#[test]
fn set_env_var_needs_an_environment() {
    let mut c = context();
    c.scopes.environment = None;
    let e = run(r#"bru.setEnvVar("a", "b")"#, &mut c).unwrap_err();
    assert_eq!(e.message, "Error: No environment is selected.");
    assert!(c.changes.environment.is_empty());
    let code = "bru.deleteEnvVar('a'); bru.deleteAllEnvVars(); \
                bru.setVar('e', [bru.getEnvVar('host') ?? 'no', bru.hasEnvVar('host'), bru.getAllEnvVars()])";
    ok(code, &mut c);
    assert_eq!(c.scopes.runtime["e"], json!(["no", false, {}]));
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
    assert_eq!(c.scopes.runtime["url"], "{{host}}/users");
    assert_eq!(c.scopes.runtime["method"], "POST");
    assert_eq!(c.scopes.runtime["type"], "application/json");
    assert_eq!(c.scopes.runtime["none"], "undefined");
    assert_eq!(c.scopes.runtime["name"], "ada");
    assert_eq!(c.scopes.runtime["raw"], r#"{"name":"ada"}"#);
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
            timeout_ms: 3000,
            ..Default::default()
        }
    );
    let mut c = Context::default();
    ok(
        r#"bru.setVar("b", String(req.getBody())); req.setBody("plain")"#,
        &mut c,
    );
    assert_eq!(c.scopes.runtime["b"], "undefined");
    assert_eq!(c.request.body.as_deref(), Some("plain"));
    ok(r#"bru.setVar("t", req.getBody())"#, &mut c);
    assert_eq!(c.scopes.runtime["t"], "plain");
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
    assert_eq!(c.scopes.runtime["token"], "t1");
    assert_eq!(c.scopes.runtime["id"], 7);
    assert_eq!(c.scopes.runtime["status"], "201/201");
    assert_eq!(c.scopes.runtime["header"], "77application/json");
    assert_eq!(c.scopes.runtime["time"], "42/42");
    let mut c = Context {
        response: Some(Response {
            body: "not json".into(),
            ..response()
        }),
        ..context()
    };
    ok(r#"bru.setVar("b", res.getBody())"#, &mut c);
    assert_eq!(c.scopes.runtime["b"], "not json");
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
    for name in ["fetch", "process", "XMLHttpRequest", "std", "os"] {
        let mut c = context();
        ok(&format!("bru.setVar('t', typeof {name})"), &mut c);
        assert_eq!(c.scopes.runtime["t"], "undefined", "{name}");
    }
    let e = error("import os from 'os';");
    assert!(e.message.starts_with("SyntaxError"), "{}", e.message);
}

#[test]
fn scripts_do_not_share_state() {
    let mut c = context();
    ok("globalThis.leak = 1;", &mut c);
    ok("bru.setVar('t', typeof leak)", &mut c);
    assert_eq!(c.scopes.runtime["t"], "undefined");
}

#[test]
fn memory_is_limited() {
    let e = error("const a = []; while (true) { a.push(new Array(1000000).fill(1)); }");
    assert!(e.message.contains("memory"), "{}", e.message);
}

fn log(code: &str, context: &mut Context) -> String {
    context.console.clear();
    ok(&format!("console.log({code})"), context);
    context.console.last().unwrap().text.clone()
}

fn answered() -> Context {
    Context {
        response: Some(response()),
        ..context()
    }
}

#[test]
fn request_functions() {
    let mut c = context();
    c.request.url = "https://me:pw@API.test:8080/users/:id/:empty/:other?a=1&b=2?#top".into();
    for (code, expected) in [
        ("req.getHost()", "api.test:8080"),
        ("req.getPath()", "/users/7/:empty/:other"),
        ("req.getQueryString()", "a=1&b=2?"),
        (
            "req.getPathParams()[0]",
            r#"{"name":"id","value":"7","type":"path"}"#,
        ),
        ("req.getAuthMode(), req.getExecutionMode()", "basic cli"),
        ("req.getName(), req.name", "Create Create"),
        ("req.getTags(), req.tags", r#"["smoke"] ["smoke"]"#),
        ("req.getTimeout(), req.timeout", "3000 3000"),
        ("req.method, req.body.name", "POST ada"),
        ("req.headers", r#"{"Content-Type":"application/json"}"#),
    ] {
        assert_eq!(log(code, &mut c), expected, "{code}");
    }
    c.request.url = "{{Host}}".into();
    assert_eq!(
        log("req.getHost() + '|' + req.getPath() + '|'", &mut c),
        "{{Host}}||"
    );
    c.request.url = "http://a.test?x".into();
    assert_eq!(log("req.getPath() + req.getQueryString()", &mut c), "/x");
    ok("req.setTimeout(50.7); req.setMaxRedirects(2)", &mut c);
    assert_eq!(
        (c.request.timeout_ms, c.request.max_redirects),
        (50, Some(2))
    );
    ok("req.setTimeout('x'); req.setMaxRedirects(-1)", &mut c);
    assert_eq!(
        (c.request.timeout_ms, c.request.max_redirects),
        (0, Some(0))
    );
}

#[test]
fn request_header_functions() {
    let mut c = context();
    ok("req.setHeaders({ a: 1, B: 'x', c: 'y' })", &mut c);
    assert_eq!(
        log("req.getHeaders()", &mut c),
        r#"{"a":"1","B":"x","c":"y"}"#
    );
    ok(
        "req.deleteHeader('b'); req.deleteHeaders(['A', 'none'])",
        &mut c,
    );
    assert_eq!(c.request.headers, [("c".to_string(), "y".to_string())]);
}

#[test]
fn response_functions() {
    let mut c = answered();
    let headers = &mut c.response.as_mut().unwrap().headers;
    for value in ["a=1", "b=2"] {
        headers.push(("Set-Cookie".into(), value.into()));
        headers.push(("X-Id".into(), value.into()));
    }
    for (code, expected) in [
        ("res.getStatusText(), res.statusText", "Created Created"),
        ("res.getUrl(), res.url", "http://h/users http://h/users"),
        ("res.getHeader('SET-cookie')", r#"["a=1","b=2"]"#),
        ("res.headers['x-id']", "7, a=1, b=2"),
        ("res.getSize()", r#"{"header":121,"body":30,"total":151}"#),
        ("typeof res, res('user.id')", "function 7"),
    ] {
        assert_eq!(log(code, &mut c), expected, "{code}");
    }
    ok(
        "res.setBody({ a: 'é' }); console.log(res.body.a, res.getBody().a)",
        &mut c,
    );
    assert_eq!(c.console.last().unwrap().text, "é é");
    assert_eq!(log("res.getBody().a", &mut c), "é");
    assert_eq!(
        log("(res.setBody('é\\ud800'), res.getSize().body)", &mut c),
        "5"
    );
    assert_eq!(log("(res.setBody(null), res.getSize().body)", &mut c), "0");
    let mut c = answered();
    ok("req.disableParsingResponseJson()", &mut c);
    assert!(c.request.raw_response);
    assert_eq!(
        log("typeof res.body, typeof res.getBody()", &mut c),
        "string string"
    );
}

#[test]
fn the_body_query_of_bruno() {
    let mut c = answered();
    c.response.as_mut().unwrap().body = r#"{"id":0,"orders":[{"id":1,"items":[{"id":10,"n":2},{"id":11,"n":null}]},{"id":2,"items":[{"id":20,"n":5}]},null]}"#.into();
    for (code, expected) in [
        ("res('orders.id')", "[1,2]"),
        ("res('orders.items.id')", "[10,11,20]"),
        ("res('orders[1].items[0].n')", "5"),
        ("res('orders.0.id')", "1"),
        ("res('..id')", "[0,1,10,11,2,20]"),
        ("res('..items[0].id')", "10"),
        ("res('orders[?].id', { id: 2 })", "[2]"),
        ("res('..items[?].id', (i) => i.n > 1)", "[10,20]"),
        ("res('..items[?]', (i) => i.n)", "[2,5]"),
        ("res('orders[1][?]', (o) => o.id === 9)", "undefined"),
        ("res('none.id')", "undefined"),
        ("res('id.deeper')", "undefined"),
        ("res('orders.none')", "undefined"),
    ] {
        assert_eq!(
            log(&format!("String(JSON.stringify({code}))"), &mut c),
            expected,
            "{code}"
        );
    }
    let e = run("res('orders[?]')", &mut c).unwrap_err();
    assert_eq!(e.message, "Error: missing function for orders");
}

#[test]
fn header_lists() {
    let mut c = answered();
    c.request.headers = vec![("A".into(), "1".into()), ("b".into(), "2".into())];
    for (code, expected) in [
        ("l.get('a'), l.get('x')", "1 undefined"),
        ("l.one('B')", r#"{"key":"b","value":"2"}"#),
        ("l.idx(1).key, l.count()", "b 2"),
        (
            "l.has('B'), l.has('B', '3'), l.has({ key: 'a' })",
            "true false true",
        ),
        (
            "l.indexOf('B'), l.indexOf({ key: 'b', value: '3' }), l.indexOf('x')",
            "1 -1 -1",
        ),
        ("l.find((h) => h.value === '2').key", "b"),
        ("l.filter((h) => h.value > 1).length", "1"),
        ("l.map((h) => h.key)", r#"["A","b"]"#),
        ("l.reduce((sum, h) => sum + h.value, '')", "12"),
        ("l.toObject()", r#"{"A":"1","b":"2"}"#),
        (
            "l.toString()",
            "A: 1
b: 2
",
        ),
        ("l", r#"[{"key":"A","value":"1"},{"key":"b","value":"2"}]"#),
        ("res.headerList.get('X-ID')", "7"),
    ] {
        assert_eq!(
            log(&format!("...((l) => [{code}])(req.headerList)"), &mut c),
            expected,
            "{code}"
        );
    }
    for (code, expected) in [
        (
            "l.each((h) => l.add(h.key + 'x', h.value)); l.remove('A')",
            "b=2 Ax=1 bx=2",
        ),
        (
            "console.log(l.upsert('a', 3), l.upsert({ key: 'n', value: 4 }), l.upsert({}))",
            "a=3 b=2 n=4",
        ),
        (
            "l.add('c: 5'); l.add('bad'); l.remove({ key: 'b' })",
            "A=1 c=5",
        ),
        ("l.remove((h) => h.value === '1')", "b=2"),
        ("l.populate('a: 9\\nz: 8\\n'); l.populate(5)", "A=1 b=2 z=8"),
        ("l.repopulate([{ key: 'q', value: 1 }, null])", "q=1"),
        ("l.assimilate([{ key: 'B', value: 7 }], true)", "B=7"),
        (
            "l.assimilate(res.headerList); l.assimilate(5, true)",
            "A=1 b=2 content-type=application/json x-id=7",
        ),
    ] {
        let mut c = c.clone();
        ok(&format!("const l = req.headerList; {code}"), &mut c);
        let found: Vec<String> = c
            .request
            .headers
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        assert_eq!(found.join(" "), expected, "{code}");
    }
    let e = run("res.headerList.add('a', 'b')", &mut c).unwrap_err();
    assert!(e.message.contains("read-only"), "{}", e.message);
}

#[test]
fn information_and_variable_levels() {
    let mut c = context();
    for (code, expected) in [
        (
            "bru.getEnvName(), bru.getCollectionName(), bru.cwd()",
            "local Shop /shop",
        ),
        ("bru.isSafeMode()", "true"),
        ("bru.getCollectionVar('team')", "http://h/t"),
        ("bru.getFolderVar('f'), bru.getRequestVar('over')", "1 own"),
        ("String(bru.getFolderVar('toString'))", "undefined"),
        (
            "bru.utils.minifyJson('{ \"a\": 1 }'), bru.utils.minifyJson([1, 2])",
            r#"{"a":1} [1,2]"#,
        ),
        (
            "bru.utils.minifyXml(' <a>\\n  <b>x y</b>\\n</a> ')",
            "<a><b>x y</b></a>",
        ),
    ] {
        assert_eq!(log(code, &mut c), expected, "{code}");
    }
    for (code, message) in [
        ("bru.utils.minifyJson(null)", "Error: Failed to minify"),
        (
            "bru.utils.minifyJson('{')",
            "Error: Failed to minify JSON: ",
        ),
        ("bru.utils.minifyXml(5)", "Error: Failed to minify XML: "),
    ] {
        let e = error(code).message;
        assert!(e.starts_with(message), "{e}");
    }
    c.info.environment = None;
    assert_eq!(log("String(bru.getEnvName())", &mut c), "undefined");
}

#[test]
fn interpolation() {
    let mut c = context();
    for (code, expected) in [
        (
            "bru.interpolate('{{team}}/{{a}}/{{none}}')",
            "http://h/t/1/{{none}}",
        ),
        ("bru.interpolate({ x: '{{a}}' })", r#"{"x":"1"}"#),
        ("bru.interpolate('{{$guid}}').length", "36"),
        ("bru.interpolate(5), bru.interpolate('')", "5 "),
        ("(bru.setVar('v', '{{a}}!'), bru.getVar('v'))", "1!"),
        (
            "(bru.setEnvVar('host', 'new'), bru.interpolate('{{team}}'))",
            "new/t",
        ),
        (
            "(bru.setEnvVar('over', 'changed'), bru.interpolate('{{over}}'))",
            "own",
        ),
        ("bru.getEnvVar('host')", "new"),
    ] {
        assert_eq!(log(code, &mut c), expected, "{code}");
    }
}

#[test]
fn variable_names_are_checked() {
    for code in [
        "bru.setVar('a b', 1)",
        "bru.getVar('a b')",
        "bru.setEnvVar('a b', 1)",
    ] {
        let e = error(code).message;
        assert!(e.contains("\"a b\" contains invalid characters"), "{e}");
    }
    assert_eq!(
        error("bru.setVar('', 1)").message,
        "Error: A variable needs a name."
    );
}

#[test]
fn sleep_does_not_count_for_the_time_limit() {
    let limit = Duration::from_millis(150);
    let start = Instant::now();
    let mut c = context();
    let code =
        "await bru.sleep(300); await bru.sleep('x'); await bru.sleep(-5); bru.setVar('s', 1);";
    run_with_limit(code, &mut c, limit).unwrap();
    assert!(start.elapsed() >= Duration::from_millis(300));
    assert_eq!(c.scopes.runtime["s"], 1);
    let e = run_with_limit("await bru.sleep(100); while (true) {}", &mut c, limit).unwrap_err();
    assert_eq!(e.message, "The script ran longer than 0.15 seconds.");
    for code in [
        "await bru.sleep(60001)",
        "await bru.sleep(10); await bru.sleep(Infinity)",
    ] {
        let message = error(code).message;
        assert_eq!(message, "Error: The script waits longer than 60 seconds.");
    }
    assert_eq!(
        log("typeof __sleep, typeof __fill", &mut c),
        "undefined undefined"
    );
}

#[test]
fn a_broken_character_does_not_stop_the_script() {
    let mut c = context();
    ok(
        "bru.setVar('half', '\\ud83d'); console.log('\\ud83d')",
        &mut c,
    );
    assert_eq!(c.scopes.runtime["half"], "\u{fffd}");
    assert_eq!(c.console[0].text, "\u{fffd}");
}

#[test]
fn scripts_control_the_run() {
    let mut c = context();
    ok("bru.runner.setNextRequest('Login')", &mut c);
    let next = |name: Option<&str>| Flow {
        next: Some(name.map(String::from)),
        ..Default::default()
    };
    assert_eq!(c.flow, next(Some("Login")));
    ok("", &mut c);
    assert_eq!(c.flow, next(Some("Login")));
    ok("bru.setNextRequest(null)", &mut c);
    assert_eq!(c.flow, next(None));
    ok("", &mut c);
    assert_eq!(c.flow, next(None));
    ok(
        "bru.setNextRequest(undefined); bru.runner.skipRequest(); bru.runner.stopExecution()",
        &mut c,
    );
    let expected = Flow {
        skip: true,
        stop: true,
        next: None,
    };
    assert_eq!(c.flow, expected);
}

#[test]
fn a_fail_function_keeps_its_script() {
    let mut c = context();
    assert!(run_before("req.onFail()", &mut c).unwrap().is_none());
    let e = run_before("req.onFail(5)", &mut c).err().unwrap();
    assert_eq!(e.message, "Error: 5 is not a function");
    let code = "let count = 1; bru.setVar('a', 'old'); console.log('first'); \
                req.onFail(async (error) => { await null; count += 1; \
                bru.setVar('seen', [error.message, count, bru.getVar('a'), req.getUrl(), bru.hasVar('b')]); })";
    let handler = run_before(code, &mut c).unwrap().unwrap();
    ok(
        "bru.setVar('a', 'new'); req.setUrl('u'); test('later', () => {})",
        &mut c,
    );
    c.scopes.environment = None;
    handler.call("no \"answer\"", &mut c).unwrap();
    assert_eq!(
        c.scopes.runtime["seen"],
        json!(["no \"answer\"", 2, "new", "u", false])
    );
    assert_eq!(c.scopes.runtime["a"], "new");
    assert_eq!((c.console.len(), c.tests.len()), (1, 1));
    let code = "req.onFail(() => { throw new Error('bad') })";
    let handler = run_before(code, &mut c).unwrap().unwrap();
    assert_eq!(handler.call("x", &mut c).unwrap_err().message, "Error: bad");
}

#[test]
fn scripts_read_test_and_assertion_results() {
    let check = |name: &str| Check {
        name: name.into(),
        detail: "no".into(),
        outcome: Outcome::Failed,
    };
    let mut c = context();
    c.tests = vec![check("other phase"), check("collection")];
    c.phase_start = 1;
    c.assertions = vec![json!({"status": "pass", "lhsExpr": "res.status"})];
    let code = "test('a', () => {}); bru.setVar('tests', await bru.getTestResults()); \
                bru.setVar('assertions', await bru.getAssertionResults());";
    ok(code, &mut c);
    assert_eq!(
        c.scopes.runtime["tests"],
        json!({
            "summary": {"total": 2, "passed": 1, "failed": 1, "skipped": 0},
            "results": [
                {"status": "fail", "description": "collection", "error": "no"},
                {"status": "pass", "description": "a"},
            ],
        })
    );
    assert_eq!(c.scopes.runtime["assertions"]["summary"]["passed"], 1);
    assert_eq!(
        c.scopes.runtime["assertions"]["results"],
        json!(c.assertions)
    );
    assert_eq!(Outcome::Unsupported.word(), "unsupported");
}

type Calls = Rc<RefCell<Vec<(String, Value)>>>;

fn with_host(answer: impl Fn(&str, &Value) -> Result<Value, String> + 'static) -> (Context, Calls) {
    let calls = Calls::default();
    let log = calls.clone();
    let host = move |call: &str, input: &Value| {
        log.borrow_mut().push((call.into(), input.clone()));
        answer(call, input)
    };
    let c = Context {
        host: Some(Rc::new(host)),
        ..context()
    };
    (c, calls)
}

#[test]
fn scripts_send_requests() {
    let (mut c, calls) = with_host(|_, input| {
        let status = if input["url"] == "http://bad" {
            500
        } else {
            200
        };
        if input["url"] == "http://down" {
            return Err("no answer".into());
        }
        Ok(
            json!({"status": status, "statusText": "S", "headers": [["X-A", "1"], ["Set-Cookie", "c"]], "body": "[1]", "time": 5}),
        )
    });
    for (code, expected) in [
        (
            "'http://a'",
            json!({"method": "GET", "url": "http://a", "headers": [["Accept", "application/json, text/plain, */*"]], "body": null}),
        ),
        (
            "{ method: 'post', url: 'u#x', params: { t: new Date(0), n: null, u: undefined, l: [1, { a: 2 }], q: 'a b' }, data: { a: '\\ud83d' }, headers: { accept: 'x', skip: null, N: 5 }, timeout: 9 }",
            json!({"method": "POST", "url": "u?t=1970-01-01T00:00:00.000Z&n=&l%5B%5D=1&l%5B1%5D%5Ba%5D=2&q=a+b", "headers": [["accept", "x"], ["N", "5"], ["Content-Type", "application/json"]], "body": "{\"a\":\"\\ud83d\"}", "timeout": 9}),
        ),
        (
            "{ baseURL: 'http://b/', data: 'x', headers: { accept: 'x' } }",
            json!({"method": "GET", "url": "http://b/", "body": "x", "headers": [["accept", "x"], ["Content-Type", "application/x-www-form-urlencoded"]]}),
        ),
        (
            "{ baseURL: 'http://b/', url: '//c', data: { a: '!~' }, headers: { accept: 'x', 'content-type': 'application/x-www-form-urlencoded' } }",
            json!({"url": "//c", "body": "a=%21%7E"}),
        ),
    ] {
        ok(&format!("await bru.sendRequest({code})"), &mut c);
        let (name, input) = calls.borrow_mut().pop().unwrap();
        assert_eq!(name, "send");
        for (key, value) in expected.as_object().unwrap() {
            assert_eq!(input[key], *value, "{key} of {code}");
        }
    }
    ok(
        "bru.setVar('r', await bru.sendRequest({ url: 'http://bad', validateStatus: () => true })); \
         bru.setVar('any', (await bru.sendRequest({ url: 'http://bad', validateStatus: null })).status); \
         await bru.sendRequest('http://bad', (e, r) => bru.setVar('e', [e, r]));",
        &mut c,
    );
    let response = json!({"status": 500, "statusText": "S", "headers": {"x-a": "1", "set-cookie": ["c"]}, "data": [1], "responseTime": 5});
    assert_eq!(c.scopes.runtime["r"], response);
    assert_eq!(c.scopes.runtime["any"], 500);
    assert_eq!(
        c.scopes.runtime["e"],
        json!([{"message": "Request failed with status code 500", "code": "ERR_BAD_RESPONSE", "status": 500, "response": response}, null])
    );
    let e = run("await bru.sendRequest('http://down')", &mut c).unwrap_err();
    assert_eq!(e.message, "Error: no answer");
    let e = error("await bru.sendRequest('x')");
    assert_eq!(e.message, "Error: This function is not available here.");
}

#[test]
fn a_request_does_not_count_for_the_time_limit() {
    let (mut c, _) = with_host(|_, _| {
        std::thread::sleep(Duration::from_millis(300));
        Ok(json!({"status": 200, "headers": [], "body": ""}))
    });
    let limit = Duration::from_millis(150);
    run_with_limit("await bru.sendRequest('x')", &mut c, limit).unwrap();
}

#[test]
fn scripts_run_other_requests() {
    let (mut c, calls) = with_host(|_, input| {
        let response = match input["path"].as_str() {
            Some("ok") => {
                json!({"status": 200, "statusText": "OK", "headers": [["A", "b"]], "body": "x", "url": "u", "time": 1, "size": 2})
            }
            _ => {
                json!({"status": "error", "statusText": null, "error": "no", "time": 0, "size": 0})
            }
        };
        Ok(json!({
            "response": response,
            "changes": {"runtime": {"a": [], "n": [5]}, "environment": {"host": ["new"]}, "collection": {}},
            "console": [["log", "inner"]],
        }))
    });
    ok("bru.setVar('r', await bru.runRequest('ok'))", &mut c);
    assert_eq!(
        c.scopes.runtime["r"],
        json!({"status": 200, "statusText": "OK", "headers": {"a": "b"}, "data": "x", "url": "u", "responseTime": 1, "duration": 1, "size": 2})
    );
    let (name, input) = calls.borrow()[0].clone();
    assert_eq!(name, "run");
    assert_eq!(input["scopes"]["runtime"], json!({"a": "1"}));
    assert_eq!(c.changes.runtime["a"], None);
    assert_eq!(c.changes.runtime["n"], Some(json!(5)));
    assert_eq!(c.changes.environment["host"], Some(json!("new")));
    assert_eq!(c.console[0].text, "inner");
    ok("bru.setVar('r', await bru.runRequest('bad'))", &mut c);
    assert_eq!(
        c.scopes.runtime["r"],
        json!({"status": "error", "statusText": null, "headers": null, "data": null, "url": null, "responseTime": 0, "duration": 0, "size": 0, "error": "no"})
    );
}

#[test]
fn scripts_use_cookies() {
    let (mut c, calls) = with_host(|call, input| match (call, input["url"].as_str()) {
        ("cookies.get", Some("bad")) => Err("not valid".into()),
        ("cookies.get", _) => Ok(json!([
            {"key": "a", "value": "1", "expires": null},
            {"key": "B", "value": "2", "expires": 0},
        ])),
        _ => Ok(json!(null)),
    });
    for (code, expected) in [
        (
            "bru.cookies.get('a'), bru.cookies.has('b'), bru.cookies.count()",
            "1 false 2",
        ),
        (
            "bru.cookies, bru.cookies.toString()",
            r#"[{"key":"a","value":"1","expires":"Infinity"},{"key":"B","value":"2","expires":"1970-01-01T00:00:00.000Z"}] a=1; B=2"#,
        ),
        (
            "bru.cookies.toObject(), bru.cookies.indexOf('B')",
            r#"{"a":"1","B":"2"} 1"#,
        ),
        (
            "(await bru.cookies.jar().getCookie('{{host}}/x', 'a')).value",
            "1",
        ),
        (
            "await bru.cookies.jar().hasCookie('u', 'b'), await bru.cookies.jar().getCookie('u', 'b')",
            "false null",
        ),
        ("(await bru.cookies.jar().getCookies('u')).length", "2"),
    ] {
        assert_eq!(log(code, &mut c), expected, "{code}");
    }
    let urls: Vec<_> = calls
        .borrow()
        .iter()
        .map(|(_, input)| input["url"].clone())
        .collect();
    assert_eq!(urls[0], "http://h/users");
    assert!(urls.contains(&json!("http://h/x")));
    let set = |url: &str, cookies: Value| ("cookies.set", json!({"url": url, "cookies": cookies}));
    let main = "http://h/users";
    let plain = json!([{"key": "k", "value": "v", "expires": null}]);
    for (code, expected) in [
        (
            "bru.cookies.add({ key: 'k', value: 'v' })",
            set(main, plain.clone()),
        ),
        (
            "bru.cookies.append({ name: 'k', value: 'v' })",
            set(
                main,
                json!([{"name": "k", "key": "k", "value": "v", "expires": null}]),
            ),
        ),
        (
            "bru.cookies.upsert({ key: 'k', expires: new Date(5) })",
            set(main, json!([{"key": "k", "value": "", "expires": 5}])),
        ),
        (
            "bru.cookies.remove('k')",
            ("cookies.delete", json!({"url": main, "name": "k"})),
        ),
        (
            "bru.cookies.delete('k')",
            ("cookies.delete", json!({"url": main, "name": "k"})),
        ),
        (
            "bru.cookies.clear()",
            ("cookies.delete", json!({ "url": main })),
        ),
        (
            "bru.cookies.jar().setCookie('u', 'k', 'v')",
            set("u", plain.clone()),
        ),
        (
            "bru.cookies.jar().setCookie('u', 'k', () => {})",
            set("u", json!([{"key": "k", "value": "", "expires": null}])),
        ),
        (
            "bru.cookies.jar().setCookies('u', [{ key: 'k', value: 'v' }])",
            set("u", plain),
        ),
        (
            "bru.cookies.jar().deleteCookie('u', 'k')",
            ("cookies.delete", json!({"url": "u", "name": "k"})),
        ),
        (
            "bru.cookies.jar().deleteCookies('u')",
            ("cookies.delete", json!({"url": "u"})),
        ),
        ("bru.cookies.jar().clear()", ("cookies.clear", json!({}))),
    ] {
        ok(&format!("await {code}"), &mut c);
        let (name, input) = calls.borrow_mut().pop().unwrap();
        assert_eq!((name.as_str(), input), expected, "{code}");
    }
    calls.borrow_mut().clear();
    ok("await bru.cookies.remove()", &mut c);
    assert!(calls.borrow().is_empty());
    for (code, message) in [
        ("bru.cookies.add('x')", "The cookie must be an object."),
        ("bru.cookies.add({})", "A cookie needs a key."),
        (
            "bru.cookies.jar().getCookie('u')",
            "The URL and the cookie name are required.",
        ),
        (
            "bru.cookies.jar().setCookies('u', 5)",
            "setCookies needs a list of cookies.",
        ),
        ("bru.cookies.jar().getCookies('bad')", "not valid"),
    ] {
        let e = run(&format!("await {code}"), &mut c).unwrap_err();
        assert_eq!(e.message, format!("Error: {message}"));
    }
    ok(
        "await bru.cookies.jar().getCookies('bad', (e, r) => bru.setVar('e', [e.message, r])); req.setUrl('bad'); bru.setVar('n', bru.cookies.count())",
        &mut c,
    );
    assert_eq!(c.scopes.runtime["e"], json!(["not valid", null]));
    assert_eq!(c.scopes.runtime["n"], 0);
}

#[test]
fn scripts_use_the_iteration() {
    let mut c = context();
    let code = "const d = bru.runner.iterationData; bru.runner.iterationIndex, bru.runner.totalIterations, d.get()";
    let (setup, values) = code.split_once("; ").unwrap();
    ok(&format!("{setup}; console.log({values})"), &mut c);
    assert_eq!(c.console.pop().unwrap().text, "undefined undefined {}");
    c.info.iteration = Some((1, 3));
    c.scopes.iteration = map([("a", json!("row")), ("n", json!(2))]);
    ok(
        "const d = bru.runner.iterationData;
        bru.setVar('all', [bru.runner.iterationIndex, bru.runner.totalIterations, d.get('n'), d.has('n'), d.has('z'), d.stringify(), bru.interpolate('{{a}}')]);
        d.set('new', { x: 1 }); d.set('empty', undefined); d.unset('n');
        bru.setVar('after', d.get());",
        &mut c,
    );
    let all = json!([1, 3, 2, true, false, r#"{"a":"row","n":2}"#, "row"]);
    assert_eq!(c.scopes.runtime["all"], all);
    assert_eq!(
        c.scopes.runtime["after"],
        json!({"a": "row", "new": {"x": 1}})
    );
    assert_eq!(
        c.scopes.iteration,
        map([("a", json!("row")), ("new", json!({"x": 1}))])
    );
}

#[test]
fn scripts_use_global_variables() {
    let mut c = context();
    c.scopes.global = Some([("g".into(), json!(1)), ("h".into(), json!("{{g}}!"))].into());
    let code = "bru.getGlobalEnvVar('g') + 1, bru.getGlobalEnvVar('h'), bru.interpolate('{{g}}'), bru.hasGlobalEnvVar('none')";
    assert_eq!(log(code, &mut c), "2 1! 1 false");
    let code = "bru.setGlobalEnvVar('n', [1]), bru.deleteGlobalEnvVar('g'), JSON.stringify(bru.getAllGlobalEnvVars())";
    assert!(log(code, &mut c).ends_with(r#"{"h":"{{g}}!","n":[1]}"#));
    assert_eq!(c.changes.global["n"], Some(json!([1])));
    assert_eq!(c.changes.global["g"], None);
    let code = "bru.deleteAllGlobalEnvVars(), Object.keys(bru.getAllGlobalEnvVars()).length";
    assert!(log(code, &mut c).ends_with('0'));
    c.scopes.global = None;
    let code = "bru.setGlobalEnvVar('n', 1), bru.getGlobalEnvVar('n'), bru.interpolate('{{n}}')";
    assert_eq!(log(code, &mut c).trim(), "undefined 1 1");
    assert_eq!(log("bru.getGlobalEnvVar('n')", &mut c), "1");
    let error = run("bru.setEnvVar('n', 1)", &mut {
        c.scopes.environment = None;
        c
    });
    let text = error.unwrap_err().message;
    assert!(text.contains("No environment is selected."), "{text}");
}

#[test]
fn console_shows_every_value() {
    let code = "undefined, null, 10n, { a: 1n }, new TypeError('bad'), Symbol('s'), ((o) => (o.o = o))({}), Math.max, NaN";
    let text = log(code, &mut context());
    assert!(
        text.starts_with(
            r#"undefined null 10n {"a":"1n"} TypeError: bad Symbol(s) [object Object] function max() {"#
        ),
        "{text}"
    );
    assert!(text.ends_with("NaN"), "{text}");
}

#[test]
fn timers_run_in_order() {
    let mut c = context();
    let start = Instant::now();
    ok(
        "setTimeout((a) => console.log('late', a), 60, 'x'); const gone = setTimeout(() => console.log('gone')); clearTimeout(gone); clearTimeout(99); setTimeout(() => { console.log('soon'); throw new Error('bad'); }, 5); await new Promise((done) => setTimeout(done, 20)); console.log('end')",
        &mut c,
    );
    assert!(start.elapsed() >= Duration::from_millis(60));
    let lines: Vec<_> = c.console.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(lines, ["soon", "Error: bad", "end", "late x"]);
    assert_eq!(c.console[1].level, Level::Error);
}

#[test]
fn timers_have_limits() {
    let mut c = context();
    ok("setTimeout(() => {}, 61000)", &mut c);
    assert_eq!(
        c.console[0].text,
        "Error: The script waits longer than 60 seconds."
    );
    let code = "const again = () => setTimeout(again); again();";
    let error = run_with_limit(code, &mut context(), Duration::from_millis(200)).unwrap_err();
    assert_eq!(error.message, "The script ran longer than 0.2 seconds.");
}

#[test]
fn large_responses_reach_the_script() {
    let row = r#"{"id":1,"name":"user","text":"Lorem ipsum dolor sit amet, consectetur"},"#;
    let body = format!("[{}{{}}]", row.repeat(200_000));
    let mut c = context();
    let response = c.response.insert(response());
    response.body = body.clone();
    ok("bru.setVar('n', res.getBody().length)", &mut c);
    assert_eq!(c.scopes.runtime["n"], json!(200_001));
    assert_eq!(c.response.unwrap().body, body);
}

#[test]
fn a_full_memory_is_an_error() {
    let code = "globalThis.keep = []; for (;;) keep.push(new Array(1000).fill(1))";
    let error = run(code, &mut context()).unwrap_err();
    assert!(error.message.contains("memory"), "{}", error.message);
}
