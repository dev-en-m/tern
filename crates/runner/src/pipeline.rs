use std::path::Path;
use std::time::{Duration, SystemTime};

use collection::{
    Auth, AuthField, Body, BodyField, Changes, GraphqlBody, HttpDetails, KeyValue, ParamKind,
    ScriptLevel,
};
use engine::{EngineError, Response, Sent, SentSlot, Variables};
use script::{
    Assertion, Check, ConsoleLine, Context, FailHandler, Flow, Level, Outcome as Checked,
    ScriptError,
};
use serde_json::Value;

use crate::exchange::Log;
use crate::{Exchange, Prepared, Source, requests};

pub struct Outcome {
    pub result: Result<Response, EngineError>,
    pub tests: Vec<Check>,
    pub console: Vec<ConsoleLine>,
    pub script_error: Option<String>,
    pub changes: Changes,
    pub flow: Flow,
    pub sent: Option<Sent>,
    pub exchanges: Vec<Exchange>,
    pub visuals: Vec<Value>,
}

impl Outcome {
    pub fn status(&self) -> String {
        let status = match &self.result {
            Ok(r) => format!("{} {}", r.status, r.status_text).trim().to_string(),
            Err(e) => e.to_string(),
        };
        match &self.script_error {
            Some(error) => format!("{status}. {error}"),
            None => status,
        }
    }
}

fn text_body(http: &HttpDetails) -> Option<String> {
    match &http.body {
        Some(BodyField::Known(Body::Json { data })) => Some(engine::strip_json_comments(data)),
        Some(BodyField::Known(
            Body::Text { data } | Body::Xml { data } | Body::Sparql { data },
        )) => Some(data.clone()),
        Some(BodyField::Known(Body::Graphql(body))) => Some(
            serde_json::json!({
                "query": body.query.as_deref().unwrap_or_default(),
                "variables": body.variables.as_deref().unwrap_or("{}"),
            })
            .to_string(),
        ),
        _ => None,
    }
}

fn graphql_body(text: &str) -> Option<GraphqlBody> {
    let body: GraphqlBody = serde_json::from_str(text).ok()?;
    (body.query.is_some() && body.variables.is_some() && body.other.is_empty()).then_some(body)
}

fn apply_body(http: &mut HttpDetails, before: Option<String>, after: Option<String>) {
    let Some(text) = after.filter(|text| Some(text) != before.as_ref()) else {
        return;
    };
    if let (Some(BodyField::Known(Body::Graphql(body))), Some(changed)) =
        (&mut http.body, graphql_body(&text))
    {
        *body = changed;
        return;
    }
    match &mut http.body {
        Some(BodyField::Known(
            Body::Json { data } | Body::Text { data } | Body::Xml { data } | Body::Sparql { data },
        )) => *data = text,
        body => {
            *body = Some(BodyField::Known(
                if serde_json::from_str::<serde_json::Value>(&text).is_ok() {
                    Body::Json { data: text }
                } else {
                    Body::Text { data: text }
                },
            ))
        }
    }
}

fn auth_mode(auth: Option<&AuthField>) -> &'static str {
    match auth {
        Some(AuthField::Known(auth)) => match auth {
            Auth::Basic { .. } => "basic",
            Auth::Bearer { .. } => "bearer",
            Auth::Digest { .. } => "digest",
            Auth::Wsse { .. } => "wsse",
            Auth::Apikey { .. } => "apikey",
            Auth::Ntlm { .. } => "ntlm",
            Auth::Oauth1(_) => "oauth1",
            Auth::Oauth2(_) => "oauth2",
            Auth::Awsv4(_) => "awsv4",
            Auth::EdgeGrid(_) => "edgegrid",
        },
        _ => "none",
    }
}

fn to_request(http: &HttpDetails) -> script::Request {
    script::Request {
        method: http.method.clone().unwrap_or_else(|| "GET".into()),
        url: http.url.clone().unwrap_or_default(),
        headers: http
            .headers
            .iter()
            .filter(|h| h.disabled != Some(true))
            .map(|h| (h.name.clone(), h.value.clone()))
            .collect(),
        body: text_body(http),
        ..Default::default()
    }
}

