#[path = "../../engine/tests/tls/mod.rs"]
mod tls;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use httpmock::prelude::*;
use serde_json::Value;
use tempfile::TempDir;

struct Run {
    code: i32,
    out: String,
    err: String,
}

fn tern(args: &[&str]) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_tern"))
        .args(args)
        .output()
        .unwrap();
    Run {
        code: output.status.code().unwrap(),
        out: String::from_utf8(output.stdout).unwrap(),
        err: String::from_utf8(output.stderr).unwrap(),
    }
}

fn server() -> MockServer {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.path("/ok");
        then.status(200).body("{\"id\":7}");
    });
    server
}

fn collection(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
    for (name, text) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    dir
}

fn request(name: &str, seq: u32, url: &str, script: &str) -> String {
    format!(
        "info:\n  name: {name}\n  seq: {seq}\nhttp:\n  url: \"{url}\"\nruntime:\n  scripts:\n    - type: tests\n      code: |-\n        {script}\n"
    )
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn xpath(file: &Path, expression: &str) -> String {
    let output = Command::new("xmllint")
        .args(["--xpath", expression, text(file)])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn json(file: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
}

#[test]
fn exit_codes() {
    let server = server();
    let ok = server.url("/ok");
    let dir = collection(&[
        (
            "good/a.yml",
            &request("A", 1, &ok, "test('a', () => expect(1).to.equal(1))"),
        ),
        (
            "bad/a.yml",
            &request("B", 1, &ok, "test('b', () => expect(1).to.equal(2))"),
        ),
        ("bad/throws.yml", &request("C", 2, &ok, "throw 'broken'")),
        ("offline.yml", &request("D", 9, "http://127.0.0.1:1", "")),
        ("grpc/q.yml", "info:\n  name: Q\n  type: grpc\n  seq: 1\n"),
        ("empty/folder.yml", "info:\n  name: Empty\n"),
    ]);
    let root = text(dir.path());

    let good = tern(&["run", root, "good"]);
    assert_eq!(good.code, 0, "{}{}", good.out, good.err);
    assert!(good.out.contains("good/A: 200 OK"), "{}", good.out);
    assert!(good.out.contains("Requests: 1 passed, 0 failed, 0 skipped"));

    let bad = tern(&["run", root, "bad"]);
    assert_eq!(bad.code, 1);
    assert!(
        bad.out.contains("✗ b. expected 1 to equal 2"),
        "{}",
        bad.out
    );
    assert!(bad.out.contains("Script error (request, tests): broken"));
    assert!(bad.out.contains("Tests: 0 passed, 1 failed"));

    let offline = tern(&["run", root, "offline.yml"]);
    assert_eq!(offline.code, 1);
    assert!(offline.out.contains("Could not connect"), "{}", offline.out);

    let skipped = tern(&["run", root, "grpc"]);
    assert_eq!(skipped.code, 1);
    assert!(
        skipped
            .out
            .contains("grpc/Q: Skipped: gRPC requests are not supported."),
        "{}",
        skipped.out
    );

    for (args, message) in [
        (vec![], "Usage: tern run"),
        (vec!["send"], "Unknown command: send"),
        (vec!["run"], "Usage: tern run"),
        (vec!["run", root, "a", "b"], "Unknown argument: b"),
        (vec!["run", root, "--fast"], "Unknown argument: --fast"),
        (vec!["run", root, "-r"], "Unknown argument: -r"),
        (vec!["run", root, "--env"], "--env needs a value."),
        (vec!["run", root, "--bail=yes"], "--bail takes no value."),
        (
            vec!["run", root, "--delay", "soon"],
            "--delay needs a number",
        ),
        (
            vec!["run", root, "--env-var", "x"],
            "--env-var needs NAME=value.",
        ),
        (
            vec!["run", root, "--env", "none"],
            "no environment \"none\"",
        ),
        (
            vec!["run", root, "missing"],
            "missing is not in the collection.",
        ),
        (vec!["run", root, "/"], "/ is not in the collection."),
        (vec!["run", root, "empty"], "No requests to run."),
        (vec!["run", "/no/such/folder"], "/no/such/folder"),
        (
            vec!["run", text(&dir.path().join("good"))],
            "is not a collection",
        ),
        (
            vec!["run", root, "good", "--reporter-json", "/no/such/r.json"],
            "Could not write /no/such/r.json",
        ),
    ] {
        let run = tern(&args);
        assert_eq!(run.code, 2, "{args:?}");
        assert!(run.err.contains(message), "{args:?}: {}", run.err);
    }
}

#[test]
fn files_that_do_not_load_are_an_error() {
    let dir = collection(&[("a.yml", "info: [")]);
    let run = tern(&["run", text(dir.path())]);
    assert_eq!(run.code, 2);
    assert!(run.err.contains("cannot parse"), "{}", run.err);
}

#[test]
fn help_and_version() {
    for flag in ["--help", "-h"] {
        let help = tern(&[flag]);
        assert_eq!(help.code, 0);
        assert!(help.out.contains("--reporter-junit <file>"));
    }
    assert_eq!(tern(&["run", "--help"]).code, 0);
    assert_eq!(tern(&["run", "x", "--help"]).code, 0);
    let version = tern(&["--version"]);
    assert_eq!(
        (version.code, version.out.trim()),
        (0, concat!("tern ", env!("CARGO_PKG_VERSION")))
    );
}

#[test]
fn skipped_requests_do_not_fail_a_run() {
    let server = server();
    let dir = collection(&[
        ("a.yml", &request("A", 1, &server.url("/ok"), "")),
        ("q.yml", "info:\n  name: Q\n  type: grpc\n  seq: 2\n"),
    ]);
    let run = tern(&["run", text(dir.path())]);
    assert_eq!(run.code, 0);
    assert!(run.out.contains("Requests: 1 passed, 0 failed, 1 skipped"));
}

#[test]
fn unused_parts_give_a_warning() {
    let server = server();
    let dir = collection(&[(
        "a.yml",
        &format!(
            "info:\n  name: A\nhttp:\n  url: {}\nruntime:\n  actions:\n    - type: set-variable\n",
            server.url("/ok")
        ),
    )]);
    let run = tern(&["run", text(dir.path())]);
    assert_eq!(run.code, 0);
    assert!(
        run.out
            .contains("  warning: Tern does not use these parts of the request: actions.\n"),
        "{}",
        run.out
    );
}

#[test]
fn disable_cookies() {
    let server = server();
    server.mock(|when, then| {
        when.path("/set");
        then.status(200).header("set-cookie", "a=1; Path=/");
    });
    let sent = server.mock(|when, then| {
        when.path("/show").header("cookie", "a=1");
        then.status(200);
    });
    let dir = collection(&[
        ("a.yml", &request("A", 1, &server.url("/set"), "")),
        ("b.yml", &request("B", 2, &server.url("/show"), "")),
    ]);
    tern(&["run", text(dir.path()), "--disable-cookies"]);
    assert_eq!(sent.calls(), 0);
    tern(&["run", text(dir.path())]);
    assert_eq!(sent.calls(), 1);
}

#[test]
fn an_unknown_operator_fails_the_run() {
    let server = server();
    let dir = collection(&[(
        "a.yml",
        &format!(
            "info:\n  name: A\nhttp:\n  url: {}\nruntime:\n  assertions:\n    - expression: res.status\n      operator: near\n      value: \"200\"\n",
            server.url("/ok")
        ),
    )]);
    let run = tern(&["run", text(dir.path())]);
    assert_eq!(run.code, 1);
    assert!(run.out.contains("✗ res.status near 200"), "{}", run.out);
    assert!(run.out.contains("not supported"), "{}", run.out);
}

#[test]
fn bail_stops_and_delay_waits() {
    let server = server();
    let ok = server.url("/ok");
    let dir = collection(&[
        (
            "a.yml",
            &request("A", 1, &ok, "console.warn('w1'); console.error('e1')"),
        ),
        ("b.yml", &request("B", 2, &ok, "throw 'x'")),
        ("c.yml", &request("C", 3, &ok, "")),
    ]);
    let root = text(dir.path());
    let start = Instant::now();
    let run = tern(&["run", root, "--bail", "--delay=300"]);
    assert!(start.elapsed() >= Duration::from_millis(300));
    assert_eq!(run.code, 1);
    assert!(run.out.contains("  warn: w1\n  error: e1\n"));
    assert!(run.out.contains("B: 200 OK"));
    assert!(!run.out.contains("C: 200 OK"));
    assert!(tern(&["run", root]).out.contains("C: 200 OK"));
}

#[test]
fn tls_options() {
    let certs = tempfile::tempdir().unwrap();
    let ca = tls::certificates(certs.path());
    let server = tls::serve(certs.path(), false);
    let dir = collection(&[
        ("a.yml", &request("A", 1, &server.url(), "")),
        ("grpc.yml", "info:\n  name: Q\n  type: grpc\n"),
    ]);
    let root = text(dir.path());
    let code = |args: &[&str]| tern(&[&["run", root], args].concat()).code;
    assert_eq!(code(&[]), 1);
    assert_eq!(code(&["--insecure"]), 0);
    assert_eq!(code(&["--cacert", text(&ca)]), 0);
    let missing = tern(&["run", root, "--cacert=/no/ca.pem"]);
    assert_eq!(missing.code, 1);
    assert!(missing.out.contains("The file was not found: /no/ca.pem"));
}

#[test]
fn junit_report() {
    let server = server();
    let dir = collection(&[
        ("users/folder.yml", "info:\n  name: Users\n  seq: 1\n"),
        (
            "users/a.yml",
            &request(
                "Get <user> & \\\"co\\\"",
                1,
                &server.url("/ok"),
                "test('is <b> & \"c\"', () => { throw new Error('1 < 2\\n\\u0001 & \"x\"') }); test('good', () => {})",
            )
            .replace("name: Get <user> & \\\"co\\\"", "name: 'Get <user> & \"co\"'"),
        ),
        ("down.yml", &request("Down", 2, "http://127.0.0.1:1", "")),
        ("q.yml", "info:\n  name: Q\n  type: grpc\n  seq: 3\n"),
    ]);
    let (junit, report) = (dir.path().join("r.xml"), dir.path().join("r.json"));
    let run = tern(&[
        "run",
        text(dir.path()),
        "--reporter-junit",
        text(&junit),
        "--reporter-json",
        text(&report),
    ]);
    assert_eq!(run.code, 1, "{}{}", run.out, run.err);
    for (expression, expected) in [
        ("count(/testsuites/testsuite)", "3"),
        ("string(/testsuites/@tests)", "4"),
        ("string(/testsuites/@failures)", "1"),
        ("string(/testsuites/@errors)", "1"),
        ("string(/testsuites/@skipped)", "1"),
        ("string(//testsuite[1]/@name)", "Users/Get <user> & \"co\""),
        (
            "string(//testsuite[1]/testcase[1]/@classname)",
            "Users/Get <user> & \"co\"",
        ),
        ("string(//testsuite[1]/testcase[1]/@name)", "is <b> & \"c\""),
        ("string(//failure/@message)", "1 < 2\n\u{fffd} & \"x\""),
        ("count(//testsuite[1]/testcase[2]/*)", "0"),
        (
            "starts-with(//testsuite[2]//error/@message, 'Could not connect')",
            "true",
        ),
        (
            "string(//testsuite[3]//skipped/@message)",
            "gRPC requests are not supported.",
        ),
    ] {
        assert_eq!(xpath(&junit, expression), expected, "{expression}");
    }

    let report = json(&report);
    assert_eq!(report["summary"]["requests"], 3);
    assert_eq!(report["summary"]["failed"], 2);
    assert_eq!(report["summary"]["skipped"], 1);
    assert_eq!(report["summary"]["testsPassed"], 1);
    assert_eq!(report["summary"]["testsFailed"], 1);
    let first = &report["requests"][0];
    assert_eq!(first["status"], "200 OK");
    assert_eq!(first["error"], Value::Null);
    assert!(first["durationMs"].is_u64());
    assert_eq!(first["tests"][1]["name"], "good");
    assert_eq!(first["tests"][1]["passed"], true);
    assert_eq!(first["tests"][0]["passed"], false);
    assert_eq!(
        report["requests"][2]["skipped"],
        "gRPC requests are not supported."
    );
}

#[test]
fn chain_runs_in_the_terminal() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.path("/login")
            .header("x-client", "tern")
            .json_body(serde_json::json!({"password": "pw"}));
        then.status(200)
            .header("content-type", "application/json")
            .body("{\"token\":\"t1\"}");
    });
    server.mock(|when, then| {
        when.path("/profile").header("authorization", "Bearer t1");
        then.status(200);
    });
    server.mock(|when, then| {
        when.path("/token");
        then.status(200)
            .header("content-type", "application/json")
            .body("{\"access_token\":\"t2\",\"token_type\":\"Bearer\"}");
    });
    server.mock(|when, then| {
        when.path("/orders").header("authorization", "Bearer t2");
        then.status(200);
    });
    let chain = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/collections/chain");
    let run = tern(&[
        "run",
        text(&chain),
        "--env",
        "local",
        "--env-var",
        "password=pw",
        "--env-var",
        &format!("baseUrl={}", server.base_url()),
    ]);
    assert_eq!(run.code, 0, "{}{}", run.out, run.err);
    assert!(run.out.contains("log: login status 200"), "{}", run.out);
    assert!(run.out.contains("Orders/List orders: 200 OK"));
    assert!(run.out.contains("✓ res.status eq 200"));
}

