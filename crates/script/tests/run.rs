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
            collection: map([("team", json!("{{host}}/t")), ("over", json!("low"))]),
            environment: Some(map([("host", json!("http://h")), ("over", json!("env"))])),
            folder: map([("f", json!("1"))]),
            request: map([("over", json!("own"))]),
            runtime: map([("a", json!("1"))]),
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
        "low/t own "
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
        ("l.get('a'), l.get('x')", "1 "),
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
