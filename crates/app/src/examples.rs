use collection::{BodyField, HttpDetails, KeyValue, RequestFile, selected_variant};
use eframe::egui;
use engine::Response;
use serde_json::{Value, json};

use crate::response::FORMAT_LIMIT;

fn body_type(response: &Response) -> &'static str {
    let content = response.content_type.as_deref().unwrap_or_default();
    let mut types = ["json", "html", "xml"].into_iter();
    types.find(|t| content.contains(t)).unwrap_or("text")
}

pub fn build(
    name: &str,
    http: &HttpDetails,
    response: Option<&Response>,
) -> Result<Value, &'static str> {
    let request = HttpDetails {
        method: http.method.clone().or(Some("GET".into())),
        url: Some(http.url.clone().unwrap_or_default()),
        params: http.params.clone(),
        headers: http.headers.clone(),
        body: http.body.clone().and_then(BodyField::selected),
        ..Default::default()
    };
    let response = match response {
        Some(response) if response.body.len() > FORMAT_LIMIT => {
            return Err("A response with more than 2 MB cannot be an example.");
        }
        Some(response) => {
            let text = str::from_utf8(&response.body);
            let text = text.map_err(|_| "A binary response cannot be an example.")?;
            let headers = response.headers.iter();
            let headers = headers.map(|(name, value)| json!({ "name": name, "value": value }));
            json!({
                "status": response.status,
                "statusText": response.status_text,
                "headers": headers.collect::<Vec<_>>(),
                "body": { "type": body_type(response), "data": text },
            })
        }
        None => json!({
            "status": 200,
            "statusText": "OK",
            "body": { "type": "json", "data": "" },
        }),
    };
    let request = serde_json::to_value(request).expect("a request is JSON");
    Ok(json!({ "name": name, "request": request, "response": response }))
}

pub fn add(file: &mut RequestFile, example: Value) {
    let examples = file.other.entry("examples".into()).or_insert(Value::Null);
    match examples.as_array_mut() {
        Some(examples) => examples.push(example),
        None => *examples = json!([example]),
    }
}

pub fn count(file: &RequestFile) -> usize {
    let examples = file.other.get("examples").and_then(Value::as_array);
    examples.map_or(0, Vec::len)
}

fn apply(file: &mut RequestFile, example: HttpDetails) {
    let mut http = file.request();
    http.method = example.method;
    http.url = example.url;
    http.params = example.params;
    http.headers = example.headers;
    match (&mut http.body, example.body) {
        (Some(BodyField::Variants(variants)), Some(BodyField::Known(body)))
            if !variants.is_empty() =>
        {
            let index = selected_variant(variants);
            variants[index].body = body;
        }
        (old, body) => *old = body,
    }
    file.set_request(http);
}

fn readable(example: &Value) -> bool {
    let parts = ["/request", "/response", "/response/body"];
    let mut parts = parts.iter().filter_map(|part| example.pointer(part));
    example.is_object() && parts.all(|part| part.is_object() || part.is_null())
}

fn text<'a>(example: &'a Value, path: &str) -> &'a str {
    let value = example.pointer(path).and_then(Value::as_str);
    value.unwrap_or_default()
}

fn set(example: &mut Value, path: &str, value: Value) {
    let keys = path.split('/').skip(1);
    *keys.fold(example, |part, key| &mut part[key]) = value;
}

fn field(ui: &mut egui::Ui, label: &str, example: &mut Value, path: &str) {
    let mut value = text(example, path).to_string();
    ui.horizontal(|ui| {
        ui.label(label);
        let edit = egui::TextEdit::singleline(&mut value).desired_width(f32::INFINITY);
        if ui
            .add(edit)
            .accessible_name(format!("Example: {label}"))
            .changed()
        {
            set(example, path, value.into());
        }
    });
}