#[test]
fn secrets_come_from_dot_env() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.path("/env/from-file/extra");
        then.status(200);
    });
    let dir = collection(&[
        (".env", "PW=from-file\n"),
        (
            "a.yml",
            &request("A", 1, &server.url("/env/{{process.env.PW}}/{{more}}"), ""),
        ),
    ]);
    let run = tern(&["run", text(dir.path()), "--env-var", "more=extra"]);
    assert_eq!(run.code, 0, "{}", run.out);
    mock.assert();
}

fn files(dir: &Path, all: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for path in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if path.is_dir() {
            files(&path, all);
        } else {
            all.insert(path.clone(), fs::read(&path).unwrap());
        }
    }
}

#[test]
fn run_does_not_write() {
    let server = server();
    let ok = server.url("/ok");
    let dir = collection(&[
        (
            "environments/local.yml",
            "name: local\nvariables:\n  - name: id\n    value: \"1\"\n",
        ),
        ("a.yml", &request("A", 1, &ok, "bru.setEnvVar('id', '2')")),
        (
            "b.yml",
            &request(
                "B",
                2,
                &ok,
                "test('id', () => expect(bru.getEnvVar('id')).to.equal('2'))",
            ),
        ),
    ]);
    let (mut before, mut after) = (BTreeMap::new(), BTreeMap::new());
    files(dir.path(), &mut before);
    let run = tern(&["run", text(dir.path()), "--env", "local"]);
    files(dir.path(), &mut after);
    assert_eq!(run.code, 0, "{}", run.out);
    assert_eq!(before, after);
}