fn authorization(request: &script::Request) -> Option<&str> {
    request
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        .map(|(_, value)| value.as_str())
}

fn apply_request(http: &mut HttpDetails, request: script::Request) {
    let before = text_body(http);
    http.method = Some(request.method);
    http.url = Some(request.url);
    let kept = |name: &str| {
        let mut names = request.headers.iter().map(|(name, _)| name);
        names.any(|other| other.eq_ignore_ascii_case(name))
    };
    http.headers
        .retain(|h| h.disabled == Some(true) || kept(&h.name));
    for (name, value) in request.headers {
        match http
            .headers
            .iter_mut()
            .find(|h| h.disabled != Some(true) && h.name.eq_ignore_ascii_case(&name))
        {
            Some(header) => header.value = value,
            None => http.headers.push(KeyValue {
                name,
                value,
                disabled: None,
                other: Default::default(),
            }),
        }
    }
    apply_body(http, before, request.body);
}

fn to_response(response: &engine::Response) -> script::Response {
    script::Response {
        status: response.status,
        status_text: response.status_text.clone(),
        url: response.url.clone(),
        headers: response.headers.clone(),
        body: String::from_utf8_lossy(&response.body).into_owned(),
        bytes: response.body.as_slice().into(),
        time_ms: response.duration.as_millis() as u64,
        size: response.size_bytes,
    }
}

fn describe(level: &ScriptLevel, kind: &str, error: ScriptError) -> String {
    let line = error
        .line
        .map(|n| format!(", line {n}"))
        .unwrap_or_default();
    format!("Script error ({level}, {kind}{line}): {}", error.message)
}

fn run_before(
    scripts: &[(ScriptLevel, String)],
    context: &mut Context,
) -> Result<Option<FailHandler>, EngineError> {
    let mut handler = None;
    for (level, code) in scripts {
        let new = script::run_before(code, context)
            .map_err(|e| EngineError::Script(describe(level, "before-request", e)))?;
        handler = new.or(handler);
    }
    if context.flow.skip {
        context.flow.next = None;
        return Err(EngineError::Skipped);
    }
    Ok(handler)
}

fn on_fail(handler: Option<FailHandler>, error: &EngineError, context: &mut Context) {
    let Some(handler) = handler else { return };
    if let Err(problem) = handler.call(&error.to_string(), context) {
        context.console.push(ConsoleLine {
            level: Level::Error,
            text: format!("The function of req.onFail failed. {}", problem.message),
        });
    }
}

fn assertion_results(assertions: &[Assertion], checks: &[Check]) -> Vec<Value> {
    let rows = assertions.iter().zip(checks);
    rows.map(|(assertion, check)| {
        let (operator, operand) = (&assertion.operator, &assertion.expected);
        let mut row = serde_json::json!({
            "status": "pass",
            "lhsExpr": assertion.expression,
            "rhsExpr": format!("{operator} {operand}").trim(),
            "operator": operator,
            "rhsOperand": operand,
        });
        if check.outcome != Checked::Passed {
            row["status"] = "fail".into();
            row["error"] = check.detail.clone().into();
        }
        row
    })
    .collect()
}

fn run_all(
    scripts: &[(ScriptLevel, String)],
    kind: &str,
    context: &mut Context,
) -> Result<(), String> {
    context.phase_start = context.tests.len();
    for (level, code) in scripts {
        script::run(code, context).map_err(|e| describe(level, kind, e))?;
    }
    Ok(())
}

fn run_actions(actions: &[(String, String)], context: &mut Context) -> Vec<String> {
    actions
        .iter()
        .filter_map(|(name, expression)| {
            let code = format!(
                "bru.setVar({}, (0, eval)({}));",
                Value::from(name.as_str()),
                Value::from(format!("({expression})"))
            );
            let error = script::run(&code, context).err()?;
            Some(format!("Action error (variable {name}): {}", error.message))
        })
        .collect()
}

