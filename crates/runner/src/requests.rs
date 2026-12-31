use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use collection::{Auth, AuthField, Body, BodyField, HttpDetails, KeyValue, ValueChanges, Values};
use engine::{EngineError, Options, Response, SentSlot};
use script::{ConsoleLine, Host, Level};
use serde_json::{Map, Value, json};

use crate::exchange::Log;
use crate::{Exchange, Prepared, execute, prepare, unanswered};

const DEPTH_LIMIT: usize = 5;
const REDIRECTS: u64 = 21;

pub(crate) fn host(prepared: &Prepared, base_dir: &Path, log: &Log) -> Host {
    let log = log.clone();
    let prepared = prepared.clone();
    let base_dir = base_dir.to_path_buf();
    let cookies = prepared.options.cookies.clone().unwrap_or_default();
    Rc::new(move |call, input| match call {
        "send" => send(&prepared, &base_dir, &log, input),
        "run" => run(&prepared, &base_dir, &log, input),
        _ => cookies.from_script(call, input),
    })
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(String::from)
}

fn answer(response: &Response) -> Value {
    json!({
        "status": response.status,
        "statusText": response.status_text,
        "headers": response.headers,
        "body": String::from_utf8_lossy(&response.body),
        "url": response.url,
        "time": response.duration.as_millis() as u64,
        "size": response.size_bytes,
    })
}

fn send(prepared: &Prepared, base_dir: &Path, log: &Log, input: &Value) -> Result<Value, String> {
    let headers = input["headers"].as_array().into_iter().flatten();
    let auth = input["auth"].is_object().then(|| {
        AuthField::Known(Auth::Basic {
            username: text(&input["auth"]["username"]),
            password: text(&input["auth"]["password"]),
        })
    });
    let http = HttpDetails {
        method: text(&input["method"]),
        url: text(&input["url"]),
        headers: headers
            .map(|header| KeyValue {
                name: text(&header[0]).unwrap_or_default(),
                value: text(&header[1]).unwrap_or_default(),
                disabled: None,
                other: Default::default(),
            })
            .collect(),
        body: text(&input["body"]).map(|data| BodyField::Known(Body::Text { data })),
        auth,
        ..Default::default()
    };
    let redirects = input["maxRedirects"].as_u64().unwrap_or(REDIRECTS);
    let timeout = input["timeout"].as_u64().filter(|ms| *ms > 0);
    let sent = SentSlot::default();
    let options = Options {
        sent: Some(sent.clone()),
        timeout: timeout.map_or(prepared.options.timeout, Duration::from_millis),
        follow_redirects: redirects > 0,
        max_redirects: redirects as usize,
        config: prepared.options.config.clone(),
        tls: prepared.options.tls.clone(),
        ..Default::default()
    };
    let time = SystemTime::now();
    let result = engine::send(&http, base_dir, &options);
    if let Some(sent) = sent.lock().unwrap().take() {
        log.borrow_mut().push(Exchange::new(time, sent, &result));
    }
    result.map(|r| answer(&r)).map_err(|e| e.to_string())
}

fn run(prepared: &Prepared, base_dir: &Path, log: &Log, input: &Value) -> Result<Value, String> {
    let name = input["path"].as_str().unwrap_or_default();
    let missing = || format!("The request \"{name}\" was not found.");
    let library = prepared.library.as_ref().ok_or_else(missing)?;
    if prepared.depth >= DEPTH_LIMIT {
        return Err(format!(
            "Scripts can run a request inside a request at most {DEPTH_LIMIT} levels deep."
        ));
    }
    let file_name = format!("{}.yml", name.trim_end_matches(".yml"));
    let path = base_dir.join(file_name.trim_start_matches('/'));
    let file = library.collection.find(&path).ok_or_else(missing)?;
    let environment = library.environment.as_ref();
    let mut next = prepare(
        &library.collection,
        &path,
        file,
        environment,
        &Values::new(),
    )?;
    unanswered(&next)?;
    let scope = |name: &str| serde_json::from_value(input["scopes"][name].clone());
    next.scopes.runtime = scope("runtime").unwrap_or_default();
    next.scopes.collection = scope("collection").unwrap_or_default();
    next.scopes.global = scope("global").ok();
    next.scopes.environment = scope("environment").ok();
    next.scopes.iteration = scope("iteration").unwrap_or_default();
    next.info.mode = prepared.info.mode.clone();
    next.info.iteration = prepared.info.iteration;
    next.library = prepared.library.clone();
    next.depth = prepared.depth + 1;
    next.options.tls = prepared.options.tls.clone();
    next.options.cookies = prepared.options.cookies.clone();
    let mut outcome = execute(&next, base_dir);
    log.borrow_mut().append(&mut outcome.exchanges);
    outcome
        .console
        .extend(outcome.script_error.map(|text| ConsoleLine {
            level: Level::Error,
            text,
        }));
    let response = match &outcome.result {
        Ok(response) => answer(response),
        Err(error) => {
            let skipped = matches!(error, EngineError::Skipped);
            json!({
                "status": if skipped { "skipped" } else { "error" },
                "statusText": skipped.then(|| error.to_string()),
                "error": (!skipped).then(|| error.to_string()),
                "time": 0,
                "size": 0,
            })
        }
    };
    let console = outcome.console.iter();
    let console: Vec<_> = console
        .map(|line| json!([line.level.word(), line.text]))
        .collect();
    Ok(json!({
        "response": response,
        "changes": {
            "runtime": changes(outcome.changes.runtime),
            "global": changes(outcome.changes.global),
            "environment": changes(outcome.changes.environment),
            "collection": changes(outcome.changes.collection),
            "iteration": changes(outcome.changes.iteration),
        },
        "console": console,
    }))
}