#[test]
fn cut_secrets_are_masked() {
    let server = server();
    let dir = collection(&[
        (
            "environments/local.yml",
            "name: local\nvariables:\n  - name: key\n    secret: true\n",
        ),
        (
            "a.yml",
            &request(
                "A",
                1,
                &server.url("/ok"),
                "const key = bru.getEnvVar('key'); test('a', () => expect(key).to.equal('other')); test('b', () => expect('Bearer ' + key).to.equal('other'))",
            ),
        ),
    ]);
    let secret = format!("it's-{}", "0123456789".repeat(6));
    let run = tern(&[
        "run",
        text(dir.path()),
        "--env=local",
        &format!("--env-var=key={secret}"),
    ]);
    assert_eq!(run.code, 1);
    assert!(run.out.contains("expected '***…'"), "{}", run.out);
    assert!(run.out.contains("expected 'Bearer ***…'"), "{}", run.out);
    assert!(!run.out.contains("0123"), "{}", run.out);
}

#[test]
fn run_uses_the_parent_environment() {
    let server = server();
    let dir = collection(&[
        (
            "environments/base.yml",
            "name: base\nextends: gone\nvariables:\n  - name: path\n    value: none\n  - name: key\n    secret: true\n",
        ),
        (
            "environments/child.yml",
            "name: child\nextends: base\nvariables:\n  - name: path\n    value: ok\n",
        ),
        (
            "a.yml",
            &request(
                "A",
                1,
                &server.url("/{{path}}"),
                "console.log(bru.getEnvVar('key'), bru.getEnvVar('path')); test('200', () => expect(res.status).to.equal(200))",
            ),
        ),
    ]);
    let run = tern(&[
        "run",
        text(dir.path()),
        "--env=child",
        "--env-var=key=s3cr3t",
    ]);
    assert_eq!(run.code, 0, "{}{}", run.out, run.err);
    assert!(
        run.out
            .starts_with("warning: The parent environment \"gone\" was not found.\n"),
        "{}",
        run.out
    );
    assert!(run.out.contains("log: *** ok"), "{}", run.out);
    let run = tern(&["run", text(dir.path()), "--env=none"]);
    assert_eq!(run.code, 2);
}

