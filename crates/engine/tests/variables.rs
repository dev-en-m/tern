use std::path::Path;

use collection::HttpDetails;
use engine::{Options, Variables, interpolate, interpolate_text, missing_variables, send};
use httpmock::prelude::*;

fn details(yaml: &str) -> HttpDetails {
    serde_saphyr::from_str(yaml).unwrap()
}

fn vars(pairs: &[(&str, &str)]) -> Variables {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn interpolates_every_field() {
    let variables = vars(&[("v", "X")]);
    for (yaml, expected) in [
        ("url: \"{{v}}/a\"", "url: X/a"),
        (
            "params:\n  - name: \"{{v}}\"\n    value: \"{{v}}\"\n    type: query",
            "params:\n  - name: X\n    value: X\n    type: query",
        ),
        (
            "headers:\n  - name: h\n    value: \"a {{v}} b\"",
            "headers:\n  - name: h\n    value: a X b",
        ),
        (
            "body:\n  type: json\n  data: '{\"a\": \"{{v}}\"}'",
            "body:\n  type: json\n  data: '{\"a\": \"X\"}'",
        ),
        (
            "body:\n  type: form-urlencoded\n  data:\n    - name: a\n      value: \"{{v}}\"",
            "body:\n  type: form-urlencoded\n  data:\n    - name: a\n      value: X",
        ),
        (
            "body:\n  type: multipart-form\n  data:\n    - name: a\n      type: text\n      value: \"{{v}}\"",
            "body:\n  type: multipart-form\n  data:\n    - name: a\n      type: text\n      value: X",
        ),
        (
            "auth:\n  type: basic\n  username: \"{{v}}\"\n  password: \"{{v}}\"",
            "auth:\n  type: basic\n  username: X\n  password: X",
        ),
        (
            "auth:\n  type: bearer\n  token: \"{{v}}\"",
            "auth:\n  type: bearer\n  token: X",
        ),
        (
            "auth:\n  type: apikey\n  key: \"{{v}}\"\n  value: \"{{v}}\"",
            "auth:\n  type: apikey\n  key: X\n  value: X",
        ),
    ] {
        assert_eq!(interpolate(&details(yaml), &variables), details(expected));
    }
}

#[test]
fn names_are_trimmed_and_numbers_are_kept() {
    let http = details("url: \"{{ v }}\"\nseconds: 5\n");
    let out = interpolate(&http, &vars(&[("v", "X")]));
    assert_eq!(out.url.as_deref(), Some("X"));
    assert_eq!(out.other, http.other);
}

#[test]
fn nested_variables_and_loops() {
    let variables = vars(&[("a", "{{b}}/x"), ("b", "B"), ("loop", "{{loop}}")]);
    let out = interpolate(&details("url: \"{{a}}\""), &variables);
    assert_eq!(out.url.as_deref(), Some("B/x"));
    let out = interpolate(&details("url: \"{{loop}}\""), &variables);
    assert_eq!(out.url.as_deref(), Some("{{loop}}"));
}

#[test]
fn missing_variable_stays_and_is_listed() {
    let http = details(
        "url: \"{{host}}/{{a}}/{{b}}/{{ host }}\"\nheaders:\n  - name: x\n    value: \"{{open\"",
    );
    let variables = vars(&[("a", "A")]);
    let out = interpolate(&http, &variables);
    assert_eq!(out.url.as_deref(), Some("{{host}}/A/{{b}}/{{ host }}"));
    assert_eq!(out.headers[0].value, "{{open");
    assert_eq!(missing_variables(&http, &variables), ["b", "host"]);
    assert!(missing_variables(&details("url: http://x"), &variables).is_empty());
}

#[test]
fn send_replaces_variables() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.path("/users/7").header("x-user", "ada");
        then.status(200);
    });
    let http = details(
        "url: \"{{host}}/users/{{id}}\"\nheaders:\n  - name: x-user\n    value: \"{{user}}\"\n",
    );
    let options = Options {
        variables: vars(&[("host", &server.base_url()), ("id", "7"), ("user", "ada")]),
        ..Options::default()
    };
    send(&http, Path::new("."), &options).unwrap();
    mock.assert();
    assert_eq!(http.url.as_deref(), Some("{{host}}/users/{{id}}"));
}

#[test]
fn default_timeout_is_30_seconds() {
    assert_eq!(Options::default().timeout.as_secs(), 30);
}

#[test]
fn text_is_interpolated() {
    let variables = Variables::from([("id".to_string(), "7".to_string())]);
    assert_eq!(interpolate_text("a{{id}}", &variables), "a7");
}

#[test]
fn prompts_are_named_once() {
    let http: collection::HttpDetails = serde_saphyr::from_str(
        "url: \"http://x/{{?User}}/{{id}}/{{none}}\"\nheaders:\n  - {name: a, value: \"{{?User}} {{?Pass word}} {{?}}\"}\n  - {name: b, value: \"{{?Off}}\", disabled: true}\n",
    )
    .unwrap();
    let mut variables = engine::Variables::from([
        ("id".to_string(), "{{?Id}}".to_string()),
        ("unused".to_string(), "{{?Unused}}".to_string()),
    ]);
    assert_eq!(
        engine::prompts(&http, &variables),
        ["Id", "Pass word", "User"]
    );
    assert_eq!(engine::missing_variables(&http, &variables), ["none"]);
    variables.insert("?Id".into(), String::new());
    assert_eq!(engine::prompts(&http, &variables), ["Pass word", "User"]);
}