fn changes(changes: ValueChanges) -> Map<String, Value> {
    let changes = changes.into_iter();
    changes
        .map(|(name, value)| (name, Value::Array(value.into_iter().collect())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    use collection::load_collection;
    use httpmock::prelude::*;

    use crate::{BODY_LIMIT, Outcome, RunState, Source, jobs, run_job};

    fn run_first(files: &[(&str, &str, &str)]) -> (tempfile::TempDir, Outcome) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        for (name, url, code) in files {
            let code = code.replace('\n', " ");
            let kind = if *name == "later" {
                "after-response"
            } else {
                "before-request"
            };
            let text = format!(
                "info:\n  name: {name}\nhttp:\n  url: \"{url}\"\nruntime:\n  scripts:\n    - type: {kind}\n      code: |-\n        {code}\n"
            );
            fs::write(dir.path().join(format!("{name}.yml")), text).unwrap();
        }
        let collection = load_collection(dir.path()).unwrap();
        let jobs = jobs(&collection, dir.path(), None, &Values::new());
        let outcome = run_job(&jobs[0], dir.path(), &mut RunState::default()).unwrap();
        (dir, outcome)
    }

    #[test]
    fn a_script_runs_requests_of_the_collection() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/inner/5");
            then.status(201).body("[1]");
        });
        let code = "bru.setVar('id', 5); bru.setVar('gone', 1);
            const r = await bru.runRequest('/inner');
            const skipped = await bru.runRequest('skip.yml');
            const failed = await bru.runRequest('wrong');
            bru.setVar('all', [r.status, r.data, bru.getVar('id'), bru.hasVar('gone'), skipped.status, failed.status, failed.error]);
            bru.setVar('row', bru.runner.iterationData.get());
            bru.runner.skipRequest();";
        let inner = "bru.runner.iterationData.set('row', bru.runner.iterationIndex); bru.setVar('id', bru.getVar('id')); bru.deleteVar('gone'); console.warn('inner');";
        let (_dir, outcome) = run_first(&[
            ("a", "x", code),
            ("inner", &server.url("/inner/{{id}}"), inner),
            ("skip", "x", "bru.runner.skipRequest()"),
            ("wrong", "x", "throw new Error('bad')"),
        ]);
        mock.assert();
        assert_eq!(outcome.status(), "A script skipped the request.");
        let error = "Script error (request, before-request, line 1): Error: bad";
        assert_eq!(
            outcome.changes.runtime["all"],
            Some(json!([201, [1], 5, false, "skipped", "error", error]))
        );
        assert_eq!(outcome.changes.runtime["gone"], None);
        assert_eq!(outcome.changes.runtime["row"], Some(json!({"row": 0})));
        assert_eq!(outcome.console[0].level, Level::Warn);
    }

    #[test]
    fn exchanges_hold_the_requests_of_scripts() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.path("/big");
            then.status(200).body("x".repeat(BODY_LIMIT + 1));
        });
        server.mock(|_, then| {
            then.status(201);
        });
        let code = format!(
            "await bru.sendRequest('{}'); await bru.runRequest('inner'); await bru.sendRequest('http://[', () => {{}}); req.onFail(() => {{}});",
            server.url("/first")
        );
        let after = format!("await bru.sendRequest('{}');", server.url("/last"));
        let (_dir, outcome) = run_first(&[
            ("a", &server.url("/big"), &code),
            ("inner", "http://127.0.0.1:1/inner", ""),
        ]);
        let rows: Vec<_> = outcome
            .exchanges
            .iter()
            .map(|e| (e.source, e.sent.url.rsplit('/').next().unwrap()))
            .collect();
        let before = Source::Before;
        assert_eq!(
            rows,
            [
                (before, "first"),
                (before, "inner"),
                (Source::Request, "big")
            ]
        );
        let error = outcome.exchanges[1].result.as_ref().unwrap_err();
        assert!(error.starts_with("Could not connect"), "{error}");
        let big = outcome.exchanges[2].result.as_ref().unwrap();
        assert_eq!(
            (big.body.len(), big.size_bytes),
            (BODY_LIMIT, BODY_LIMIT + 1)
        );
        let (_dir, outcome) = run_first(&[("later", &server.url("/main"), &after)]);
        let sources: Vec<_> = outcome.exchanges.iter().map(|e| e.source).collect();
        assert_eq!(sources, [Source::Request, Source::After]);
    }

    #[test]
    fn a_request_that_cannot_run_is_an_error() {
        let (dir, outcome) = run_first(&[
            (
                "a",
                "x",
                "for (const name of ['none', 'ask']) { try { await bru.runRequest(name) } catch (e) { console.log(e.message) } }",
            ),
            ("ask", "{{?Pin}}", ""),
        ]);
        let lines: Vec<_> = outcome.console.iter().map(|l| l.text.as_str()).collect();
        let expected = [
            "The request \"none\" was not found.",
            "A run cannot ask for the prompt variables Pin.",
        ];
        assert_eq!(lines, expected);
        let collection = load_collection(dir.path()).unwrap();
        let mut job = jobs(&collection, dir.path(), None, &Values::new()).remove(0);
        job.prepared.as_mut().ok().unwrap().library = None;
        let outcome = run_job(&job, dir.path(), &mut RunState::default()).unwrap();
        assert_eq!(
            outcome.console[1].text,
            "The request \"ask\" was not found."
        );
    }

    #[test]
    fn a_script_error_of_an_inner_request_is_a_console_line() {
        let server = MockServer::start();
        server.mock(|_, then| {
            then.status(200);
        });
        let code =
            "bru.setVar('s', (await bru.runRequest('later')).status); bru.runner.skipRequest()";
        let (_dir, outcome) = run_first(&[
            ("a", "x", code),
            ("later", &server.base_url(), "throw new Error('late')"),
        ]);
        assert_eq!(outcome.changes.runtime["s"], Some(json!(200)));
        let line = &outcome.console[0];
        assert_eq!(line.level, Level::Error);
        assert!(line.text.ends_with("Error: late"), "{}", line.text);
    }

    #[test]
    fn a_request_that_runs_itself_stops() {
        let code = "const r = await bru.runRequest('a'); bru.setVar('deep', (bru.getVar('deep') || r.error)); bru.runner.skipRequest()";
        let (_dir, outcome) = run_first(&[("a", "x", code)]);
        let deep = outcome.changes.runtime["deep"].clone().unwrap();
        assert!(
            deep.as_str().unwrap().contains("at most 5 levels"),
            "{deep}"
        );
    }

    #[test]
    fn a_script_sends_its_own_requests() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.path("/from");
            then.status(302).header("location", "/to");
        });
        let to = server.mock(|when, then| {
            when.path("/to").header("authorization", "Basic dTpw");
            then.status(200).header("set-cookie", "a=1; Path=/");
        });
        let url = server.base_url();
        let code = format!(
            "const u = '{url}'; const auth = {{ username: 'u', password: 'p' }};
             const all = [(await bru.sendRequest({{ url: u + '/from', auth }})).status];
             await bru.sendRequest({{ url: u + '/from', maxRedirects: 0 }}, (e) => {{ all.push(e.status); }});
             await bru.sendRequest('http://127.0.0.1:1', (e) => {{ all.push(e.message.startsWith('Could not connect')); }});
             all.push(await bru.cookies.jar().hasCookie(u, 'a'));
             bru.setVar('all', all); bru.runner.skipRequest();"
        );
        let (_dir, outcome) = run_first(&[("a", "x", &code)]);
        to.assert();
        assert_eq!(
            outcome.changes.runtime["all"],
            Some(json!([200, 302, true, false]))
        );
    }

    #[test]
    fn a_cookie_of_a_script_is_sent() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.header("cookie", "a=1");
            then.status(200);
        });
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        let text = format!(
            "info:\n  name: r\nhttp:\n  url: {}\nruntime:\n  scripts:\n    - type: before-request\n      code: |-\n        bru.cookies.add({{ key: 'a', value: '1' }})\n",
            server.base_url()
        );
        fs::write(dir.path().join("r.yml"), text).unwrap();
        let collection = load_collection(dir.path()).unwrap();
        let mut job = jobs(&collection, dir.path(), None, &Values::new()).remove(0);
        job.set_network(&Default::default(), Some(&Default::default()));
        run_job(&job, dir.path(), &mut RunState::default()).unwrap();
        mock.assert();
    }
}