#[test]
fn secrets_are_masked() {
    let server = server();
    let dir = collection(&[
        (
            "environments/local.yml",
            "name: local\nvariables:\n  - name: password\n    secret: true\n  - name: token\n    secret: true\n  - name: unset\n    secret: true\n",
        ),
        (
            "a.yml",
            &request(
                "A",
                1,
                &server.url("/ok"),
                "const p = bru.getEnvVar('password'); console.log(p, { p }); bru.setEnvVar('token', 'n3w-token'); console.log('n3w-token'); test('is ' + p, () => expect(p).to.equal('other')); throw new Error('bad ' + p)",
            ),
        ),
        (
            "b.yml",
            &request("B", 2, "http://127.0.0.1:1/?key={{password}}", ""),
        ),
        (
            "c.yml",
            &request(
                "C",
                3,
                &server.url("/ok"),
                "console.log(bru.getEnvVar('token'))",
            ),
        ),
    ]);
    let (junit, report) = (dir.path().join("r.xml"), dir.path().join("r.json"));
    let run = tern(&[
        "run",
        text(dir.path()),
        "--env=local",
        "--env-var=password=s3cr\"t <pw>",
        "--reporter-junit",
        text(&junit),
        "--reporter-json",
        text(&report),
    ]);
    assert_eq!(run.code, 1, "{}", run.err);
    assert!(run.out.contains("✗ is ***"), "{}", run.out);
    let reports = [
        run.out,
        run.err,
        fs::read_to_string(&junit).unwrap(),
        fs::read_to_string(&report).unwrap(),
    ];
    for text in reports {
        assert!(!text.contains("s3cr"), "{text}");
        assert!(!text.contains("n3w-token"), "{text}");
    }
}

fn before(name: &str, seq: u32, url: &str, code: &str) -> String {
    request(name, seq, url, code).replace("type: tests", "type: before-request")
}

#[test]
fn scripts_control_the_run() {
    let server = server();
    let url = server.url("/ok");
    let dir = collection(&[
        (
            "a.yml",
            &request("a", 1, &url, "bru.runner.setNextRequest('c')"),
        ),
        (
            "b.yml",
            &request("b", 2, &url, "bru.runner.stopExecution()"),
        ),
        (
            "c.yml",
            &before(
                "c",
                3,
                &url,
                "test('ran', () => {}); bru.runner.skipRequest()",
            ),
        ),
        (
            "d.yml",
            &request("d", 4, &url, "bru.setNextRequest('gone')"),
        ),
        ("e.yml", &request("e", 5, &url, "bru.setNextRequest('b')")),
        ("f.yml", &request("f", 6, &url, "")),
    ]);
    let report = dir.path().join("report.json");
    let run = tern(&["run", text(dir.path()), "--reporter-json", text(&report)]);
    assert_eq!(run.code, 0, "{}{}", run.out, run.err);
    let report = json(&report);
    let requests = report["requests"].as_array().unwrap();
    let names: Vec<_> = requests
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["a", "c", "d", "e", "b"]);
    assert_eq!(requests[1]["skipped"], "A script skipped the request.");
    assert_eq!(requests[1]["tests"][0]["passed"], true);
    assert_eq!(report["summary"]["skipped"], 1);
    let warning = "warning: The next request \"gone\" was not found.";
    assert!(run.out.contains(warning), "{}", run.out);
}

#[test]
fn a_failed_test_of_a_skipped_request_fails_the_run() {
    let server = server();
    let code = "test('bad', () => { throw 1 }); bru.runner.skipRequest()";
    let dir = collection(&[
        ("a.yml", &before("a", 1, &server.url("/ok"), code)),
        ("b.yml", &request("b", 2, &server.url("/ok"), "")),
    ]);
    let run = tern(&["run", text(dir.path())]);
    assert_eq!(run.code, 1);
    let totals = "Requests: 1 passed, 1 failed, 0 skipped";
    assert!(run.out.contains(totals), "{}", run.out);
}

#[test]
fn options_with_a_wrong_value() {
    let dir = collection(&[
        ("a.yml", &request("A", 1, "http://127.0.0.1:1", "")),
        ("empty.csv", "a,b\n"),
        ("wrong.csv", "a,b\n1\n"),
        ("wrong.json", "{}"),
        ("wrong.yml.txt", "variables: 5"),
    ]);
    let root = text(dir.path());
    let file = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
    for (option, value, message) in [
        ("--iteration-count", "0".into(), "needs a number above 0"),
        ("--iteration-count", "x".into(), "needs a number above 0"),
        ("--csv-file-path", file("none.csv"), "Could not open"),
        ("--csv-file-path", file("empty.csv"), "has no rows"),
        ("--csv-file-path", file("wrong.csv"), "is not valid"),
        ("--json-file-path", file("wrong.json"), "is not valid"),
        ("--env-file", file("none.yml"), "none.yml"),
        ("--env-file", file("wrong.yml.txt"), "wrong.yml.txt"),
        ("--tags", "none".into(), "No requests to run."),
    ] {
        let run = tern(&["run", root, option, &value]);
        assert_eq!(run.code, 2, "{option} {value}");
        assert!(run.err.contains(message), "{}", run.err);
    }
    let run = tern(&["run", root, "--csv-file-path=a", "--json-file-path=b"]);
    assert_eq!(run.err, "Use only one data file.\n");
    let run = tern(&["run", root, "--tests-only=1"]);
    assert_eq!(run.err, "--tests-only takes no value.\n");
    let run = tern(&["run", root, "--reporter-html", "/none/r.html"]);
    assert!(run.err.contains("Could not write /none/r.html"));
}