fn request_part(ui: &mut egui::Ui, request: &HttpDetails) {
    ui.strong("Request");
    let method = request.method.as_deref().unwrap_or("GET");
    ui.monospace(format!(
        "{method} {}",
        request.url.as_deref().unwrap_or_default()
    ));
    let enabled = |header: &&KeyValue| header.disabled != Some(true);
    for header in request.headers.iter().filter(enabled) {
        ui.monospace(format!("{}: {}", header.name, header.value));
    }
    if let Some(body) = &request.body {
        let body = serde_json::to_value(body).unwrap_or_default();
        match &body["data"] {
            Value::String(data) => ui.monospace(data),
            Value::Null => ui.monospace(format!("{body:#}")),
            data => ui.monospace(format!("{data:#}")),
        };
    }
}

fn response_part(ui: &mut egui::Ui, example: &mut Value) {
    ui.strong("Response");
    let status = example.pointer("/response/status").and_then(Value::as_u64);
    let mut status = status.unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label("Status");
        let edit = egui::DragValue::new(&mut status)
            .range(100..=599)
            .clamp_existing_to_range(false);
        if ui.add(edit).accessible_name("Example: Status").changed() {
            set(example, "/response/status", status.into());
        }
    });
    field(ui, "Status text", example, "/response/statusText");
    let headers = example.pointer_mut("/response/headers");
    if let Some(headers) = headers.and_then(Value::as_array_mut) {
        let mut remove = None;
        for (i, header) in headers.iter().enumerate() {
            let (name, value) = (text(header, "/name"), text(header, "/value"));
            ui.horizontal(|ui| {
                let button = ui.small_button("×");
                if button.accessible_name(format!("Remove {name}")).clicked() {
                    remove = Some(i);
                }
                ui.monospace(format!("{name}: {value}"));
            });
        }
        if let Some(i) = remove {
            headers.remove(i);
        }
    }
    let mut data = text(example, "/response/body/data").to_string();
    let edit = egui::TextEdit::multiline(&mut data)
        .code_editor()
        .desired_width(f32::INFINITY);
    if ui.add(edit).accessible_name("Response body").changed() {
        if text(example, "/response/body/type").is_empty() {
            set(example, "/response/body/type", "text".into());
        }
        set(example, "/response/body/data", data.into());
    }
}

enum Action {
    Use(Box<HttpDetails>),
    Duplicate(usize),
    Delete(usize),
}

fn example_row(ui: &mut egui::Ui, i: usize, example: &mut Value) -> Option<Action> {
    let mut action = None;
    let request = example.get("request").cloned().unwrap_or_default();
    let request = serde_json::from_value::<HttpDetails>(request).ok();
    ui.horizontal(|ui| {
        let ready = request.is_some();
        let button = egui::Button::new("Use in request");
        if ui.add_enabled(ready, button).clicked() {
            action = request.clone().map(|r| Action::Use(Box::new(r)));
        }
        if ui.button("Duplicate").clicked() {
            action = Some(Action::Duplicate(i));
        }
        if ui.button("Delete").clicked() {
            action = Some(Action::Delete(i));
        }
    });
    if !readable(example) {
        ui.weak("Tern cannot read this example. It stays in the file.");
        return action;
    }
    field(ui, "Name", example, "/name");
    let description = match example.pointer("/description") {
        Some(Value::Object(_)) => "/description/content",
        _ => "/description",
    };
    field(ui, "Description", example, description);
    if let Some(request) = &request {
        ui.separator();
        request_part(ui, request);
    }
    ui.separator();
    response_part(ui, example);
    action
}