fn assertions(prepared: &Prepared, variables: &Variables) -> Vec<Assertion> {
    prepared
        .assertions
        .iter()
        .filter(|a| a.disabled != Some(true))
        .map(|a| Assertion {
            expression: a.expression.clone().unwrap_or_default(),
            operator: a.operator.clone().unwrap_or_default(),
            expected: match &a.value {
                None => String::new(),
                Some(Value::String(text)) => engine::interpolate_text(text, variables),
                Some(other) => other.to_string(),
            },
        })
        .collect()
}

fn json_warning(sent: &Sent) -> Option<ConsoleLine> {
    let kind = sent.headers.iter().find(|(name, _)| name == "content-type");
    kind.filter(|(_, kind)| kind.contains("json") && !sent.body.is_empty())?;
    let error = serde_json::from_slice::<Value>(&sent.body).err()?;
    Some(ConsoleLine {
        level: Level::Warn,
        text: format!("The JSON body is not valid: {error}. Tern sent it as it is."),
    })
}

pub fn execute(prepared: &Prepared, base_dir: &Path) -> Outcome {
    let path_params = prepared.http.params.iter();
    let path_params = path_params.filter(|p| p.kind == ParamKind::Path && p.disabled != Some(true));
    let log = Log::default();
    let mut context = Context {
        info: script::Info {
            auth: auth_mode(prepared.http.auth.as_ref()).into(),
            path_params: path_params
                .map(|p| (p.name.clone(), p.value.clone()))
                .collect(),
            ..prepared.info.clone()
        },
        request: script::Request {
            timeout_ms: prepared.options.timeout.as_millis() as u64,
            ..to_request(&prepared.http)
        },
        scopes: prepared.scopes.clone(),
        host: Some(requests::host(prepared, base_dir, &log)),
        ..Default::default()
    };
    let before = run_before(&prepared.scripts.before, &mut context);
    let earlier = log.borrow().len();
    let time = SystemTime::now();
    let mut http = prepared.http.clone();
    let mut options = prepared.options.clone();
    let sent = SentSlot::default();
    options.sent = Some(sent.clone());
    let result = before.and_then(|handler| {
        if matches!(http.auth, Some(AuthField::Known(Auth::Bearer { .. })))
            && authorization(&context.request) != authorization(&to_request(&http))
        {
            http.auth = None;
        }
        apply_request(&mut http, context.request.clone());
        options.variables = context.scopes.texts();
        if context.request.timeout_ms > 0 {
            options.timeout = Duration::from_millis(context.request.timeout_ms);
        }
        if let Some(count) = context.request.max_redirects {
            options.follow_redirects = true;
            options.max_redirects = count as usize;
        }
        engine::send(&http, base_dir, &options)
            .inspect_err(|error| on_fail(handler, error, &mut context))
    });
    let mut tests = Vec::new();
    let mut errors = Vec::new();
    if let Ok(response) = &result {
        context.response = Some(to_response(response));
        errors.extend(run_actions(&prepared.actions, &mut context));
        errors.extend(run_all(&prepared.scripts.after, "after-response", &mut context).err());
        let assertions = assertions(prepared, &context.scopes.texts());
        match script::check(&assertions, &context) {
            Ok(checks) => {
                context.assertions = assertion_results(&assertions, &checks);
                tests = checks;
            }
            Err(error) => errors.push(describe(&ScriptLevel::Request, "assertions", error)),
        }
        errors.extend(run_all(&prepared.scripts.tests, "tests", &mut context).err());
    }
    tests.append(&mut context.tests);
    let sent = sent.lock().unwrap().take();
    let mut exchanges = log.take();
    for (i, exchange) in exchanges.iter_mut().enumerate() {
        exchange.source = if i < earlier {
            Source::Before
        } else {
            Source::After
        };
    }
    context.console.extend(sent.as_ref().and_then(json_warning));
    if let Some(sent) = sent.clone() {
        exchanges.insert(earlier, Exchange::new(time, sent, &result));
    }
    Outcome {
        result,
        tests,
        console: context.console,
        script_error: (!errors.is_empty()).then(|| errors.join("\n")),
        changes: context.changes,
        flow: context.flow,
        sent,
        exchanges,
        visuals: context.visuals,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare;
    use collection::{Values, load_collection};
    use httpmock::prelude::*;
    use serde_json::json;
    use std::fs;

    fn collection(request: &str, root_scripts: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("opencollection.yml"),
            format!("info:\n  name: T\n{root_scripts}"),
        )
        .unwrap();
        fs::create_dir(dir.path().join("environments")).unwrap();
        fs::write(
            dir.path().join("environments/local.yml"),
            "name: local\nvariables:\n  - name: id\n    value: \"1\"\n",
        )
        .unwrap();
        fs::write(dir.path().join("r.yml"), request).unwrap();
        dir
    }

    fn run(dir: &tempfile::TempDir, runtime: &Values) -> Outcome {
        let collection = load_collection(dir.path()).unwrap();
        let path = dir.path().join("r.yml");
        let prepared = prepare(
            &collection,
            &path,
            collection.find(&path).unwrap(),
            collection.environment("local"),
            runtime,
        )
        .unwrap();
        execute(&prepared, dir.path())
    }

    fn request(url: &str, scripts: &[(&str, &str)]) -> String {
        let scripts: String = scripts
            .iter()
            .map(|(kind, code)| {
                let lines: String = code.lines().map(|l| format!("        {l}\n")).collect();
                format!("    - type: {kind}\n      code: |-\n{lines}")
            })
            .collect();
        format!(
            "info:\n  name: r\nhttp:\n  method: POST\n  url: \"{url}\"\n  headers:\n    - name: X-Old\n      value: a\n  body:\n    type: text\n    data: hello\nruntime:\n  assertions:\n    - expression: res.status\n      operator: eq\n      value: \"200\"\n  scripts:\n{scripts}"
        )
    }

    #[test]
    fn actions_set_runtime_variables() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.any_request();
            then.status(200).body("{\"token\":\"t\\\"1\",\"id\":7}");
        });
        let action = |name: &str, expression: &str| {
            format!(
                "    - type: set-variable\n      phase: after-response\n      selector:\n        expression: '{expression}'\n      variable:\n        name: {name}\n"
            )
        };
        let text = request(
            &server.url("/"),
            &[(
                "after-response",
                "bru.setVar('id', bru.getVar('id') + '!');",
            )],
        );
        let text = format!(
            "{text}  actions:\n{}{}{}{}",
            action("token", "res.body.token"),
            action("bad", "res.body.a.b"),
            action("worse", "res.("),
            action("id", "res.body.id")
        );
        let dir = collection(&text, "");
        let outcome = run(&dir, &Values::new());
        assert_eq!(outcome.changes.runtime["token"], Some(json!("t\"1")));
        assert_eq!(outcome.changes.runtime["id"], Some(json!("7!")));
        assert!(!outcome.changes.runtime.contains_key("bad"));
        let error = outcome.script_error.unwrap();
        assert!(error.contains("Action error (variable bad): "), "{error}");
        assert!(error.contains("Action error (variable worse): "), "{error}");
    }

    #[test]
    fn scripts_change_headers_timeout_and_redirects() {
        let server = MockServer::start();
        let slow = server.mock(|when, then| {
            when.path("/slow").header_missing("x-old");
            then.status(200).delay(Duration::from_secs(2));
        });
        server.mock(|when, then| {
            when.path("/start");
            then.status(302).header("location", "/end");
        });
        server.mock(|when, then| {
            when.path("/end");
            then.status(200);
        });
        let code = "req.deleteHeader('x-old'); req.setTimeout(100);";
        let dir = collection(
            &request(&server.url("/slow"), &[("before-request", code)]),
            "",
        );
        let outcome = run(&dir, &Values::new());
        assert!(matches!(outcome.result, Err(EngineError::Timeout)));
        slow.assert();
        for (count, status, url) in [(0, 302, "/start"), (3, 200, "/end")] {
            let code = format!("req.setMaxRedirects({count}); req.setTimeout(0);");
            let text = request(&server.url("/start"), &[("before-request", &code)]);
            let dir = collection(&format!("{text}settings:\n  followRedirects: false\n"), "");
            let response = run(&dir, &Values::new()).result.unwrap();
            assert_eq!((response.status, response.url), (status, server.url(url)));
        }
    }

    #[test]
    fn scripts_know_the_request_and_the_collection() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.any_request();
            then.status(200);
        });
        let code = "console.log(bru.getCollectionName(), bru.getEnvName(), bru.cwd(), req.getTags(), req.getPath(), req.getAuthMode(), req.getExecutionMode(), bru.getRequestVar('own'));";
        for (auth, mode) in [
            ("{type: basic}", "basic"),
            ("{type: bearer}", "bearer"),
            ("{type: digest}", "digest"),
            ("{type: wsse}", "wsse"),
            ("{type: apikey}", "apikey"),
            ("{type: ntlm}", "ntlm"),
            ("{type: oauth1}", "oauth1"),
            ("{type: oauth2, flow: client_credentials}", "oauth2"),
            ("{type: awsv4}", "awsv4"),
            ("{type: akamai-edgegrid}", "edgegrid"),
            ("{type: new}", "none"),
        ] {
            let text = format!(
                "info: {{tags: [a, 5]}}\nhttp:\n  url: \"{}/:id\"\n  params: [{{name: id, value: \"7\", type: path}}, {{name: q, value: q, type: query}}]\n  auth: {auth}\nruntime:\n  variables: [{{name: own, value: o}}]\n  scripts:\n    - type: before-request\n      code: {code:?}\n",
                server.base_url()
            );
            let dir = collection(&text, "");
            let outcome = run(&dir, &Values::new());
            let root = load_collection(dir.path()).unwrap().root;
            assert_eq!(
                outcome.console[0].text,
                format!("T local {} [\"a\"] /7 {mode} standalone o", root.display())
            );
        }
    }

    #[test]
    fn before_scripts_change_the_request_and_set_variables() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.method(PUT)
                .path("/users/7")
                .header("x-old", "b")
                .header("x-new", "c")
                .body(r#"{"n":1}"#);
            then.status(200).body("{}");
        });
        let dir = collection(
            &request(
                &server.url("/users/{{userId}}"),
                &[(
                    "before-request",
                    r#"bru.setVar("userId", "7"); req.setMethod("put"); req.setHeader("x-old", "b"); req.setHeader("X-New", "c"); req.setBody({ n: 1 });"#,
                )],
            ),
            "",
        );
        let outcome = run(&dir, &Values::new());
        mock.assert();
        assert!(outcome.result.is_ok());
        assert_eq!(outcome.changes.runtime["userId"], Some(json!("7")));
        assert_eq!(outcome.tests.len(), 1);
    }

    #[test]
    fn after_scripts_read_the_response_in_sandwich_order() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.path("/login");
            then.status(200)
                .header("content-type", "application/json")
                .body(r#"{"token":"t1"}"#);
        });
        let dir = collection(
            &request(
                &server.url("/login"),
                &[(
                    "after-response",
                    r#"console.log("request"); bru.setVar("token", res.getBody().token); bru.setEnvVar("id", "2");"#,
                )],
            ),
            "request:\n  scripts:\n    - type: after-response\n      code: console.warn(\"collection\")\n",
        );
        let outcome = run(&dir, &Values::new());
        assert_eq!(outcome.changes.runtime["token"], Some(json!("t1")));
        assert_eq!(outcome.changes.environment["id"], Some(json!("2")));
        let lines: Vec<&str> = outcome.console.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(lines, ["request", "collection"]);
        assert_eq!(outcome.script_error, None);
    }

    #[test]
    fn runtime_and_env_changes_are_used_by_the_same_request() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/a/9/b/5");
            then.status(200);
        });
        let dir = collection(
            &request(
                &server.url("/a/{{id}}/b/{{old}}"),
                &[(
                    "before-request",
                    r#"bru.setEnvVar("id", "9"); bru.setVar("old", bru.getVar("old") + "5")"#,
                )],
            ),
            "",
        );
        let runtime = Values::from([("old".to_string(), "".into())]);
        let outcome = run(&dir, &runtime);
        mock.assert();
        assert!(outcome.result.is_ok(), "{:?}", outcome.result.err());
    }

    #[test]
    fn a_skipped_request_is_not_sent() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.any_request();
            then.status(200);
        });
        let skip = "bru.runner.skipRequest(); bru.setNextRequest('x'); test('t', () => {}); bru.setVar('a', 1)";
        let dir = collection(&request(&server.url("/"), &[("before-request", skip)]), "");
        let outcome = run(&dir, &Values::new());
        assert_eq!(outcome.status(), "A script skipped the request.");
        assert_eq!(outcome.tests.len(), 1);
        assert_eq!(outcome.changes.runtime["a"], Some(json!(1)));
        assert_eq!(outcome.flow.next, None);
        assert_eq!(mock.calls(), 0);
    }

    #[test]
    fn a_failed_send_calls_the_last_fail_function() {
        let code = "let sent = 'closure'; req.onFail((e) => { bru.setVar('seen', sent + ': ' + e.message); bru.runner.stopExecution(); })";
        let dir = collection(
            &request("http://127.0.0.1:1", &[("before-request", code)]),
            "request:\n  scripts:\n    - type: before-request\n      code: req.onFail(() => bru.setVar('low', 1))\n",
        );
        let outcome = run(&dir, &Values::new());
        let seen = outcome.changes.runtime["seen"].clone().unwrap();
        let expected = format!("closure: {}", outcome.status());
        assert_eq!(seen, expected);
        assert!(!outcome.changes.runtime.contains_key("low"));
        assert!(outcome.flow.stop);
        let code = "req.onFail(() => { throw new Error('bad') })";
        let dir = collection(
            &request("http://127.0.0.1:1", &[("before-request", code)]),
            "",
        );
        let outcome = run(&dir, &Values::new());
        assert_eq!(
            outcome.console[0].text,
            "The function of req.onFail failed. Error: bad"
        );
    }

    #[test]
    fn tests_read_the_assertion_results() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.any_request();
            then.status(201);
        });
        let dir = collection(
            &request(
                &server.url("/"),
                &[(
                    "tests",
                    "bru.setVar('all', await bru.getAssertionResults())",
                )],
            ),
            "",
        );
        let outcome = run(&dir, &Values::new());
        let all = outcome.changes.runtime["all"].clone().unwrap();
        assert_eq!(all["summary"]["failed"], 1);
        assert_eq!(
            all["results"],
            json!([{
                "status": "fail",
                "lhsExpr": "res.status",
                "rhsExpr": "eq 200",
                "operator": "eq",
                "rhsOperand": "200",
                "error": "Actual: 201",
            }])
        );
    }

    #[test]
    fn env_changes_do_not_replace_higher_levels() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/r");
            then.status(200);
        });
        let dir = collection(
            &request(
                &server.url("/{{id}}"),
                &[("before-request", r#"bru.setEnvVar("id", "9")"#)],
            ),
            "",
        );
        let outcome = run(&dir, &Values::from([("id".to_string(), "r".into())]));
        mock.assert();
        assert_eq!(outcome.changes.environment["id"], Some(json!("9")));
    }

    #[test]
    fn before_script_error_stops_the_send() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.any_request();
            then.status(200);
        });
        let dir = collection(
            &request(
                &server.url("/x"),
                &[(
                    "before-request",
                    "console.log(1);\nthrow new Error(\"no token\")",
                )],
            ),
            "",
        );
        let outcome = run(&dir, &Values::new());
        mock.assert_calls(0);
        assert_eq!(
            outcome.result.unwrap_err().to_string(),
            "Script error (request, before-request, line 2): Error: no token"
        );
        assert_eq!(outcome.console.len(), 1);
    }

    #[test]
    fn after_script_error_keeps_the_response() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.any_request();
            then.status(200);
        });
        let dir = collection(
            &request(&server.url("/x"), &[("after-response", "throw 'stop'")]),
            "",
        );
        let outcome = run(&dir, &Values::new());
        assert!(outcome.result.is_ok());
        assert_eq!(
            outcome.script_error.as_deref(),
            Some("Script error (request, after-response): stop")
        );
    }

    fn rows(outcome: &Outcome) -> Vec<(&str, script::Outcome)> {
        outcome
            .tests
            .iter()
            .map(|t| (t.name.as_str(), t.outcome))
            .collect()
    }

    fn ok_server() -> MockServer {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.any_request();
            then.status(200).body(r#"{"id":7}"#);
        });
        server
    }

    #[test]
    fn assertions_come_before_the_tests_of_each_level() {
        let server = ok_server();
        let dir = collection(
            &request(
                &server.url("/x"),
                &[
                    ("after-response", "test('after', () => {});"),
                    (
                        "tests",
                        "test('request', () => { expect(res.body.id).to.equal(8); });",
                    ),
                ],
            ),
            "request:\n  scripts:\n    - type: tests\n      code: test('collection', () => {});\n",
        );
        let outcome = run(&dir, &Values::new());
        assert_eq!(
            rows(&outcome),
            [
                ("res.status eq 200", script::Outcome::Passed),
                ("after", script::Outcome::Passed),
                ("request", script::Outcome::Failed),
                ("collection", script::Outcome::Passed),
            ]
        );
        assert_eq!(outcome.tests[2].detail, "expected 7 to equal 8");
        assert_eq!(outcome.script_error, None);
    }

    #[test]
    fn assertions_use_values_from_after_scripts() {
        let server = ok_server();
        let dir = collection(
            &format!(
                "info:\n  name: r\nhttp:\n  url: {}\nruntime:\n  assertions:\n    - expression: res.body.id\n      operator: eq\n      value: \"{{{{want}}}}\"\n    - expression: res.status\n      operator: eq\n      value: 200\n    - expression: res.status\n      operator: eq\n      value: \"1\"\n      disabled: true\n    - operator: isUndefined\n  scripts:\n    - type: after-response\n      code: bru.setVar('want', res.body.id);\n",
                server.url("/x")
            ),
            "",
        );
        assert_eq!(
            rows(&run(&dir, &Values::new())),
            [
                ("res.body.id eq 7", script::Outcome::Passed),
                ("res.status eq 200", script::Outcome::Passed),
                ("isUndefined", script::Outcome::Passed),
            ]
        );
    }

    #[test]
    fn every_script_error_is_shown() {
        let server = ok_server();
        let dir = collection(
            &format!(
                "info:\n  name: r\nhttp:\n  url: {}\nruntime:\n  assertions:\n    - expression: (() => {{ for (;;) {{}} }})()\n      operator: isDefined\n  scripts:\n    - type: after-response\n      code: throw 'a'\n    - type: tests\n      code: throw 'b'\n",
                server.url("/x")
            ),
            "",
        );
        assert_eq!(
            run(&dir, &Values::new()).script_error.unwrap(),
            "Script error (request, after-response): a\nScript error (request, assertions): The script ran longer than 5 seconds.\nScript error (request, tests): b"
        );
    }

    #[test]
    fn a_script_replaces_only_a_bearer_token() {
        for (auth, script, expected) in [
            ("bearer\n    token: T", "", "Bearer T"),
            (
                "bearer\n    token: T",
                "req.setHeader(\"authorization\", \"script\")",
                "script",
            ),
            (
                "basic\n    username: u\n    password: p",
                "req.setHeader(\"authorization\", \"script\")",
                "Basic dTpw",
            ),
        ] {
            let server = MockServer::start();
            let mock = server.mock(|when, then| {
                when.header("authorization", expected);
                then.status(200);
            });
            let dir = collection(
                &format!(
                    "info:\n  name: r\nhttp:\n  url: {}\n  auth:\n    type: {auth}\nruntime:\n  scripts:\n    - type: before-request\n      code: '{script}'\n",
                    server.url("/")
                ),
                "request:\n  headers:\n    - name: Authorization\n      value: static\n",
            );
            assert_eq!(run(&dir, &Values::new()).status(), "200 OK");
            mock.assert();
        }
    }

    #[test]
    fn send_errors_skip_the_after_scripts() {
        let dir = collection(
            &request(
                "http://127.0.0.1:1/x",
                &[("after-response", "console.log(1)")],
            ),
            "",
        );
        let outcome = run(&dir, &Values::new());
        assert!(outcome.result.is_err());
        assert!(outcome.console.is_empty());
    }

    #[test]
    fn scripts_see_json_without_comments() {
        let mut http = HttpDetails {
            body: Some(BodyField::Known(Body::Json {
                data: "[1] // one".into(),
            })),
            ..Default::default()
        };
        let before = text_body(&http);
        assert_eq!(before.as_deref(), Some("[1] "));
        let original = http.clone();
        apply_body(&mut http, before.clone(), before);
        assert_eq!(http, original);
    }

    #[test]
    fn a_script_can_change_a_graphql_body() {
        for (script, sent) in [
            (
                "b.query = '{ b }'; req.setBody(b)",
                r#"{"query":"{ b }","variables":{"n":1}}"#,
            ),
            ("req.setBody({ query: '{ c }' })", r#"{"query":"{ c }"}"#),
            (
                "console.log(typeof b.variables)",
                r#"{"query":"{ a }","variables":{"n":1}}"#,
            ),
        ] {
            let server = MockServer::start();
            let mock = server.mock(|when, then| {
                when.header("content-type", "application/json").body(sent);
                then.status(200);
            });
            let text = format!(
                "info: {{name: q, type: graphql}}\ngraphql:\n  url: {}\n  body: {{query: '{{ a }}', variables: '{{\"n\":1}}'}}\nruntime:\n  scripts:\n    - type: before-request\n      code: |-\n        const b = req.getBody(); {script};\n",
                server.base_url()
            );
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
            std::fs::write(dir.path().join("q.yml"), text).unwrap();
            let collection = collection::load_collection(dir.path()).unwrap();
            let job = crate::jobs(&collection, dir.path(), None, &Values::new()).remove(0);
            let outcome = execute(&job.prepared.unwrap(), dir.path());
            assert!(outcome.result.is_ok(), "{}", outcome.status());
            mock.assert();
        }
    }

    #[test]
    fn body_changes_for_other_body_kinds() {
        let mut http = HttpDetails::default();
        apply_body(&mut http, None, Some("{\"a\":1}".into()));
        assert_eq!(
            http.body,
            Some(BodyField::Known(Body::Json {
                data: "{\"a\":1}".into()
            }))
        );
        apply_body(&mut http, Some("{\"a\":1}".into()), Some("plain".into()));
        assert_eq!(
            http.body,
            Some(BodyField::Known(Body::Json {
                data: "plain".into()
            }))
        );
        http.body = Some(BodyField::Known(Body::FormUrlencoded { data: Vec::new() }));
        apply_body(&mut http, None, Some("plain".into()));
        assert_eq!(
            http.body,
            Some(BodyField::Known(Body::Text {
                data: "plain".into()
            }))
        );
        apply_body(&mut http, Some("plain".into()), Some("plain".into()));
        assert_eq!(
            http.body,
            Some(BodyField::Known(Body::Text {
                data: "plain".into()
            }))
        );
    }

    #[test]
    fn json_that_is_not_valid_gives_a_warning() {
        let server = MockServer::start();
        server.mock(|_, then| {
            then.status(200);
        });
        let warnings = |body: &str| {
            let text = format!(
                "info:\n  name: r\nhttp:\n  method: POST\n  url: {}\n  body: {body}\n",
                server.base_url()
            );
            let outcome = run(&collection(&text, ""), &Values::default());
            assert!(outcome.result.is_ok());
            let lines = outcome.console.into_iter();
            lines
                .map(|line| (line.level, line.text))
                .collect::<Vec<_>>()
        };
        let text = "The JSON body is not valid: key must be a string at line 1 column 3. Tern sent it as it is.";
        assert_eq!(
            warnings("{type: json, data: '{ a: 1 }'}"),
            [(Level::Warn, text.to_string())]
        );
        assert!(warnings("{type: json, data: '[1]'}").is_empty());
        assert!(warnings("{type: json, data: ''}").is_empty());
        assert!(warnings("{type: text, data: '{'}").is_empty());
    }
}
