use std::time::Duration;

use eframe::egui::{self, Color32};
use egui_extras::syntax_highlighting::{CodeTheme, code_view_ui};
use engine::{AssertionResult, EngineError, Outcome, Response};
use script::{ConsoleLine, Level};

pub const FORMAT_LIMIT: usize = 2 * 1024 * 1024;

pub fn format_size(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

pub fn format_duration(duration: Duration) -> String {
    match duration.as_millis() {
        0..1000 => format!("{} ms", duration.as_millis()),
        _ => format!("{:.2} s", duration.as_secs_f64()),
    }
}

pub fn status_line(response: &Response) -> String {
    format!(
        "{} {} · {} · {}",
        response.status,
        response.status_text,
        format_duration(response.duration),
        format_size(response.size_bytes)
    )
    .replace("  ·", " ·")
}

pub fn status_color(status: u16) -> Color32 {
    match status {
        200..300 => Color32::from_rgb(0x2e, 0xa0, 0x43),
        300..500 => Color32::from_rgb(0xd9, 0x82, 0x1e),
        _ => Color32::from_rgb(0xd0, 0x3b, 0x3b),
    }
}

pub fn pretty_json(response: &Response) -> Option<String> {
    if response.body.len() > FORMAT_LIMIT {
        return None;
    }
    let declared = response
        .content_type
        .as_deref()
        .is_some_and(|c| c.contains("json"));
    let first = response.body.iter().find(|b| !b.is_ascii_whitespace());
    if !declared && !matches!(first, Some(b'{' | b'[')) {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(&response.body).ok()?;
    serde_json::to_string_pretty(&value).ok()
}

fn limited_text(body: &[u8]) -> String {
    String::from_utf8_lossy(&body[..body.len().min(FORMAT_LIMIT)]).into_owned()
}

pub fn raw_text(response: &Response) -> String {
    let mut raw = format!("HTTP {} {}\n", response.status, response.status_text);
    for (name, value) in &response.headers {
        raw.push_str(&format!("{name}: {value}\n"));
    }
    raw.push('\n');
    raw.push_str(&limited_text(&response.body));
    raw
}

pub fn file_name(response: &Response) -> &'static str {
    if pretty_json(response).is_some() {
        "response.json"
    } else {
        "response.txt"
    }
}

pub fn summary(tests: &[AssertionResult]) -> String {
    if tests.is_empty() {
        return "No assertions".to_string();
    }
    let count = |outcome| tests.iter().filter(|t| t.outcome == outcome).count();
    let mut text = format!(
        "{} passed, {} failed",
        count(Outcome::Passed),
        count(Outcome::Failed)
    );
    let unsupported = count(Outcome::Unsupported);
    if unsupported > 0 {
        text.push_str(&format!(", {unsupported} not supported"));
    }
    text
}

fn outcome_label(ui: &mut egui::Ui, outcome: Outcome) {
    let (text, color) = match outcome {
        Outcome::Passed => ("Passed", status_color(200)),
        Outcome::Failed => ("Failed", status_color(500)),
        Outcome::Unsupported => ("Not supported", ui.visuals().weak_text_color()),
    };
    ui.colored_label(color, text);
}

fn console_view(ui: &mut egui::Ui, console: &[ConsoleLine]) {
    if console.is_empty() {
        ui.weak("No console output");
    }
    for line in console {
        let color = match line.level {
            Level::Log => ui.visuals().text_color(),
            Level::Warn => ui.visuals().warn_fg_color,
            Level::Error => ui.visuals().error_fg_color,
        };
        ui.add(
            egui::Label::new(egui::RichText::new(&line.text).monospace().color(color))
                .selectable(true),
        );
    }
}

fn tests_view(ui: &mut egui::Ui, tests: &[AssertionResult]) {
    ui.label(summary(tests));
    egui::Grid::new("response-tests")
        .striped(true)
        .show(ui, |ui| {
            for test in tests {
                outcome_label(ui, test.outcome);
                ui.monospace(format!(
                    "{} {} {}",
                    test.expression, test.operator, test.expected
                ));
                ui.label(format!("Actual: {}", test.actual));
                ui.end_row();
            }
        });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Body,
    Headers,
    Cookies,
    Raw,
    Tests,
    Console,
}

pub struct ResponseView {
    pub result: Result<Response, EngineError>,
    pub tests: Vec<AssertionResult>,
    pretty: Option<String>,
    text: String,
    raw: String,
    pub tab: Tab,
    pub console: Vec<ConsoleLine>,
    pub script_error: Option<String>,
}

impl ResponseView {
    pub fn new(tests: Vec<AssertionResult>, result: Result<Response, EngineError>) -> Self {
        let (pretty, text, raw) = match &result {
            Ok(response) => (
                pretty_json(response),
                limited_text(&response.body),
                raw_text(response),
            ),
            Err(_) => (None, String::new(), String::new()),
        };
        Self {
            result,
            tests,
            pretty,
            text,
            raw,
            tab: Tab::Body,
            console: Vec::new(),
            script_error: None,
        }
    }
}

pub fn show(ui: &mut egui::Ui, view: &mut ResponseView) -> bool {
    let ResponseView {
        result,
        tests,
        pretty,
        text,
        raw,
        tab,
        console,
        script_error,
    } = view;
    let response = match result {
        Ok(response) => response,
        Err(error) => {
            ui.colored_label(status_color(0), error.to_string());
            if !console.is_empty() {
                ui.separator();
                console_view(ui, console);
            }
            return false;
        }
    };
    let large = response.body.len() > FORMAT_LIMIT;
    let mut save_clicked = false;
    ui.colored_label(status_color(response.status), status_line(response));
    if let Some(error) = script_error {
        ui.colored_label(ui.visuals().error_fg_color, error.as_str());
    }
    ui.horizontal(|ui| {
        ui.selectable_value(tab, Tab::Body, "Body");
        ui.selectable_value(tab, Tab::Headers, "Headers");
        ui.selectable_value(tab, Tab::Cookies, "Cookies");
        ui.selectable_value(tab, Tab::Raw, "Raw");
        ui.selectable_value(tab, Tab::Tests, "Tests");
        ui.selectable_value(tab, Tab::Console, "Console");
        save_clicked = ui.button("Save response").clicked();
    });
    ui.separator();
    egui::ScrollArea::both()
        .auto_shrink(false)
        .show(ui, |ui| match tab {
            Tab::Body if large => {
                ui.weak("The body is larger than 2 MB. Use the Raw tab or Save response.");
            }
            Tab::Body if response.body.is_empty() => {
                ui.weak("No body");
            }
            Tab::Body => match pretty {
                Some(json) => {
                    let theme = CodeTheme::from_memory(ui.ctx(), ui.style());
                    code_view_ui(ui, &theme, json, "json");
                }
                None => {
                    ui.add(
                        egui::Label::new(egui::RichText::new(text.as_str()).monospace())
                            .selectable(true),
                    );
                }
            },
            Tab::Headers => {
                egui::Grid::new("response-headers")
                    .striped(true)
                    .show(ui, |ui| {
                        for (name, value) in &response.headers {
                            ui.strong(name);
                            ui.label(value);
                            ui.end_row();
                        }
                    });
            }
            Tab::Cookies if response.cookies.is_empty() => {
                ui.weak("No cookies");
            }
            Tab::Cookies => {
                egui::Grid::new("response-cookies")
                    .striped(true)
                    .show(ui, |ui| {
                        for title in [
                            "Name", "Value", "Domain", "Path", "Expires", "Secure", "HttpOnly",
                        ] {
                            ui.strong(title);
                        }
                        ui.end_row();
                        for c in &response.cookies {
                            ui.label(&c.name);
                            ui.label(&c.value);
                            ui.label(&c.domain);
                            ui.label(&c.path);
                            ui.label(&c.expires);
                            ui.label(if c.secure { "Yes" } else { "No" });
                            ui.label(if c.http_only { "Yes" } else { "No" });
                            ui.end_row();
                        }
                    });
            }
            Tab::Tests => tests_view(ui, tests),
            Tab::Console => console_view(ui, console),
            Tab::Raw => {
                if large {
                    ui.weak("Showing the first 2 MB.");
                }
                ui.add(
                    egui::Label::new(egui::RichText::new(raw.as_str()).monospace())
                        .selectable(true),
                );
            }
        });
    save_clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use engine::{CookieRow, Outcome};

    fn response(status: u16, status_text: &str) -> Response {
        Response {
            status,
            status_text: status_text.into(),
            duration: Duration::from_millis(142),
            size_bytes: 3277,
            headers: Vec::new(),
            body: Vec::new(),
            content_type: None,
            cookies: Vec::new(),
        }
    }

    fn with_body(content_type: Option<&str>, body: &[u8]) -> Response {
        let mut r = response(200, "OK");
        r.content_type = content_type.map(String::from);
        r.body = body.to_vec();
        r.size_bytes = body.len();
        r
    }

    fn line(level: Level, text: &str) -> ConsoleLine {
        ConsoleLine {
            level,
            text: text.into(),
        }
    }

    #[test]
    fn console_tab_and_script_error() {
        let mut view = ResponseView::new(Vec::new(), Ok(response(200, "OK")));
        view.script_error = Some("Script error (request, after-response): stop".into());
        let mut harness = harness(view);
        harness.get_by_label("Script error (request, after-response): stop");
        harness.get_by_label("Console").click();
        harness.run();
        harness.get_by_label("No console output");
        harness.state_mut().0.console = vec![
            line(Level::Log, "log line"),
            line(Level::Warn, "warn line"),
            line(Level::Error, "error line"),
        ];
        harness.run();
        harness.get_by_label("log line");
        harness.get_by_label("warn line");
        harness.get_by_label("error line");
    }

    #[test]
    fn console_shows_under_an_error() {
        let mut view = ResponseView::new(Vec::new(), Err(EngineError::Script("bad".into())));
        view.console = vec![line(Level::Log, "before the error")];
        let harness = harness(view);
        harness.get_by_label("bad");
        harness.get_by_label("before the error");
    }

    fn harness(view: ResponseView) -> Harness<'static, (ResponseView, bool)> {
        Harness::new_ui_state(
            |ui, (view, saved): &mut (ResponseView, bool)| *saved |= show(ui, view),
            (view, false),
        )
    }

    fn select(harness: &mut Harness<'static, (ResponseView, bool)>, tab: &str) {
        harness.get_by_label(tab).click();
        harness.run();
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(3277), "3.2 KB");
        assert_eq!(format_size(5 * 1_048_576), "5.0 MB");
    }

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration(Duration::from_millis(142)), "142 ms");
        assert_eq!(format_duration(Duration::from_millis(1240)), "1.24 s");
    }

    #[test]
    fn status_line_has_status_time_and_size() {
        assert_eq!(
            status_line(&response(200, "OK")),
            "200 OK · 142 ms · 3.2 KB"
        );
        assert_eq!(status_line(&response(599, "")), "599 · 142 ms · 3.2 KB");
    }

    #[test]
    fn status_colors() {
        assert_eq!(status_color(204), status_color(200));
        assert_eq!(status_color(301), status_color(404));
        assert_ne!(status_color(200), status_color(404));
        assert_eq!(status_color(500), status_color(0));
        assert_ne!(status_color(404), status_color(500));
    }

    #[test]
    fn pretty_json_keeps_key_order() {
        let r = with_body(Some("application/json"), br#"{"b":1,"a":[true]}"#);
        assert_eq!(
            pretty_json(&r).unwrap(),
            "{\n  \"b\": 1,\n  \"a\": [\n    true\n  ]\n}"
        );
    }

    #[test]
    fn pretty_json_detects_body_without_content_type() {
        assert!(pretty_json(&with_body(None, b"  [1]")).is_some());
        assert!(pretty_json(&with_body(Some("text/plain"), b"{}")).is_some());
        assert!(pretty_json(&with_body(None, b"hello")).is_none());
        assert!(pretty_json(&with_body(None, b"")).is_none());
        assert!(pretty_json(&with_body(Some("application/json"), b"{bad")).is_none());
        let big = vec![b' '; FORMAT_LIMIT + 1];
        assert!(pretty_json(&with_body(Some("application/json"), &big)).is_none());
    }

    #[test]
    fn raw_text_has_status_headers_and_body() {
        let mut r = with_body(None, b"hi");
        r.headers = vec![("a".into(), "1".into()), ("b".into(), "2".into())];
        assert_eq!(raw_text(&r), "HTTP 200 OK\na: 1\nb: 2\n\nhi");
    }

    #[test]
    fn file_name_follows_body() {
        assert_eq!(file_name(&with_body(None, b"{}")), "response.json");
        assert_eq!(file_name(&with_body(None, b"hi")), "response.txt");
    }

    #[test]
    fn body_tab_shows_pretty_json() {
        let harness = harness(ResponseView::new(
            Vec::new(),
            Ok(with_body(Some("application/json"), br#"{"id":7}"#)),
        ));
        harness.get_by_label("200 OK · 142 ms · 8 B");
        harness.get_by_label("{\n  \"id\": 7\n}");
    }

    #[test]
    fn body_tab_shows_text_and_empty_body() {
        harness(ResponseView::new(
            Vec::new(),
            Ok(with_body(None, b"plain text")),
        ))
        .get_by_label("plain text");
        harness(ResponseView::new(Vec::new(), Ok(with_body(None, b"")))).get_by_label("No body");
    }

    #[test]
    fn large_body_is_not_formatted() {
        let big = vec![b'x'; FORMAT_LIMIT + 1];
        let mut harness = harness(ResponseView::new(Vec::new(), Ok(with_body(None, &big))));
        harness.get_by_label_contains("larger than 2 MB");
        select(&mut harness, "Raw");
        harness.get_by_label("Showing the first 2 MB.");
    }

    #[test]
    fn headers_tab_lists_headers() {
        let mut r = with_body(None, b"");
        r.headers = vec![("x-trace".into(), "abc".into())];
        let mut harness = harness(ResponseView::new(Vec::new(), Ok(r)));
        select(&mut harness, "Headers");
        assert_eq!(harness.state().0.tab, Tab::Headers);
        harness.get_by_label("x-trace");
        harness.get_by_label("abc");
    }

    #[test]
    fn cookies_tab_lists_cookies() {
        let mut r = with_body(None, b"");
        r.cookies = vec![CookieRow {
            name: "session".into(),
            value: "abc".into(),
            domain: "example.com".into(),
            path: "/".into(),
            expires: "Session".into(),
            secure: true,
            http_only: false,
        }];
        let mut harness = harness(ResponseView::new(Vec::new(), Ok(r)));
        select(&mut harness, "Cookies");
        for label in ["HttpOnly", "session", "abc", "example.com", "Yes", "No"] {
            harness.get_by_label(label);
        }
    }

    #[test]
    fn cookies_tab_without_cookies() {
        let mut harness = harness(ResponseView::new(Vec::new(), Ok(with_body(None, b""))));
        select(&mut harness, "Cookies");
        harness.get_by_label("No cookies");
    }

    #[test]
    fn raw_tab_shows_raw_response() {
        let mut harness = harness(ResponseView::new(Vec::new(), Ok(with_body(None, b"hi"))));
        select(&mut harness, "Raw");
        harness.get_by_label("HTTP 200 OK\n\nhi");
        assert!(harness.query_by_label("Showing the first 2 MB.").is_none());
    }

    #[test]
    fn save_button_reports_click() {
        let mut harness = harness(ResponseView::new(Vec::new(), Ok(with_body(None, b"hi"))));
        harness.get_by_label("Save response").click();
        harness.run();
        assert!(harness.state().1);
    }

    fn result(expression: &str, outcome: Outcome) -> AssertionResult {
        AssertionResult {
            expression: expression.into(),
            operator: "eq".into(),
            expected: "200".into(),
            actual: "404".into(),
            outcome,
        }
    }

    #[test]
    fn summary_counts_outcomes() {
        assert_eq!(summary(&[]), "No assertions");
        assert_eq!(
            summary(&[result("a", Outcome::Passed), result("b", Outcome::Failed)]),
            "1 passed, 1 failed"
        );
        assert_eq!(
            summary(&[result("a", Outcome::Unsupported)]),
            "0 passed, 0 failed, 1 not supported"
        );
    }

    #[test]
    fn tests_tab_lists_results() {
        let tests = vec![
            result("res.status", Outcome::Passed),
            result("res.body.id", Outcome::Failed),
            result("res.time", Outcome::Unsupported),
        ];
        let mut harness = harness(ResponseView::new(tests, Ok(with_body(None, b""))));
        select(&mut harness, "Tests");
        for label in [
            "1 passed, 1 failed, 1 not supported",
            "Passed",
            "Failed",
            "Not supported",
            "res.status eq 200",
            "Actual: 404",
        ] {
            harness.get_all_by_label(label).next().unwrap();
        }
        let mut harness = self::harness(ResponseView::new(Vec::new(), Ok(with_body(None, b""))));
        select(&mut harness, "Tests");
        harness.get_by_label("No assertions");
    }

    #[test]
    fn error_is_shown_without_tabs() {
        let harness = harness(ResponseView::new(Vec::new(), Err(EngineError::Timeout)));
        harness.get_by_label("The request timed out.");
        assert!(harness.query_by_label("Save response").is_none());
    }
}