pub fn window(ctx: &egui::Context, file: &mut RequestFile, open: &mut bool) -> bool {
    let mut new = false;
    let mut used = None;
    let mut emptied = false;
    egui::Window::new("Response examples")
        .collapsible(false)
        .default_pos([80.0, 80.0])
        .default_width(620.0)
        .open(open)
        .show(ctx, |ui| {
            new = ui.button("Add example").clicked();
            let examples = file.other.get_mut("examples");
            let examples = examples.and_then(Value::as_array_mut);
            let Some(examples) = examples.filter(|e| !e.is_empty()) else {
                ui.weak("No examples");
                return;
            };
            let mut action = None;
            egui::ScrollArea::vertical()
                .max_height(400.0)
                .show(ui, |ui| {
                    for (i, example) in examples.iter_mut().enumerate() {
                        let status = example.pointer("/response/status");
                        let status = status.map(|s| format!("{s} ")).unwrap_or_default();
                        let name = match text(example, "/name") {
                            "" => format!("Example {}", i + 1),
                            name => name.to_string(),
                        };
                        let title = format!("{status}{name}");
                        egui::CollapsingHeader::new(title)
                            .id_salt(i)
                            .show(ui, |ui| {
                                action = example_row(ui, i, example).or(action.take())
                            });
                    }
                });
            match action {
                Some(Action::Use(request)) => used = Some(request),
                Some(Action::Duplicate(i)) => {
                    let mut copy = examples[i].clone();
                    if copy.is_object() {
                        copy["name"] = format!("{} copy", text(&copy, "/name")).into();
                    }
                    examples.insert(i + 1, copy);
                }
                Some(Action::Delete(i)) => _ = examples.remove(i),
                None => {}
            }
            emptied = examples.is_empty();
        });
    if let Some(request) = used {
        apply(file, *request);
    }
    if emptied {
        file.other.remove("examples");
    }
    new
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    fn file(yaml: &str) -> RequestFile {
        serde_saphyr::from_str(yaml).unwrap()
    }

    fn harness(file: RequestFile) -> Harness<'static, RequestFile> {
        Harness::new_ui_state(
            |ui, file| {
                window(ui.ctx(), file, &mut true);
            },
            file,
        )
    }

    fn click(harness: &mut Harness<'static, RequestFile>, label: &str) {
        harness.get_by_label(label).click();
        harness.run();
    }

    fn append(harness: &mut Harness<'static, RequestFile>, label: &str) {
        harness.get_by_label(label).focus();
        harness.run();
        harness.get_by_label(label).type_text("9");
        harness.run();
    }

    #[test]
    fn a_response_becomes_an_example() {
        let mut http = file("http:\n  url: '{{host}}/a'\n  auth: inherit\n  body:\n    - title: a\n      body: {type: text, data: one}\n    - title: b\n      selected: true\n      body: {type: text, data: two}\n").request();
        let mut response = Response {
            status: 201,
            status_text: "Created".into(),
            url: String::new(),
            duration: Default::default(),
            size_bytes: 0,
            headers: vec![("x-a".into(), "1".into())],
            body: b"text".to_vec(),
            content_type: None,
            cookies: Vec::new(),
        };
        let example = build("e", &http, Some(&response)).unwrap();
        assert_eq!(
            example,
            json!({
                "name": "e",
                "request": {
                    "method": "GET",
                    "url": "{{host}}/a",
                    "body": {"type": "text", "data": "two"},
                },
                "response": {
                    "status": 201,
                    "statusText": "Created",
                    "headers": [{"name": "x-a", "value": "1"}],
                    "body": {"type": "text", "data": "text"},
                },
            })
        );
        for (content, kind) in [
            ("application/problem+json", "json"),
            ("text/html; charset=utf-8", "html"),
            ("text/xml", "xml"),
            ("text/css", "text"),
        ] {
            response.content_type = Some(content.into());
            assert_eq!(body_type(&response), kind);
        }
        response.body = vec![0xff];
        assert!(
            build("e", &http, Some(&response))
                .unwrap_err()
                .contains("binary")
        );
        response.body = vec![b'a'; FORMAT_LIMIT + 1];
        assert!(
            build("e", &http, Some(&response))
                .unwrap_err()
                .contains("2 MB")
        );
        http.url = None;
        let example = build("e", &http, None).unwrap();
        assert_eq!(example["request"]["url"], "");
        assert_eq!(example["response"]["status"], 200);
        let mut file = file("examples:\n");
        assert_eq!(count(&file), 0);
        add(&mut file, example.clone());
        add(&mut file, example);
        assert_eq!(count(&file), 2);
    }

    #[test]
    fn examples_can_be_changed() {
        let mut harness = harness(file(
            "http:\n  url: old\n  auth: inherit\nexamples:\n  - name: one\n    x-own: 1\n    description: {content: text, type: text/plain}\n    request:\n      method: PUT\n      url: new\n      headers: [{name: h, value: v}, {name: off, value: v, disabled: true}]\n      body: {type: json, data: sent}\n    response:\n      status: 200\n      headers: [{name: set-cookie, value: secret}]\n",
        ));
        let before = harness.state().clone();
        click(&mut harness, "200 one");
        harness.get_by_label("PUT new");
        harness.get_by_label("h: v");
        harness.get_by_label("sent");
        assert!(harness.query_by_label("off: v").is_none());
        assert_eq!(harness.state(), &before);
        click(&mut harness, "Remove set-cookie");
        for label in [
            "Example: Name",
            "Example: Description",
            "Example: Status text",
            "Response body",
        ] {
            append(&mut harness, label);
        }
        append(&mut harness, "Response body");
        harness.get_by_label("Example: Status").click();
        harness.run();
        harness
            .get_by_role(egui::accesskit::Role::SpinButton)
            .type_text("404");
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
        let example = harness.state().other["examples"][0].clone();
        assert_eq!(
            example,
            json!({
                "name": "one9",
                "x-own": 1,
                "description": {"content": "text9", "type": "text/plain"},
                "request": example["request"],
                "response": {
                    "status": 404,
                    "headers": [],
                    "statusText": "9",
                    "body": {"type": "text", "data": "99"},
                },
            })
        );
        click(&mut harness, "Use in request");
        let http = harness.state().request();
        assert_eq!(http.url.as_deref(), Some("new"));
        assert!(http.auth.is_some() && http.body.is_some());
        click(&mut harness, "Duplicate");
        harness.get_by_label("404 one9 copy");
        click(&mut harness, "Delete");
        assert_eq!(count(harness.state()), 1);
        click(&mut harness, "Delete");
        harness.get_by_label("No examples");
        assert!(!harness.state().other.contains_key("examples"));
    }

    #[test]
    fn unknown_forms_stay() {
        let mut harness = harness(file(
            "examples:\n  - text\n  - name: form\n    request:\n      url: u\n      body: {type: form-urlencoded, data: [{name: a, value: b}]}\n  - name: file\n    request: {url: u, body: {type: file}}\n  - name: bare\n    request: {url: u}\n  - name: odd\n    request: {headers: text}\n",
        ));
        let before = harness.state().clone();
        click(&mut harness, "form");
        harness.get_by_label_contains("\"value\": \"b\"");
        click(&mut harness, "form");
        click(&mut harness, "file");
        harness.get_by_label_contains("\"type\": \"file\"");
        click(&mut harness, "file");
        click(&mut harness, "bare");
        harness.get_by_label("GET u");
        click(&mut harness, "bare");
        click(&mut harness, "odd");
        assert!(harness.query_by_label("Request").is_none());
        harness.get_by_label("Response");
        click(&mut harness, "odd");
        click(&mut harness, "Example 1");
        harness.get_by_label("Tern cannot read this example. It stays in the file.");
        assert!(
            harness
                .get_by_label("Use in request")
                .accesskit_node()
                .is_disabled()
        );
        assert_eq!(harness.state(), &before);
        click(&mut harness, "Duplicate");
        assert_eq!(harness.state().other["examples"][1], "text");
    }

    #[test]
    fn a_used_example_keeps_the_other_bodies() {
        let mut file = file(
            "http:\n  body:\n    - title: a\n      body: {type: text, data: one}\n    - title: b\n      body: {type: text, data: two}\n",
        );
        let used =
            serde_json::from_value(json!({"url": "u", "body": {"type": "text", "data": "new"}}));
        apply(&mut file, used.unwrap());
        let body = serde_json::to_value(file.request().body).unwrap();
        assert_eq!(body[0]["body"]["data"], "new");
        assert_eq!(body[1]["body"]["data"], "two");
    }
}