#[test]
fn tags_and_tests_select_the_requests() {
    let server = server();
    let ok = server.url("/ok");
    let tagged = |name: &str, tags: &str, script: &str| {
        let text = request(name, 1, &ok, script);
        text.replacen("info:\n", &format!("info:\n  tags: [{tags}]\n"), 1)
    };
    let dir = collection(&[
        ("a.yml", &tagged("A", "one", "test('a', () => {})")),
        ("b.yml", &tagged("B", "two", "")),
        ("f/folder.yml", "info:\n  name: F\n  tags: [one]\n"),
        ("f/g/c.yml", &tagged("C", "", "")),
        ("f/d.yml", &tagged("D", "slow", "// test('d')")),
    ]);
    for (options, expected) in [
        (vec!["--tags", "one"], vec!["A", "F/D", "F/g/C"]),
        (
            vec!["--tags", "one, two", "--exclude-tags=slow"],
            vec!["A", "B", "F/g/C"],
        ),
        (vec!["--tags", "slow", "--tags", "two"], vec!["B", "F/D"]),
        (vec!["--exclude-tags", "one"], vec!["B"]),
        (vec!["--tests-only"], vec!["A"]),
    ] {
        let run = tern(&[&["run", text(dir.path())], options.as_slice()].concat());
        assert_eq!(run.code, 0, "{}{}", run.out, run.err);
        let lines = run.out.lines().filter_map(|l| l.strip_suffix(" ms)"));
        let mut found: Vec<_> = lines.map(|l| l.split(": ").next().unwrap()).collect();
        found.sort();
        assert_eq!(found, expected, "{options:?}");
    }
}

#[test]
fn a_data_file_repeats_the_run() {
    let server = server();
    let url = server.url("/ok?{{name}}-{{n}}");
    let code = "console.log(req.getUrl().split('?')[1], bru.runner.iterationIndex, bru.interpolate('{{name}}-{{n}}'), typeof bru.runner.iterationData.get('n'), bru.getVar('last')); bru.runner.iterationData.set('n', 9); bru.setVar('last', bru.runner.iterationIndex); if (bru.getEnvVar('stop') == bru.runner.iterationIndex) bru.runner.stopExecution(); test('t', () => expect(bru.getEnvVar('bad') == bru.runner.iterationIndex).to.equal(false))";
    let dir = collection(&[
        ("a.yml", &request("A", 1, &url, code)),
        ("d.csv", "\u{feff}name, n\n x , 1\n\n\"y,z\",2\n"),
        (
            "d.json",
            r#"[{"name": "x", "n": 1}, {"name": "y", "n": 2}]"#,
        ),
    ]);
    let run = |options: &[&str]| {
        let report = dir.path().join("report.json");
        let root = [
            &["run", text(dir.path()), "--reporter-json", text(&report)],
            options,
        ]
        .concat();
        let run = tern(&root);
        let report = json(&report);
        let names = report["requests"].as_array().unwrap().iter();
        let names: Vec<_> = names
            .map(|r| r["name"].as_str().unwrap().to_string())
            .collect();
        let logs = run.out.lines().filter_map(|l| l.strip_prefix("  log: "));
        let logs: Vec<_> = logs
            .map(|l| l.split_once(' ').unwrap().1.to_string())
            .collect();
        (run.code, names, logs)
    };
    let labels = ["[1/2] A", "[2/2] A"].map(String::from).to_vec();
    let csv = dir.path().join("d.csv");
    let (code, names, logs) = run(&["--csv-file-path", text(&csv)]);
    assert_eq!((code, names), (0, labels.clone()));
    assert_eq!(logs, ["0 x-1 string undefined", "1 y,z-2 string 0"]);
    let data = dir.path().join("d.json");
    let (_, _, logs) = run(&["--json-file-path", text(&data)]);
    assert_eq!(logs, ["0 x-1 number undefined", "1 y-2 number 0"]);
    let (code, names, _) = run(&["--iteration-count", "2"]);
    assert_eq!((code, names), (0, labels.clone()));
    let (code, names, _) = run(&["--iteration-count=2", "--env-var=stop=0"]);
    assert_eq!((code, names), (0, labels[..1].to_vec()));
    let (code, names, _) = run(&["--iteration-count=2", "--env-var=bad=0", "--bail"]);
    assert_eq!((code, names), (1, labels[..1].to_vec()));
    let (code, names, _) = run(&["--iteration-count=2", "--env-var=bad=0"]);
    assert_eq!((code, names), (1, labels));
}

#[test]
fn an_environment_file_gives_variables() {
    let server = server();
    let code = "console.log(bru.getEnvName(), bru.getEnvVar('a'), bru.getEnvVar('b'), bru.getEnvVar('key'))";
    let dir = collection(&[
        ("a.yml", &request("A", 1, &server.url("/ok"), code)),
        (
            "environments/local.yml",
            "name: local\nvariables:\n  - name: a\n    value: own\n",
        ),
        (
            "more.txt",
            "name: more\nextends: gone\nvariables:\n  - name: a\n    value: file\n  - name: b\n    value: b1\n  - name: key\n    secret: true\n",
        ),
    ]);
    let file = dir.path().join("more.txt");
    let base = [
        "run",
        text(dir.path()),
        "--env-file",
        text(&file),
        "--env-var",
        "key=s3cr3t",
    ];
    for (options, expected) in [
        (vec![], "  log: more file b1 ***\n"),
        (vec!["--env", "local"], "  log: local own b1 ***\n"),
    ] {
        let run = tern(&[base.as_slice(), &options].concat());
        assert_eq!(run.code, 0, "{}{}", run.out, run.err);
        assert!(run.out.contains(expected), "{}", run.out);
    }
}

