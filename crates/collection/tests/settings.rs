use collection::{RequestFile, Settings};
use serde_json::{Value, json};

fn settings(value: Value) -> Settings {
    serde_json::from_value(value).unwrap()
}

#[test]
fn settings_round_trip_keeps_other_keys() {
    let text = "info:\n  name: r\nsettings:\n  encodeUrl: true\n  timeout: 0\n  followRedirects: inherit\n  maxRedirects: 5\n  httpVersion: http2\n";
    let original: Value = serde_saphyr::from_str(text).unwrap();
    let file: RequestFile = serde_saphyr::from_str(text).unwrap();
    let settings = file.settings.as_ref().unwrap();
    assert_eq!(settings.other["httpVersion"], "http2");
    let saved: Value = serde_saphyr::from_str(&serde_saphyr::to_string(&file).unwrap()).unwrap();
    assert_eq!(original, saved);
}

#[test]
fn typed_values_and_inherit() {
    let s = settings(json!({
        "encodeUrl": true,
        "timeout": 2500,
        "followRedirects": false,
        "maxRedirects": 2
    }));
    assert_eq!(s.encode_url(), Some(true));
    assert_eq!(s.timeout_ms(), Some(2500));
    assert_eq!(s.follow_redirects(), Some(false));
    assert_eq!(s.max_redirects(), Some(2));
    let s = settings(json!({
        "encodeUrl": "inherit",
        "timeout": "inherit",
        "followRedirects": "inherit",
        "maxRedirects": "inherit"
    }));
    assert_eq!(s.encode_url(), None);
    assert_eq!(s.timeout_ms(), None);
    assert_eq!(s.follow_redirects(), None);
    assert_eq!(s.max_redirects(), None);
    assert_eq!(settings(json!({ "timeout": 0 })).timeout_ms(), None);
    assert_eq!(Settings::default().timeout_ms(), None);
}
