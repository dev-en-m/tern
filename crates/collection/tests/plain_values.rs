use std::fs;

use collection::{BodyField, Environment, load_collection, load_request, save_request};

const FORM: &str = "      - {name: off, value: x}\n      - {name: n, value: 42}\n      - {name: a, value: true}\n      - {name: b, value: yes}\n      - {name: c, value: null}\n      - {name: d}\n";

fn body(kind: &str, data: &str) -> Option<BodyField> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("r.yml");
    let text = format!(
        "info:\n  name: r\nhttp:\n  url: http://x\n  body:\n    type: {kind}\n    data:\n{data}"
    );
    fs::write(&path, text).unwrap();
    let file = load_request(&path).unwrap();
    save_request(&path, &file).unwrap();
    assert_eq!(load_request(&path).unwrap(), file);
    file.http.unwrap().body
}

#[test]
fn a_form_accepts_values_without_quotes() {
    let Some(BodyField::Known(collection::Body::FormUrlencoded { data })) =
        body("form-urlencoded", FORM)
    else {
        panic!("not a form body");
    };
    let data: Vec<_> = data
        .iter()
        .map(|e| (e.name.as_str(), e.value.as_str()))
        .collect();
    assert_eq!(
        data,
        [
            ("off", "x"),
            ("n", "42"),
            ("a", "true"),
            ("b", "yes"),
            ("c", ""),
            ("d", ""),
        ]
    );
}

#[test]
fn a_multipart_form_accepts_values_without_quotes() {
    let data = "      - {name: off, type: text, value: 42}\n      - {name: 7, type: file, value: [a.txt, b.txt]}\n";
    let Some(BodyField::Known(collection::Body::MultipartForm { data })) =
        body("multipart-form", data)
    else {
        panic!("not a multipart body");
    };
    assert_eq!(data[0].name, "off");
    assert_eq!(data[0].value, collection::MultipartValue::One("42".into()));
    assert_eq!(data[1].name, "7");
    assert_eq!(
        data[1].value,
        collection::MultipartValue::Many(vec!["a.txt".into(), "b.txt".into()])
    );
}

#[test]
fn a_form_value_that_is_a_list_is_not_supported() {
    assert!(matches!(
        body("form-urlencoded", "      - {name: a, value: [1]}\n"),
        Some(BodyField::Unsupported(_))
    ));
}

#[test]
fn a_variable_keeps_the_word_yes() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("opencollection.yml"),
        "opencollection: 1.0.0\n",
    )
    .unwrap();
    fs::create_dir(dir.path().join("environments")).unwrap();
    fs::write(
        dir.path().join("environments/a.yml"),
        "name: a\nvariables:\n  - {name: answer, value: yes}\n  - {name: flag, value: true}\n",
    )
    .unwrap();
    let collection = load_collection(dir.path()).unwrap();
    let environment: &Environment = &collection.environments[0];
    assert_eq!(environment.variables[0].text().unwrap(), "yes");
    assert_eq!(environment.variables[1].text().unwrap(), "true");
}

#[test]
fn numbers_without_quotes_keep_their_text() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("opencollection.yml"), "opencollection: 1.0.0\n").unwrap();
    fs::create_dir(root.join("environments")).unwrap();
    let values = [
        ("200_3", "200_3"),
        ("007", "7"),
        ("1e3", "1000"),
        ("1.10", "1.1"),
        ("12345678901234567890123", "12345678901234567890123"),
        ("-12345678901234567890123", "-12345678901234567890123"),
    ];
    let lines: String = values
        .iter()
        .enumerate()
        .map(|(i, (value, _))| format!("  - {{name: v{i}, value: {value}}}\n"))
        .collect();
    let extra = "other: {a: 1, b: -2, c: 1.5, d: true, e: null, f: [x]}\n";
    fs::write(
        root.join("environments/a.yml"),
        format!("name: a\nvariables:\n{lines}{extra}"),
    )
    .unwrap();
    let collection = load_collection(root).unwrap();
    assert!(collection.errors.is_empty(), "{:?}", collection.errors);
    let environment = &collection.environments[0];
    let expected = serde_json::json!({"a": 1, "b": -2, "c": 1.5, "d": true, "e": null, "f": ["x"]});
    assert_eq!(environment.other["other"], expected);
    for (variable, (_, text)) in environment.variables.iter().zip(values) {
        assert_eq!(variable.text().unwrap(), text);
    }
}

#[test]
fn a_file_with_a_long_number_can_still_be_broken() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("r.yml");
    for other in ["http: 1", "b: !!binary /w=="] {
        fs::write(&path, format!("a: 12345678901234567890123\n{other}\n")).unwrap();
        let error = load_request(&path).unwrap_err().to_string();
        assert!(error.contains("12345678901234567890123"), "{error}");
    }
}

#[test]
fn a_form_keeps_long_numbers() {
    let Some(BodyField::Known(collection::Body::FormUrlencoded { data })) = body(
        "form-urlencoded",
        "      - {name: a, value: 200_3}\n      - {name: b, value: 1e3}\n      - {name: c, value: 12345678901234567890123}\n",
    ) else {
        panic!("not a form body");
    };
    let values: Vec<_> = data.iter().map(|e| e.value.as_str()).collect();
    assert_eq!(values, ["200_3", "1000", "12345678901234567890123"]);
}