fn reported_collection(url: &str) -> TempDir {
    let secret = "http:\n  method: POST\n  url: \"URL?key={{password}}\"\n  headers:\n    - name: X-Key\n      value: \"{{password}}\"\n    - name: X-Plain\n      value: <b>\n  auth:\n    type: basic\n    username: me\n    password: \"{{password}}\"\n  body:\n    type: form-urlencoded\n    data:\n      - name: p\n        value: \"{{password}}\"\n      - name: shown\n        value: \"1\"\n";
    collection(&[
        (
            "environments/local.yml",
            "name: local\nvariables:\n  - name: password\n    secret: true\n",
        ),
        (
            "a.yml",
            &format!(
                "info:\n  name: A <1>\n  seq: 1\n{}runtime:\n  assertions:\n    - expression: res.status\n      operator: eq\n      value: \"200\"\n",
                secret.replace("URL", url)
            ),
        ),
        ("b.yml", &request("B", 2, "http://127.0.0.1:1/", "")),
        (
            "c.yml",
            "info:\n  name: C\n  type: grpc\n  seq: 3\ngrpc:\n  url: x\n",
        ),
    ])
}

fn reports(dir: &TempDir, options: &[&str]) -> (Value, String) {
    let (page, report) = (dir.path().join("r.html"), dir.path().join("r.json"));
    let files = [
        "run",
        text(dir.path()),
        "--env=local",
        "--env-var=password=s3cr et&<pw>",
        "--reporter-html",
        text(&page),
        "--reporter-json",
        text(&report),
    ];
    let run = tern(&[&files, options].concat());
    assert_eq!(run.code, 1, "{}{}", run.out, run.err);
    (json(&report), fs::read_to_string(&page).unwrap())
}

#[test]
fn reports_contain_the_messages() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.path("/a");
        then.status(200)
            .header("Set-Cookie", "session=hidden-session")
            .header("X-Answer", "yes")
            .body("got s3cr et&<pw> <i>");
    });
    let dir = reported_collection(&server.url("/a"));
    let (report, page) = reports(&dir, &[]);
    let first = &report["requests"][0];
    let request = &first["request"];
    assert_eq!(request["method"], "POST");
    assert_eq!(request["url"], server.url("/a?key=***"));
    assert_eq!(request["body"], "p=***&shown=1");
    let header = |message: &Value, name: &str| {
        let headers = message["headers"].as_array().unwrap().iter();
        let mut found = headers.filter(|h| h["name"] == name);
        found
            .next()
            .map(|h| h["value"].as_str().unwrap().to_string())
    };
    assert_eq!(header(request, "authorization").unwrap(), "***");
    assert_eq!(header(request, "x-key").unwrap(), "***");
    assert_eq!(header(request, "x-plain").unwrap(), "<b>");
    let response = &first["response"];
    assert_eq!(response["status"], 200);
    assert_eq!(response["statusText"], "OK");
    assert_eq!(response["sizeBytes"], 20);
    assert_eq!(response["body"], "got *** <i>");
    assert_eq!(header(response, "set-cookie").unwrap(), "***");
    assert_eq!(header(response, "x-answer").unwrap(), "yes");
    let second = &report["requests"][1];
    assert_eq!(second["request"]["url"], "http://127.0.0.1:1/");
    assert_eq!(second["response"], Value::Null);
    assert_eq!(report["requests"][2]["request"], Value::Null);

    for part in [
        "<h1>T</h1>",
        "local",
        "1 passed, 1 failed, 1 skipped",
        "A &lt;1&gt;",
        "x-plain: &lt;b&gt;",
        "got *** &lt;i&gt;",
        "p=***&amp;shown=1",
        "res.status",
        "gRPC requests are not supported.",
        "Could not connect",
    ] {
        assert!(page.contains(part), "{part}\n{page}");
    }
    for text in [report.to_string(), page] {
        for secret in ["s3cr", "hidden-session", "bWU6"] {
            assert!(!text.contains(secret), "{secret}\n{text}");
        }
        assert!(!text.contains("<script"));
    }

    server.reset();
    server.mock(|when, then| {
        when.path("/a");
        then.status(500).body([0xff, 0xfe, 0x00]);
    });
    let (report, _) = reports(&dir, &[]);
    let body = &report["requests"][0]["response"]["body"];
    assert_eq!(body, "(3 bytes of binary data)");
}

#[test]
fn reports_leave_out_parts() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.path("/a");
        then.status(200).header("X-Answer", "yes").body("answer");
    });
    let dir = reported_collection(&server.url("/a"));
    let parts = |options: &[&str]| {
        let (report, page) = reports(&dir, options);
        let first = &report["requests"][0];
        let has = |message: &str, name: &str| {
            let mut headers = first[message]["headers"].as_array().unwrap().iter();
            headers.any(|h| h["name"] == name)
        };
        let in_report = [
            has("request", "x-plain"),
            has("response", "x-answer"),
            has("request", "x-key"),
            first["request"]["body"].is_string(),
            first["response"]["body"].is_string(),
        ];
        let in_page = ["x-plain: ", "x-answer: ", "x-key: ", "shown=1", ">answer<"];
        assert_eq!(in_page.map(|part| page.contains(part)), in_report);
        in_report
    };
    assert_eq!(parts(&[]), [true; 5]);
    assert_eq!(
        parts(&["--reporter-skip-all-headers"]),
        [false, false, false, true, true]
    );
    assert_eq!(
        parts(&["--reporter-skip-headers", "X-Plain, x-ANSWER"]),
        [false, false, true, true, true]
    );
    assert_eq!(
        parts(&["--reporter-skip-request-body"]),
        [true, true, true, false, true]
    );
    assert_eq!(
        parts(&["--reporter-skip-response-body"]),
        [true, true, true, true, false]
    );
    assert_eq!(
        parts(&["--reporter-skip-body"]),
        [true, true, true, false, false]
    );
}

