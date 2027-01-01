use std::time::Duration;

use eframe::egui::{self, Color32};
use egui_extras::syntax_highlighting::{CodeTheme, highlight};
use engine::{EngineError, Response};
use script::{Check, ConsoleLine, Level, Outcome};
use serde_json::Value;

use crate::history::{self, Entry};
use crate::preview::{self, Picture};
use crate::search::{Search, plain_job};

pub const FORMAT_LIMIT: usize = 2 * 1024 * 1024;
const LIVE_LIMIT: usize = 64 * 1024;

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

pub fn summary(tests: &[Check]) -> String {
    if tests.is_empty() {
        return "No tests".to_string();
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

fn tests_view(ui: &mut egui::Ui, tests: &[Check]) {
    ui.label(summary(tests));
    egui::Grid::new("response-tests")
        .striped(true)
        .show(ui, |ui| {
            for test in tests {
                outcome_label(ui, test.outcome);
                ui.monospace(&test.name);
                ui.label(&test.detail);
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
    Timeline,
    Visualize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Save,
    Example,
    OpenPage(String),
}

pub struct ResponseView {
    pub can_be_example: bool,
    pub visuals: Vec<Value>,
    picture: Option<Result<Picture, String>>,
    page: bool,
    pub result: Result<Response, EngineError>,
    pub tests: Vec<Check>,
    pretty: Option<String>,
    text: String,
    raw: String,
    pub tab: Tab,
    pub console: Vec<ConsoleLine>,
    pub script_error: Option<String>,
    search: Search,
}

impl ResponseView {
    pub fn new(tests: Vec<Check>, result: Result<Response, EngineError>) -> Self {
        let (pretty, text, raw) = match &result {
            Ok(response) => (
                pretty_json(response),
                limited_text(&response.body),
                raw_text(response),
            ),
            Err(_) => (None, String::new(), String::new()),
        };
        let response = result.as_ref().ok();
        Self {
            picture: response.and_then(preview::picture),
            page: response.is_some_and(preview::is_page),
            can_be_example: false,
            visuals: Vec::new(),
            result,
            tests,
            pretty,
            text,
            raw,
            tab: Tab::Body,
            console: Vec::new(),
            script_error: None,
            search: Search::default(),
        }
    }
}

pub fn show_live(ui: &mut egui::Ui, response: &Response) -> bool {
    let stop = ui
        .horizontal(|ui| {
            ui.colored_label(status_color(response.status), status_line(response));
            ui.button("Stop").clicked()
        })
        .inner;
    let start = response.body.len().saturating_sub(LIVE_LIMIT);
    if start > 0 {
        ui.weak("Showing the last 64 KB.");
    }
    ui.separator();
    egui::ScrollArea::both()
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            let text = String::from_utf8_lossy(&response.body[start..]);
            ui.label(plain_job(ui, &text));
        });
    stop
}

pub fn show(ui: &mut egui::Ui, view: &mut ResponseView, timeline: &[&Entry]) -> Option<Action> {
    let ResponseView {
        can_be_example,
        visuals,
        picture,
        page,
        result,
        tests,
        pretty,
        text,
        raw,
        tab,
        console,
        script_error,
        search,
    } = view;
    let response = match result {
        Ok(response) => response,
        Err(error) => {
            ui.colored_label(status_color(0), error.to_string());
            egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                if !console.is_empty() {
                    ui.separator();
                    console_view(ui, console);
                }
                if !timeline.is_empty() {
                    ui.separator();
                    history::list(ui, timeline.iter().copied(), false);
                }
            });
            return None;
        }
    };
    let large = response.body.len() > FORMAT_LIMIT;
    let mut action = None;
    ui.colored_label(status_color(response.status), status_line(response));
    if let Some(error) = script_error {
        ui.colored_label(ui.visuals().error_fg_color, error.as_str());
    }
    let find = Search::shortcut(ui);
    if find && *tab != Tab::Raw {
        *tab = Tab::Body;
    }
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(tab, Tab::Body, "Body");
        ui.selectable_value(tab, Tab::Headers, "Headers");
        ui.selectable_value(tab, Tab::Cookies, "Cookies");
        ui.selectable_value(tab, Tab::Raw, "Raw");
        ui.selectable_value(tab, Tab::Tests, "Tests");
        ui.selectable_value(tab, Tab::Console, "Console");
        ui.selectable_value(tab, Tab::Timeline, "Timeline");
        if !visuals.is_empty() {
            ui.selectable_value(tab, Tab::Visualize, "Visualize");
        }
        if ui.button("Save response").clicked() {
            action = Some(Action::Save);
        }
        if *can_be_example && ui.button("Save as example").clicked() {
            action = Some(Action::Example);
        }
        if *page && ui.button("Open in browser").clicked() {
            let content = String::from_utf8_lossy(&response.body);
            action = Some(Action::OpenPage(preview::page(&content, &response.url)));
        }
    });
    let has_text = !response.body.is_empty() && !large && picture.is_none();
    if *tab == Tab::Raw || (*tab == Tab::Body && has_text) {
        ui.horizontal(|ui| search.bar(ui, find));
    }
    ui.separator();
    let room = ui.available_size() - egui::vec2(0.0, 24.0);
    egui::ScrollArea::both()
        .auto_shrink(false)
        .show(ui, |ui| match tab {
            Tab::Body if let Some(picture) = picture => match picture {
                Ok(picture) => picture.show(ui, room),
                Err(message) => {
                    ui.colored_label(ui.visuals().error_fg_color, message.as_str());
                }
            },
            Tab::Visualize => {
                if let Some(page) = preview::visuals(ui, visuals) {
                    action = Some(Action::OpenPage(page));
                }
            }
            Tab::Body if large => {
                ui.weak("The body is larger than 2 MB. Use the Raw tab or Save response.");
            }
            Tab::Body if response.body.is_empty() => {
                ui.weak("No body");
            }
            Tab::Body => search.text(ui, 0, |ui| match pretty {
                Some(json) => {
                    let theme = CodeTheme::from_memory(ui.ctx(), ui.style());
                    highlight(ui.ctx(), ui.style(), &theme, json, "json")
                }
                None => plain_job(ui, text),
            }),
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
            Tab::Timeline if timeline.is_empty() => {
                ui.weak("No requests");
            }
            Tab::Timeline => {
                history::list(ui, timeline.iter().copied(), false);
            }
            Tab::Raw => {
                if large {
                    ui.weak("Showing the first 2 MB.");
                }
                search.text(ui, 1, |ui| plain_job(ui, raw));
            }
        });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use engine::CookieRow;

    fn response(status: u16, status_text: &str) -> Response {
        Response {
            status,
            status_text: status_text.into(),
            duration: Duration::from_millis(142),
            size_bytes: 3277,
            headers: Vec::new(),
            body: Vec::new(),
            content_type: None,
            url: String::new(),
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

    fn searchable(body: &str) -> Harness<'static, ResponseView> {
        let response = with_body(Some("application/json"), body.as_bytes());
        let view = ResponseView::new(Vec::new(), Ok(response));
        Harness::new_ui_state(
            |ui, view| {
                show(ui, view, &[]);
            },
            view,
        )
    }

    fn find(harness: &mut Harness<'static, ResponseView>, text: &str) {
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
        harness.run();
        harness.get_by_label("Find in response").type_text(text);
        harness.run();
    }

    #[test]
    fn a_response_can_be_searched() {
        let mut harness = searchable(r#"{"id":1,"ID":2,"x":"id"}"#);
        harness.state_mut().tab = Tab::Headers;
        harness.run();
        assert!(harness.query_by_label("Find in response").is_none());
        find(&mut harness, "id");
        harness.get_by_label("1 of 3");
        for (button, status) in [
            ("Next", "2 of 3"),
            ("Previous", "1 of 3"),
            ("Previous", "3 of 3"),
        ] {
            harness.get_by_label(button).click();
            harness.run();
            harness.get_by_label(status);
        }
        harness.get_by_label("Find in response").focus();
        harness.run();
        for (modifiers, status) in [
            (egui::Modifiers::NONE, "1 of 3"),
            (egui::Modifiers::SHIFT, "3 of 3"),
        ] {
            harness.key_press_modifiers(modifiers, egui::Key::Enter);
            harness.run();
            harness.get_by_label(status);
        }
        find(&mut harness, "zz");
        harness.get_by_label("No match");
        harness.key_press(egui::Key::Enter);
        harness.run();
        harness.get_by_label("No match");
    }

    #[test]
    fn the_raw_tab_has_its_own_matches() {
        let mut harness = searchable(&"1".repeat(2000));
        find(&mut harness, "1");
        harness.get_by_label("1 of 1000+");
        harness.get_by_label("Raw").click();
        harness.run();
        find(&mut harness, "x");
        harness.get_by_label("No match");
        assert_eq!(harness.state().tab, Tab::Raw);
    }

    #[test]
    fn the_search_scrolls_to_the_match() {
        let mut harness = searchable(&format!("{}needle", "line\n".repeat(500)));
        let top = |harness: &Harness<'static, ResponseView>| {
            harness.get_by_label_contains("needle").rect().top()
        };
        let before = top(&harness);
        find(&mut harness, "needle");
        harness.get_by_label("1 of 1");
        assert!(top(&harness) < before - 1000.0);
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
            |ui, (view, saved): &mut (ResponseView, bool)| {
                *saved |= show(ui, view, &[]) == Some(Action::Save);
            },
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

    fn result(name: &str, outcome: Outcome) -> Check {
        Check {
            name: name.into(),
            detail: "Actual: 404".into(),
            outcome,
        }
    }

    #[test]
    fn summary_counts_outcomes() {
        assert_eq!(summary(&[]), "No tests");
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
            result("res.status eq 200", Outcome::Passed),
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
        harness.get_by_label("No tests");
    }

    #[test]
    fn error_is_shown_without_tabs() {
        let harness = harness(ResponseView::new(Vec::new(), Err(EngineError::Timeout)));
        harness.get_by_label("The request timed out.");
        assert!(harness.query_by_label("Save response").is_none());
    }

    fn encoded(format: image::ImageFormat, width: u32, height: u32) -> Vec<u8> {
        let image = match format {
            image::ImageFormat::Jpeg => image::DynamicImage::new_rgb8(width, height),
            _ => image::DynamicImage::new_rgba8(width, height),
        };
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn an_image_shows_in_the_body() {
        use image::ImageFormat::{Gif, Ico, Jpeg, Png, WebP};
        for format in [Gif, Ico, Jpeg, Png, WebP] {
            let response = with_body(None, &encoded(format, 30, 20));
            let harness = harness(ResponseView::new(Vec::new(), Ok(response)));
            harness.get_by_label("30 × 20 pixels");
            let size = harness.get_by_label("Response image").rect().size();
            assert_eq!(size, egui::vec2(30.0, 20.0));
            assert!(harness.query_by_label("Find in response").is_none());
        }
        let response = with_body(Some("image/png"), &encoded(Png, 5000, 100));
        let harness = harness(ResponseView::new(Vec::new(), Ok(response)));
        harness.get_by_label("5000 × 100 pixels");
        assert!(harness.get_by_label("Response image").rect().width() <= 800.0);
        let mut broken = encoded(Png, 30, 20);
        broken.truncate(40);
        for (body, content, message) in [
            (broken, "image/png", "The image cannot be shown"),
            (
                encoded(Png, 16385, 1),
                "image/png",
                "The image cannot be shown",
            ),
            (b"BM is text".to_vec(), "image/bmp", "BM is text"),
            (b"GIF89a is text".to_vec(), "text/plain", "GIF89a is text"),
        ] {
            let response = with_body(Some(content), &body);
            let harness = self::harness(ResponseView::new(Vec::new(), Ok(response)));
            harness.get_by_label_contains(message);
        }
    }

    #[test]
    fn a_page_is_found_by_type_or_start() {
        for (content, body, expected) in [
            (Some("text/html; charset=utf-8"), "x", true),
            (Some("image/svg+xml"), "<svg/>", true),
            (Some("text/plain"), "<html>", false),
            (None, "\n<!DOCTYPE html><p>", true),
            (None, "<html>", true),
            (None, "text", false),
        ] {
            let response = with_body(content, body.as_bytes());
            assert_eq!(preview::is_page(&response), expected, "{content:?} {body}");
        }
    }

    #[test]
    fn visualizations_show_in_the_response() {
        let rows: Vec<_> = (0..501)
            .map(|i| serde_json::json!({"id": i, "a": {"b": "deep"}}))
            .collect();
        let mut view = ResponseView::new(Vec::new(), Ok(response(200, "OK")));
        view.visuals = vec![
            serde_json::json!({"type": "table", "data": {"name": "Orders", "provider": "ag-grid", "props": {
                "rowData": rows,
                "columnDefinitions": [{"field": "id", "headerName": "Number"}, {"field": "a.b"}, {"id": "none", "header": "Empty"}],
            }}}),
            serde_json::json!({"type": "table", "data": {"provider": "react-table"}}),
            serde_json::json!({"type": "table", "data": {"props": {"rowData": [{"x": "short"}], "columnDefinitions": [{"accessorKey": "x"}]}}}),
            serde_json::json!({"type": "html", "data": {"content": "<b>1</b>"}}),
        ];
        let mut harness = Harness::builder()
            .with_size([800.0, 16000.0])
            .build_ui_state(
                |ui, (view, page): &mut (ResponseView, Option<Action>)| {
                    *page = show(ui, view, &[]).or(page.take());
                },
                (view, None),
            );
        harness.get_by_label("Visualize").click();
        harness.run();
        for label in ["Orders", "Number", "a.b", "Empty", "499", "x", "short"] {
            harness.get_by_label(label);
        }
        assert_eq!(harness.get_all_by_label("deep").count(), 500);
        assert!(harness.query_by_label("500").is_none());
        harness.get_by_label("Showing the first 500 of 501 rows.");
        harness.get_by_label("The table needs the lists rowData and columnDefinitions.");
        harness.get_by_label("Open page in browser").click();
        harness.run();
        let page = preview::page("<b>1</b>", "");
        assert_eq!(harness.state().1, Some(Action::OpenPage(page)));
    }
}
