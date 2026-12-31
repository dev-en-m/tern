use std::time::Duration;

use script::{
    Assertion, Check, Context, Outcome, Response, ScriptError, check, run, run_with_limit,
};

const BODY: &str = r#"{"user":{"id":7,"name":"Ada","tags":["a","b"],"zip":"0123"},"items":[{"n":1},{"n":2}],"none":[],"blank":"","ok":null,"yes":true,"no":false}"#;

fn context(body: &str) -> Context {
    Context {
        response: Some(Response {
            status: 200,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: body.into(),
            time_ms: 42,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn row(expression: &str, operator: &str, expected: &str, body: &str) -> Check {
    let assertion = Assertion {
        expression: expression.into(),
        operator: operator.into(),
        expected: expected.into(),
    };
    check(&[assertion], &context(body)).unwrap().remove(0)
}

fn all(outcome: Outcome, rows: &[(&str, &str, &str)]) {
    for (expression, operator, expected) in rows {
        assert_eq!(
            row(expression, operator, expected, BODY).outcome,
            outcome,
            "{expression} {operator} {expected}"
        );
    }
}

#[test]
fn every_operator_passes() {
    all(
        Outcome::Passed,
        &[
            ("res.status", "eq", "200"),
            ("res.body.user.name", "eq", "Ada"),
            ("res.body.user.name", "eq", "\"Ada\""),
            ("res.body.user.name", "eq", "'Ada'"),
            ("res.body.yes", "eq", "true"),
            ("res.body.no", "eq", "false"),
            ("res.body.ok", "eq", "null"),
            ("res.body.missing", "eq", "undefined"),
            ("res.body.blank", "eq", ""),
            ("res.status", "neq", "404"),
            ("res.status", "gt", "199"),
            ("res.status", "gte", "200"),
            ("res.status", "lt", "300"),
            ("res.status", "lte", "200"),
            ("res.status", "in", "200, 201"),
            ("res.status", "in", "[200, 201]"),
            ("res.status", "notIn", "404, 500"),
            ("res.body.user.name", "contains", "d"),
            ("res.body.user.tags", "contains", "b"),
            ("res.body.user.tags", "notContains", "c"),
            ("res.body.items", "length", "2"),
            ("res.body.user.name", "matches", "^A"),
            ("res.body.user.name", "matches", "/^A/"),
            ("res.body.user.name", "notMatches", "^B"),
            ("res.body.user.name", "startsWith", "Ad"),
            ("res.body.user.name", "endsWith", "da"),
            ("res.status", "between", "200, 299"),
            ("res.body.none", "isEmpty", ""),
            ("res.body.items", "isNotEmpty", ""),
            ("res.body.ok", "isNull", ""),
            ("res.body.missing", "isUndefined", ""),
            ("res.body.ok", "isDefined", ""),
            ("res.body.yes", "isTruthy", ""),
            ("res.body.no", "isFalsy", ""),
            ("res.body.user", "isJson", ""),
            ("res.body.items", "isJson", ""),
            ("res.body.user.id", "isNumber", ""),
            ("res.body.user.name", "isString", ""),
            ("res.body.yes", "isBoolean", ""),
            ("res.body.items", "isArray", ""),
        ],
    );
}

#[test]
fn every_operator_fails() {
    all(
        Outcome::Failed,
        &[
            ("res.status", "eq", "201"),
            ("res.body.user.zip", "eq", "0123"),
            ("res.status", "neq", "200"),
            ("res.status", "gt", "abc"),
            ("res.status", "gte", "201"),
            ("res.status", "lt", "200"),
            ("res.status", "lte", "199"),
            ("res.status", "in", "201, 202"),
            ("res.status", "notIn", "200"),
            ("res.body.user.tags", "contains", "c"),
            ("res.body.missing", "contains", "x"),
            ("res.body.user.name", "notContains", "d"),
            ("res.body.user.id", "length", "1"),
            ("res.body.user.name", "matches", "^B"),
            ("res.body.user.name", "matches", "("),
            ("res.body.missing", "matches", "undefined"),
            ("res.body.user.name", "notMatches", "^A"),
            ("res.body.user.name", "startsWith", "da"),
            ("res.body.user.id", "startsWith", "7"),
            ("res.body.user.name", "endsWith", "Ad"),
            ("res.status", "between", "300, 399"),
            ("res.body.items", "isEmpty", ""),
            ("res.body.none", "isNotEmpty", ""),
            ("res.body.missing", "isNull", ""),
            ("res.body.ok", "isUndefined", ""),
            ("res.body.missing", "isDefined", ""),
            ("res.status", "isTruthy", ""),
            ("res.body.ok", "isFalsy", ""),
            ("res.body.user.name", "isJson", ""),
            ("res.body.user.name", "isNumber", ""),
            ("res.status", "isString", ""),
            ("res.body.ok", "isBoolean", ""),
            ("res.body.user", "isArray", ""),
        ],
    );
}

#[test]
fn expressions_are_javascript() {
    all(
        Outcome::Passed,
        &[
            ("res.responseTime", "lt", "1000"),
            ("res.body.items[1].n", "eq", "2"),
            ("res.body.items.length", "eq", "2"),
            ("res.body.items.map((i) => i.n).join('-')", "eq", "1-2"),
            ("res.headers.content-type", "contains", "json"),
            ("res.headers.Content-Type", "eq", "application/json"),
            ("res.headers['content-type']", "contains", "json"),
            ("res.body.items[9].n", "isUndefined", ""),
        ],
    );
    assert_eq!(
        row("res.body", "eq", "hello", "hello").outcome,
        Outcome::Passed
    );
    let failed = row("nope", "eq", "1", BODY);
    assert_eq!(failed.outcome, Outcome::Failed);
    assert!(failed.detail.contains("ReferenceError"), "{failed:?}");
}

#[test]
fn rows_name_the_assertion_and_the_actual_value() {
    let detail = |expression: &str| row(expression, "eq", "x", BODY).detail;
    assert_eq!(
        row("res.status", "eq", "201", BODY).name,
        "res.status eq 201"
    );
    assert_eq!(
        row("res.status", "isNull", "", BODY).name,
        "res.status isNull"
    );
    assert_eq!(detail("res.body.user.id"), "Actual: 7");
    assert_eq!(detail("res.body.user.name"), "Actual: Ada");
    assert_eq!(detail("res.body.missing"), "Actual: undefined");
    assert_eq!(detail("res.body.user.tags"), r#"Actual: ["a","b"]"#);
    let long = row("res.body", "eq", "x", &"y".repeat(300)).detail;
    assert_eq!(long, format!("Actual: {}…", "y".repeat(200)));
}

#[test]
fn unknown_operators_are_unsupported() {
    all(
        Outcome::Unsupported,
        &[("res.status", "toString", "1"), ("res.status", "", "200")],
    );
}

#[test]
fn an_endless_expression_is_an_error() {
    let assertion = Assertion {
        expression: "(() => { for (;;) {} })()".into(),
        operator: "eq".into(),
        expected: "1".into(),
    };
    let error = check(&[assertion], &context(BODY)).unwrap_err();
    assert_eq!(error.message, "The script ran longer than 5 seconds.");
    assert!(check(&[], &context(BODY)).unwrap().is_empty());
}

type Rows = Vec<(String, Outcome, String)>;

fn tests(code: &str) -> (Result<(), ScriptError>, Rows) {
    let mut context = context(BODY);
    let result = run(code, &mut context);
    let rows = context
        .tests
        .into_iter()
        .map(|t| (t.name, t.outcome, t.detail))
        .collect();
    (result, rows)
}

#[test]
fn test_results() {
    let (result, rows) = tests(
        r#"
        test("status", () => { expect(res.status).to.equal(200); });
        test("name", function () { expect(res.getBody().user.name).to.equal("Bob"); });
        test("later", async () => {
          await Promise.resolve();
          expect(res.body.items).to.have.lengthOf(2);
        });
        test("throws", () => { throw new Error("boom"); });
        test("throws text", () => { throw "text"; });
        test("deep", () => { assert.deepEqual(res.body.items[0], { n: 1 }); });
        "#,
    );
    assert_eq!(result, Ok(()));
    let find = |name: &str| {
        let row = rows.iter().find(|r| r.0 == name).unwrap();
        (row.1, row.2.as_str())
    };
    assert_eq!(rows.len(), 6);
    assert_eq!(find("status"), (Outcome::Passed, ""));
    assert_eq!(
        find("name"),
        (Outcome::Failed, "expected 'Ada' to equal 'Bob'")
    );
    assert_eq!(find("later"), (Outcome::Passed, ""));
    assert_eq!(find("throws"), (Outcome::Failed, "boom"));
    assert_eq!(find("throws text"), (Outcome::Failed, "text"));
    assert_eq!(find("deep"), (Outcome::Passed, ""));
}

#[test]
fn error_outside_a_test_keeps_the_results() {
    let (result, rows) = tests("test('a', () => {});\nmissing();");
    let error = result.unwrap_err();
    assert_eq!(error.line, Some(2));
    assert!(error.message.starts_with("ReferenceError"), "{error:?}");
    assert_eq!(rows.len(), 1);
}

#[test]
fn scripts_can_await() {
    let mut context = context(BODY);
    run(
        "const id = await Promise.resolve(res.body.user.id);\nbru.setVar('id', id);",
        &mut context,
    )
    .unwrap();
    assert_eq!(context.scopes.runtime["id"], 7);
    let error = run(
        "await 1;\nawait Promise.reject(new Error('no'));",
        &mut context,
    )
    .unwrap_err();
    assert_eq!(error.message, "Error: no");
    let error = run("await new Promise(() => {});", &mut context).unwrap_err();
    assert_eq!(
        error.message,
        "The script waits for a result that never comes."
    );
}

#[test]
fn endless_async_test_stops() {
    for code in [
        "test('x', async () => { for (;;) { await null; } });",
        "test('x', async () => { await null; for (;;) {} });",
    ] {
        let error =
            run_with_limit(code, &mut context(BODY), Duration::from_millis(300)).unwrap_err();
        assert_eq!(error.message, "The script ran longer than 0.3 seconds.");
    }
}