fn pair_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        loop {
            let pair = [(); 2].map(|()| {
                let mut lines = BufReader::new(listener.accept().unwrap().0);
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    lines.read_line(&mut head).unwrap();
                }
                (lines.into_inner(), head)
            });
            for (mut stream, head) in pair {
                let path = head.split(' ').nth(1).unwrap();
                let cookie = head.lines().find(|l| l.starts_with("cookie"));
                let body = format!("{path} {}", cookie.unwrap_or("none"));
                let length = body.len();
                write!(stream, "HTTP/1.1 200 OK\r\nset-cookie: c={}\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}", &path[1..]).unwrap();
            }
        }
    });
    url
}

#[test]
fn parallel_iterations_run_at_the_same_time() {
    let url = pair_server();
    let code = "console.log(res.getBody(), bru.getVar('last')); bru.setVar('last', bru.runner.iterationIndex)";
    let dir = collection(&[
        ("a.yml", &request("A", 1, &format!("{url}/{{{{n}}}}"), code)),
        ("b.yml", &request("B", 2, &format!("{url}/{{{{n}}}}"), code)),
        ("d.csv", "n\nx\ny\n"),
    ]);
    let (report, data) = (dir.path().join("r.json"), dir.path().join("d.csv"));
    let run = tern(&[
        "run",
        text(dir.path()),
        "--parallel",
        "--csv-file-path",
        text(&data),
        "--reporter-json",
        text(&report),
    ]);
    assert_eq!(run.code, 0, "{}", run.out);
    for block in [
        "[1/2] A: 200 OK",
        "  log: /x none undefined\n",
        "  log: /x cookie: c=x 0\n",
        "  log: /y none undefined\n",
        "  log: /y cookie: c=y 1\n",
    ] {
        assert!(run.out.contains(block), "{block}\n{}", run.out);
    }
    let report = json(&report);
    let names = report["requests"].as_array().unwrap().iter();
    let names: Vec<_> = names.map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["[1/2] A", "[1/2] B", "[2/2] A", "[2/2] B"]);
}

#[test]
fn a_failure_stops_parallel_iterations() {
    let server = server();
    let fail = "test('t', () => expect(1).to.equal(2))";
    let dir = collection(&[
        ("a.yml", &request("A", 1, &server.url("/ok"), fail)),
        ("b.yml", &request("B", 2, &server.url("/ok"), fail)),
    ]);
    let run = tern(&[
        "run",
        text(dir.path()),
        "--parallel",
        "--bail",
        "--iteration-count=100",
    ]);
    assert_eq!(run.code, 1, "{}", run.err);
    let sent = run.out.lines().filter(|l| l.contains("] A: ")).count();
    assert!((1..=16).contains(&sent), "{}", run.out);
    assert!(!run.out.contains("] B: "), "{}", run.out);
}

#[test]
fn global_environments_in_a_run() {
    let server = server();
    let code = "console.log(bru.getGlobalEnvVar('a'), bru.getVar('last'), bru.getGlobalEnvVar('key')); bru.setGlobalEnvVar('a', 'changed'); bru.setVar('last', bru.interpolate('{{a}}-{{b}}'))";
    let dir = collection(&[
        (
            "c/opencollection.yml",
            "info:\n  name: C\nrequest:\n  variables:\n    - name: b\n      value: own\n",
        ),
        ("c/a.yml", &request("A", 1, &server.url("/ok"), code)),
        ("c/b.yml", &request("B", 2, &server.url("/ok"), code)),
        ("workspace.yml", "info:\n  name: W\n"),
        (
            "environments/base.yml",
            "name: base\nvariables:\n  - name: b\n    value: hidden\n",
        ),
        (
            "environments/shared.yml",
            "name: shared\nextends: base\nvariables:\n  - name: a\n    value: one\n  - name: key\n    secret: true\n",
        ),
    ]);
    let place = dir.path();
    let root = place.join("c");
    let logs = |options: &[&str]| {
        let run = tern(&[&["run", text(&root)], options].concat());
        assert_eq!(run.code, 0, "{}{}", run.out, run.err);
        let logs = run.out.lines().filter_map(|l| l.strip_prefix("  log: "));
        logs.map(String::from).collect::<Vec<_>>()
    };
    let (mut before, mut after) = (BTreeMap::new(), BTreeMap::new());
    files(place, &mut before);
    let shared = ["--global-env", "shared", "--global-env-var", "key=s3cret"];
    assert_eq!(
        logs(&shared),
        ["one undefined ***", "changed changed-own ***"]
    );
    let replaced = [&shared[..], &["--global-env-var=a=two"]].concat();
    assert_eq!(logs(&replaced)[0], "two undefined ***");
    assert_eq!(
        logs(&["--global-env-var", "a=x"])[0],
        "x undefined undefined"
    );
    files(place, &mut after);
    assert_eq!(before, after);

    fs::remove_file(place.join("workspace.yml")).unwrap();
    let fails = |options: &[&str], message: &str| {
        let run = tern(&[&["run", text(&root)], options].concat());
        assert_eq!(run.code, 2, "{}", run.out);
        assert!(run.err.contains(message), "{}", run.err);
    };
    fails(&shared, "Use --workspace-path");
    fails(&["--workspace-path", text(place)], "has no workspace.yml");
    let other = tempfile::tempdir().unwrap();
    fs::create_dir(other.path().join("environments")).unwrap();
    fs::write(other.path().join("workspace.yml"), "").unwrap();
    let file = other.path().join("environments/shared.yml");
    fs::write(&file, "name: shared\nextends: gone\nvariables: []\n").unwrap();
    let path = ["--workspace-path", text(other.path())];
    let run = tern(&[&["run", text(&root), "--global-env=shared"], &path[..]].concat());
    assert_eq!(run.code, 0, "{}", run.out);
    assert!(run.out.contains("\"gone\" was not found"), "{}", run.out);
    fails(
        &[&path[..], &["--global-env=none"]].concat(),
        "The workspace has no environment \"none\".",
    );
    fs::write(&file, "name: [").unwrap();
    fails(
        &[&path[..], &["--global-env=shared"]].concat(),
        "shared.yml",
    );
}

