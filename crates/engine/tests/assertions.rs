use std::time::Duration;

use collection::Assertion;
use engine::{Outcome, Response, Variables, check};
use serde_json::json;

fn response(body: &str) -> Response {
    Response {
        status: 200,
        status_text: "OK".into(),
        duration: Duration::from_millis(5),
        size_bytes: body.len(),
        headers: vec![("content-type".into(), "application/json".into())],
        body: body.as_bytes().to_vec(),
        content_type: Some("application/json".into()),
        cookies: Vec::new(),
    }
}

fn run(expression: &str, operator: &str, value: Option<&str>, body: &str) -> (Outcome, String) {
    let mut assertion = json!({ "expression": expression, "operator": operator });
    if let Some(value) = value {
        assertion["value"] = json!(value);
    }
    let assertion: Assertion = serde_json::from_value(assertion).unwrap();
    let variables = Variables::from([("id".to_string(), "7".to_string())]);
    let result = check(&[assertion], &response(body), &variables).remove(0);
    (result.outcome, result.actual)
}

const BODY: &str =
    r#"{"user":{"id":7,"name":"Ada","tags":["a","b"]},"items":[{"n":1},{"n":2}],"ok":null}"#;

fn passes(expression: &str, operator: &str, value: Option<&str>) {
    assert_eq!(
        run(expression, operator, value, BODY).0,
        Outcome::Passed,
        "{expression} {operator} {value:?}"
    );
}

fn fails(expression: &str, operator: &str, value: Option<&str>) {
    assert_eq!(
        run(expression, operator, value, BODY).0,
        Outcome::Failed,
        "{expression} {operator} {value:?}"
    );
}

#[test]
fn status_operators() {
    passes("res.status", "eq", Some("200"));
    passes("res.status", "neq", Some("404"));
    fails("res.status", "eq", Some("201"));
    passes("res.status", "gt", Some("199"));
    passes("res.status", "gte", Some("200"));
    passes("res.status", "lt", Some("300"));
    passes("res.status", "lte", Some("200"));
    fails("res.status", "lt", Some("200"));
    fails("res.status", "gt", Some("abc"));
}

#[test]
fn body_paths() {
    passes("res.body.user.id", "eq", Some("{{id}}"));
    passes("res.body.user.name", "eq", Some("Ada"));
    passes("res.body.user.name", "eq", Some("\"Ada\""));
    passes("res.body.items[1].n", "eq", Some("2"));
    passes("res.body.user.tags", "contains", Some("b"));
    fails("res.body.user.tags", "contains", Some("c"));
    passes("res.body.user.name", "contains", Some("d"));
    fails("res.body.user", "contains", Some("x"));
    fails("res.body.missing", "contains", Some("x"));
    passes("res.body.user", "isDefined", None);
    passes("res.body.ok", "isDefined", None);
    fails("res.body.missing", "isDefined", None);
    fails("res.body.items[9].n", "eq", Some("1"));
    fails("res.body.user.name[0]", "eq", Some("A"));
    passes("res.body", "contains", Some("Ada"));
}

#[test]
fn actual_value_is_shown() {
    assert_eq!(run("res.body.user.id", "eq", Some("1"), BODY).1, "7");
    assert_eq!(run("res.body.user.name", "eq", Some("x"), BODY).1, "Ada");
    assert_eq!(
        run("res.body.missing", "eq", Some("x"), BODY).1,
        "undefined"
    );
    assert_eq!(
        run("res.body.user.tags", "eq", Some("x"), BODY).1,
        r#"["a","b"]"#
    );
    let long = format!("\"{}\"", "x".repeat(300));
    assert_eq!(
        run("res.body", "eq", Some("x"), &long).1.chars().count(),
        201
    );
}

#[test]
fn text_body_and_headers() {
    passes("res.headers.content-type", "contains", Some("json"));
    passes("res.headers.Content-Type", "eq", Some("application/json"));
    fails("res.headers.x-missing", "isDefined", None);
    assert_eq!(
        run("res.body", "eq", Some("hello"), "hello").0,
        Outcome::Passed
    );
    assert_eq!(
        run("res.body.a", "isDefined", None, "hello").0,
        Outcome::Failed
    );
}

#[test]
fn unsupported_operators_and_expressions() {
    for (expression, operator) in [
        ("res.status", "matches"),
        ("res.responseTime", "lt"),
        ("req.url", "eq"),
        ("res.headers", "eq"),
        ("res.bodyX", "eq"),
    ] {
        assert_eq!(
            run(expression, operator, Some("1"), BODY).0,
            Outcome::Unsupported,
            "{expression} {operator}"
        );
    }
}

#[test]
fn disabled_assertions_are_skipped_and_fields_are_reported() {
    let assertions: Vec<Assertion> = serde_json::from_value(json!([
        { "expression": "res.status", "operator": "eq", "value": "200", "disabled": true },
        { "expression": "res.status", "operator": "eq", "value": 200 },
        { "operator": "isDefined" }
    ]))
    .unwrap();
    let results = check(&assertions, &response("{}"), &Variables::new());
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].expression, "res.status");
    assert_eq!(results[0].operator, "eq");
    assert_eq!(results[0].expected, "200");
    assert_eq!(results[0].outcome, Outcome::Passed);
    assert_eq!(results[1].outcome, Outcome::Unsupported);
    assert_eq!(results[1].expected, "");
}