#[test]
fn an_import_runs_in_the_terminal() {
    let server = server();
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).display().to_string();
    let source = path("shop.json");
    let environment = path("stage.json");
    fs::write(&source, r#"{
        "info": {"name": "Shop", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
        "item": [{"name": "Users", "item": [{
            "name": "Get",
            "event": [
                {"listen": "prerequest", "script": {"exec": ["pm.environment.set('place', 'ok');"]}},
                {"listen": "test", "script": {"exec": [
                    "pm.test('status', () => pm.response.to.have.status(200));",
                    "pm.test('id', () => pm.expect(pm.response.json().id).to.eql(7));",
                    "pm.test('header', () => pm.expect(pm.response.headers.get('none')).to.be.undefined);",
                    "pm.sendRequest(pm.environment.get('host') + '/ok', (error, response) => {",
                    "  pm.test('second', () => pm.expect(response.json().id).to.eql(7));",
                    "});"
                ]}}
            ],
            "request": {"method": "GET", "url": "{{host}}/{{place}}"}
        }]}]
    }"#).unwrap();
    let values = format!(
        r#"{{"name": "Stage", "values": [{{"key": "host", "value": "{}"}}, {{"key": "key", "value": "s3", "type": "secret"}}]}}"#,
        server.base_url()
    );
    fs::write(&environment, values).unwrap();
    let out = path("");
    let name = ["--collection-name=My Shop", "--env", &environment];
    let words = ["import", "postman", "--source", &source, "--output", &out];
    let result = tern(&[&words[..], &name].concat());
    assert_eq!((result.code, result.err.as_str()), (0, ""));
    assert!(result.out.contains("my-shop"), "{}", result.out);
    assert!(result.out.contains("note: The values of secret variables"));
    let run = tern(&["run", &path("my-shop"), "--env", "Stage"]);
    assert_eq!(run.code, 0, "{}{}", run.out, run.err);
    for test in ["status", "id", "header", "second"] {
        assert!(run.out.contains(test), "{}", run.out);
    }

    let text = fs::read_to_string(&source).unwrap();
    fs::write(&source, text.replace("pm.sendRequest", "pm.other")).unwrap();
    let result = tern(&words);
    assert!(result.out.contains("note: The scripts use functions"));
    assert!(dir.path().join("shop").is_dir());

    let api = path("api.yml");
    let text = format!(
        "openapi: 3.0.0\ninfo: {{title: Api}}\nservers: [{{url: '{}', description: Local}}]\npaths:\n  /ok:\n    get: {{operationId: getOk, responses: {{}}}}\n",
        server.base_url()
    );
    fs::write(&api, text).unwrap();
    let options = ["--group-by", "path", "--request-name-source=operationId"];
    let words = ["import", "openapi", "--source", &api, "--output", &out];
    let result = tern(&[&words[..], &options].concat());
    assert_eq!(result.code, 0, "{}", result.err);
    let run = tern(&["run", &path("api"), "--env", "Local"]);
    assert_eq!(run.code, 0, "{}{}", run.out, run.err);
    assert!(run.out.contains("getOk"), "{}", run.out);

    let old = path("old");
    fs::create_dir(&old).unwrap();
    fs::write(dir.path().join("old/bruno.json"), r#"{"name": "Old"}"#).unwrap();
    let text = format!(
        "meta {{\n  name: bruOk\n  type: http\n}}\n\nget {{\n  url: {}/ok\n}}\n\nassert {{\n  res.body.id: eq 7\n}}\n",
        server.base_url()
    );
    fs::write(dir.path().join("old/ok.bru"), text).unwrap();
    assert!(tern(&["run", &old]).err.contains("tern import bru"));
    let words = ["import", "bru", "--source", &old, "--output", &out];
    let result = tern(&[&words[..], &["--collection-name", "New"]].concat());
    assert_eq!(result.code, 0, "{}", result.err);
    let run = tern(&["run", &path("new")]);
    assert_eq!(run.code, 0, "{}{}", run.out, run.err);
    assert!(run.out.contains("bruOk"), "{}", run.out);

    for (words, message) in [
        (vec!["--output", "x"], "--source is missing."),
        (
            vec!["--group-by", "x"],
            "--group-by needs one of: tags, path.",
        ),
        (vec!["--auth-placement"], "--auth-placement needs a value."),
        (vec!["--source", "x"], "--output is missing."),
        (vec!["--source"], "--source needs a value."),
        (vec!["--other"], "Unknown argument: --other"),
        (
            vec!["--source", "none", "--output", "x"],
            "cannot import none",
        ),
        (
            vec!["--source", &environment, "--output", "x"],
            "has no collection.",
        ),
        (
            vec!["--source", &source, "--output", "none"],
            "cannot write",
        ),
        (
            vec!["--source", &source, "--output", &out, "--env", "none"],
            "cannot import none",
        ),
    ] {
        let result = tern(&[&["import"], &words[..]].concat());
        assert_eq!(result.code, 2, "{message}");
        assert!(result.err.contains(message), "{}", result.err);
    }
}
