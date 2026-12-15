use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use collection::{AuthField, AuthSource, Collection, HttpDetails, RequestFile, load_collection};
use eframe::egui;
use engine::{EngineError, Options, Response, Variables};

use crate::response::{self, ResponseView};
use crate::{editor, tree};

type SendResult = Result<Response, EngineError>;

#[derive(Default)]
pub struct App {
    collection: Option<Collection>,
    selected: Option<PathBuf>,
    error: Option<String>,
    in_flight: Option<Receiver<SendResult>>,
    response: Option<ResponseView>,
    edit: Option<RequestFile>,
    tab: editor::Tab,
    pending: Option<PathBuf>,
    naming: Option<Naming>,
    environment: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Clicked {
    pub open: bool,
    pub save_response: bool,
    pub new_collection: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewKind {
    Collection,
    Folder,
    Request,
}

pub struct Naming {
    kind: NewKind,
    name: String,
}

impl App {
    pub fn open(&mut self, dir: &Path) {
        match load_collection(dir) {
            Ok(collection) => {
                self.environment = self
                    .environment
                    .take()
                    .filter(|name| collection.environment(name).is_some());
                self.collection = Some(collection);
                self.selected = None;
                self.edit = None;
                self.pending = None;
                self.response = None;
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn variables(&self) -> Variables {
        match (&self.collection, &self.selected, &self.edit) {
            (Some(collection), Some(path), Some(edit)) => {
                let environment = self
                    .environment
                    .as_deref()
                    .and_then(|name| collection.environment(name));
                collection.variables(path, environment, edit)
            }
            _ => Variables::new(),
        }
    }

    fn poll(&mut self) {
        let Some(receiver) = &self.in_flight else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Err(EngineError::Request("The request stopped.".into()))
            }
        };
        self.response = Some(ResponseView::new(result));
        self.in_flight = None;
    }

    pub fn save_response(&mut self, path: &Path) {
        if let Some(ResponseView {
            result: Ok(response),
            ..
        }) = &self.response
            && let Err(e) = fs::write(path, &response.body)
        {
            self.error = Some(format!("Could not save {}: {e}", path.display()));
        }
    }

    fn suggested_file_name(&self) -> &'static str {
        match &self.response {
            Some(ResponseView {
                result: Ok(response),
                ..
            }) => response::file_name(response),
            _ => "response.txt",
        }
    }

    pub fn select(&mut self, path: PathBuf) {
        self.edit = self
            .collection
            .as_ref()
            .and_then(|c| c.find(&path))
            .cloned();
        self.selected = Some(path);
        self.response = None;
        self.pending = None;
    }

    pub fn dirty(&self) -> bool {
        match (&self.selected, &self.edit, &self.collection) {
            (Some(path), Some(edit), Some(collection)) => collection.find(path) != Some(edit),
            _ => false,
        }
    }

    pub fn save(&mut self) -> bool {
        let (Some(path), Some(edit), Some(collection)) =
            (&self.selected, &self.edit, &mut self.collection)
        else {
            return false;
        };
        match collection::save_request(path, edit) {
            Ok(()) => {
                if let Some(file) = collection.find_mut(path) {
                    *file = edit.clone();
                }
                self.error = None;
                true
            }
            Err(e) => {
                self.error = Some(e.to_string());
                false
            }
        }
    }

    fn unsaved_dialog(&mut self, ctx: &egui::Context) {
        let Some(next) = self.pending.clone() else {
            return;
        };
        let choice = egui::Modal::new(egui::Id::unique("unsaved"))
            .show(ctx, |ui| {
                ui.label("This request has unsaved changes.");
                ui.horizontal(|ui| {
                    if ui.button("Save changes").clicked() {
                        Some(UnsavedChoice::Save)
                    } else if ui.button("Discard").clicked() {
                        Some(UnsavedChoice::Discard)
                    } else if ui.button("Cancel").clicked() {
                        Some(UnsavedChoice::Cancel)
                    } else {
                        None
                    }
                })
                .inner
            })
            .inner;
        match choice {
            Some(UnsavedChoice::Save) if self.save() => self.select(next),
            Some(UnsavedChoice::Discard) => self.select(next),
            Some(_) => self.pending = None,
            None => {}
        }
    }

    fn create(&mut self, kind: NewKind, name: &str) {
        let Some(root) = self.collection.as_ref().map(|c| c.root.clone()) else {
            return;
        };
        let folder = self
            .selected
            .as_ref()
            .and_then(|p| p.parent())
            .map_or_else(|| root.clone(), Path::to_path_buf);
        let result = match kind {
            NewKind::Folder => collection::create_folder(&folder, name),
            _ => collection::create_request(&folder, name),
        };
        match result {
            Ok(path) => {
                let previous = self.selected.clone();
                self.open(&root);
                if kind == NewKind::Request {
                    self.select(path);
                } else if let Some(previous) = previous {
                    self.select(previous);
                }
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn create_collection_in(&mut self, parent: &Path, name: &str) {
        match collection::create_collection(parent, name) {
            Ok(root) => self.open(&root),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn naming_dialog(&mut self, ctx: &egui::Context) -> Option<String> {
        let naming = self.naming.as_mut()?;
        let title = match naming.kind {
            NewKind::Collection => "Name of the new collection",
            NewKind::Folder => "Name of the new folder",
            NewKind::Request => "Name of the new request",
        };
        let (create, cancel) = egui::Modal::new(egui::Id::unique("naming"))
            .show(ctx, |ui| {
                ui.label(title);
                ui.add(egui::TextEdit::singleline(&mut naming.name).hint_text("Name"))
                    .accessible_name("Name");
                ui.horizontal(|ui| {
                    let ready = !naming.name.trim().is_empty();
                    let create = ui.add_enabled(ready, egui::Button::new("Create")).clicked();
                    (create, ui.button("Cancel").clicked())
                })
                .inner
            })
            .inner;
        if cancel {
            self.naming = None;
        }
        if !create {
            return None;
        }
        let Naming { kind, name } = self.naming.take()?;
        let name = name.trim().to_string();
        match kind {
            NewKind::Collection => return Some(name),
            kind => self.create(kind, &name),
        }
        None
    }

    pub fn show(&mut self, ui: &mut egui::Ui) -> Clicked {
        self.poll();
        let mut clicked = Clicked::default();
        let dirty = self.dirty();
        let save_key = ui.input_mut(|i| {
            i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::S,
            ))
        });
        let send_key = ui.input_mut(|i| {
            i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Enter,
            ))
        });
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                clicked.open = ui.button("Open collection").clicked();
                let mut new = None;
                if ui.button("New collection").clicked() {
                    new = Some(NewKind::Collection);
                }
                let can_add = self.collection.is_some() && !dirty;
                for (kind, label) in [
                    (NewKind::Folder, "New folder"),
                    (NewKind::Request, "New request"),
                ] {
                    if ui
                        .add_enabled(can_add, egui::Button::new(label))
                        .on_disabled_hover_text("Open a collection and save your changes first.")
                        .clicked()
                    {
                        new = Some(kind);
                    }
                }
                if let Some(kind) = new {
                    self.naming = Some(Naming {
                        kind,
                        name: String::new(),
                    });
                }
                if let Some(collection) = &self.collection {
                    environment_selector(ui, collection, &mut self.environment);
                }
            });
        });
        let variables = self.variables();
        let mut tree_click = None;
        egui::Panel::left("tree").show(ui, |ui| match &self.collection {
            None => {
                ui.weak("No collection open");
            }
            Some(collection) => {
                ui.heading(collection.name());
                egui::ScrollArea::vertical().show(ui, |ui| {
                    tree_click = tree::show(ui, &collection.items, self.selected.as_deref(), dirty);
                    if !collection.errors.is_empty() {
                        ui.separator();
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            format!("{} files could not load", collection.errors.len()),
                        );
                        for error in &collection.errors {
                            ui.small(error.to_string());
                        }
                    }
                });
            }
        });
        if let Some(path) = tree_click
            && self.selected.as_ref() != Some(&path)
        {
            if dirty {
                self.pending = Some(path);
            } else {
                self.select(path);
            }
        }
        if self.edit.is_some() && (self.response.is_some() || self.in_flight.is_some()) {
            egui::Panel::bottom("response")
                .resizable(true)
                .default_size(320.0)
                .show(ui, |ui| {
                    if let Some(view) = &mut self.response {
                        clicked.save_response = response::show(ui, view);
                    } else {
                        ui.spinner();
                    }
                });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            let (Some(edit), Some(collection), Some(path)) = (
                &mut self.edit,
                self.collection.as_ref(),
                self.selected.as_deref(),
            ) else {
                ui.weak("Select a request");
                return;
            };
            let resolve = |http: &HttpDetails| collection.auth(path, http.auth.as_ref());
            if let Some(kind) = unsupported_kind(edit) {
                ui.weak(format!(
                    "{kind} requests are not supported in version 1.0. Tern shows them in the tree only."
                ));
                return;
            }
            let original = edit.http.clone().unwrap_or_default();
            let mut http = original.clone();
            let (auth, source) = resolve(&http);
            let blocked = source != AuthSource::Request
                && matches!(
                    auth,
                    Some(AuthField::Unsupported(_) | AuthField::Keyword(_))
                );
            let inherited = match source {
                AuthSource::Request => String::new(),
                _ => editor::inherited_label(auth.as_ref(), &source),
            };
            let mut sent = http.clone();
            sent.auth = auth;
            let busy = self.in_flight.is_some() || blocked;
            let (send_clicked, save_clicked) = ui
                .horizontal(|ui| {
                    editor::request_line(ui, &mut http);
                    let send = ui
                        .add_enabled(!busy, egui::Button::new("Send"))
                        .on_hover_text("Command+Enter")
                        .clicked();
                    let save = ui
                        .add_enabled(dirty, egui::Button::new("Save"))
                        .on_hover_text("Command+S")
                        .clicked();
                    if busy {
                        ui.spinner();
                    }
                    (send, save)
                })
                .inner;
            if let (true, Some(auth)) = (blocked, &sent.auth) {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!(
                        "The inherited auth type {} is not supported. Tern does not send this request.",
                        editor::auth_name(auth)
                    ),
                );
            }
            let missing = engine::missing_variables(&sent, &variables);
            if !missing.is_empty() {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!(
                        "Missing variables: {}. Tern sends them as {{{{name}}}}.",
                        missing.join(", ")
                    ),
                );
            }
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| {
                editor::show(ui, &mut http, &mut self.tab, &inherited);
            });
            if http != original {
                edit.http = Some(http.clone());
            }
            if send_clicked || (send_key && !busy) {
                let mut sent = http.clone();
                sent.auth = resolve(&http).0;
                let options = Options {
                    variables,
                    ..Options::default()
                };
                self.in_flight = Some(spawn_send(
                    sent,
                    collection.root.clone(),
                    options,
                    ui.ctx().clone(),
                ));
                self.response = None;
            }
            if save_clicked || (save_key && dirty) {
                self.save();
            }
        });
        self.unsaved_dialog(ui.ctx());
        clicked.new_collection = self.naming_dialog(ui.ctx());
        clicked
    }
}

fn spawn_send(
    http: HttpDetails,
    base_dir: PathBuf,
    options: Options,
    ctx: egui::Context,
) -> Receiver<SendResult> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(engine::send(&http, &base_dir, &options));
        ctx.request_repaint();
    });
    receiver
}

fn environment_selector(ui: &mut egui::Ui, collection: &Collection, selected: &mut Option<String>) {
    egui::ComboBox::from_id_salt("environment")
        .selected_text(selected.as_deref().unwrap_or("No environment"))
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, None, "No environment");
            for environment in &collection.environments {
                ui.selectable_value(selected, Some(environment.name.clone()), &environment.name);
            }
        })
        .response
        .accessible_name("Environment");
}

fn unsupported_kind(file: &RequestFile) -> Option<&str> {
    let kind = file.info.as_ref()?.other.get("type")?.as_str()?;
    match kind {
        "http" => None,
        "graphql" => Some("GraphQL"),
        "grpc" => Some("gRPC"),
        "websocket" => Some("WebSocket"),
        other => Some(other),
    }
}

#[derive(Debug, Clone, Copy)]
enum UnsavedChoice {
    Save,
    Discard,
    Cancel,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let clicked = self.show(ui);
        if clicked.open
            && let Some(dir) = rfd::FileDialog::new().pick_folder()
        {
            self.open(&dir);
        }
        if let Some(name) = &clicked.new_collection
            && let Some(parent) = rfd::FileDialog::new().pick_folder()
        {
            self.create_collection_in(&parent, name);
        }
        if clicked.save_response
            && let Some(path) = rfd::FileDialog::new()
                .set_file_name(self.suggested_file_name())
                .save_file()
        {
            self.save_response(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use httpmock::prelude::*;
    use std::time::Duration;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/collections")
            .join(name)
    }

    fn record(clicked: &mut Clicked, now: Clicked) {
        clicked.open |= now.open;
        clicked.save_response |= now.save_response;
        if now.new_collection.is_some() {
            clicked.new_collection = now.new_collection;
        }
    }

    fn harness(app: App) -> Harness<'static, (App, Clicked)> {
        Harness::new_ui_state(
            |ui, (app, clicked): &mut (App, Clicked)| record(clicked, app.show(ui)),
            (app, Clicked::default()),
        )
    }

    fn opened(dir: &Path) -> App {
        let mut app = App::default();
        app.open(dir);
        app
    }

    fn with_request(url: &str) -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        fs::write(
            dir.path().join("ping.yml"),
            format!("info:\n  name: ping\n  seq: 1\nhttp:\n  method: GET\n  url: {url}\n"),
        )
        .unwrap();
        fs::write(
            dir.path().join("pong.yml"),
            "info:\n  name: pong\n  seq: 2\nhttp:\n  url: http://pong\n",
        )
        .unwrap();
        let mut app = opened(dir.path());
        app.select(dir.path().join("ping.yml"));
        (dir, app)
    }

    fn wait_for_response(harness: &mut Harness<'static, (App, Clicked)>) {
        for _ in 0..200 {
            harness.step();
            if harness.state().0.response.is_some() {
                harness.run();
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("no response");
    }

    #[test]
    fn empty_state_shows_hints() {
        let harness = harness(App::default());
        harness.get_by_label("Open collection");
        harness.get_by_label("No collection open");
        harness.get_by_label("Select a request");
    }

    #[test]
    fn open_button_reports_click() {
        let mut harness = harness(App::default());
        harness.get_by_label("Open collection").click();
        harness.run();
        assert!(harness.state().1.open);
    }

    #[test]
    fn shows_collection_tree() {
        let harness = harness(opened(&fixture("sample")));
        for label in [
            "Sample API",
            "root",
            "Auth",
            "register",
            "login",
            "admin",
            "stats",
            "health",
            "users",
            "get-user",
        ] {
            harness.get_by_label(label);
        }
        assert!(harness.query_by_label("local").is_none());
    }

    #[test]
    fn shows_load_errors() {
        let harness = harness(opened(&fixture("sample")));
        harness.get_by_label("2 files could not load");
    }

    #[test]
    fn clean_collection_shows_no_error_list() {
        let harness = harness(opened(&fixture("minimal")));
        harness.get_by_label("ping");
        assert!(harness.query_by_label_contains("could not load").is_none());
    }

    #[test]
    fn click_selects_request_and_shows_it() {
        let mut harness = harness(opened(&fixture("sample")));
        harness.get_by_label("get-user").click();
        harness.run();
        let path = fixture("sample").join("users/get-user.yml");
        assert_eq!(harness.state().0.selected.as_ref(), Some(&path));
        assert_eq!(
            harness.get_by_label("URL").value().as_deref(),
            Some("https://api.example.com/users/1")
        );
        harness.get_by_label("Send");
    }

    #[test]
    fn request_without_http_shows_defaults() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        fs::write(dir.path().join("empty.yml"), "info:\n  name: empty\n").unwrap();
        let mut app = opened(dir.path());
        app.select(dir.path().join("empty.yml"));
        let harness = harness(app);
        assert_eq!(
            harness.get_by_label("Method").value().as_deref(),
            Some("GET")
        );
    }

    #[test]
    fn open_error_is_shown() {
        let harness = harness(opened(&fixture("bru")));
        harness.get_by_label("This is a .bru collection. It is not supported.");
    }

    #[test]
    fn open_replaces_collection_and_clears_error() {
        let mut app = opened(&fixture("bru"));
        app.selected = Some(PathBuf::from("old.yml"));
        app.open(&fixture("sample"));
        assert!(app.error.is_none());
        assert!(app.selected.is_none());
        assert_eq!(app.collection.unwrap().name(), "Sample API");
    }

    #[test]
    fn send_shows_response() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/ping");
            then.status(200).body("hello");
        });
        let (_dir, app) = with_request(&format!("{}/ping", server.base_url()));
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        mock.assert();
        harness.get_by_label_contains("200 OK · ");
        harness.get_by_label("hello");
    }

    #[test]
    fn save_response_writes_body_and_reports_errors() {
        let server = MockServer::start();
        server.mock(|_, then| {
            then.status(200).body("{\"ok\":true}");
        });
        let (dir, app) = with_request(&server.base_url());
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        harness.get_by_label("Save response").click();
        harness.run();
        assert!(harness.state().1.save_response);
        let app = &mut harness.state_mut().0;
        assert_eq!(app.suggested_file_name(), "response.json");
        let target = dir.path().join("out.json");
        app.save_response(&target);
        assert_eq!(fs::read_to_string(&target).unwrap(), "{\"ok\":true}");
        app.save_response(&dir.path().join("missing/out.json"));
        assert!(app.error.as_deref().unwrap().starts_with("Could not save"));
    }

    #[test]
    fn nothing_to_save_without_a_response() {
        let mut app = App::default();
        assert_eq!(app.suggested_file_name(), "response.txt");
        app.save_response(Path::new("/nonexistent/x"));
        assert!(app.error.is_none());
    }

    #[test]
    fn send_error_is_shown() {
        let (_dir, app) = with_request("http://127.0.0.1:1");
        let mut harness = harness(app);
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        harness.get_by_label_contains("Could not connect");
    }

    #[test]
    fn send_is_disabled_while_in_flight() {
        let (_dir, mut app) = with_request("http://127.0.0.1:1");
        let (_sender, receiver) = mpsc::channel();
        app.in_flight = Some(receiver);
        let mut harness = Harness::new_ui_state(
            |ui, (app, clicked): &mut (App, Clicked)| record(clicked, app.show(ui)),
            (app, Clicked::default()),
        );
        harness.step();
        assert!(harness.get_by_label("Send").accesskit_node().is_disabled());
    }

    #[test]
    fn stopped_request_gives_error() {
        let (_dir, mut app) = with_request("http://127.0.0.1:1");
        let (_, receiver) = mpsc::channel();
        app.in_flight = Some(receiver);
        let harness = harness(app);
        harness.get_by_label("The request failed: The request stopped.");
        assert!(harness.state().0.in_flight.is_none());
    }

    #[test]
    fn new_selection_clears_response() {
        let mut app = opened(&fixture("sample"));
        app.select(fixture("sample").join("root.yml"));
        app.response = Some(ResponseView::new(Err(EngineError::Timeout)));
        let mut harness = harness(app);
        harness.get_by_label("The request timed out.");
        harness.get_by_label("health").click();
        harness.run();
        assert!(harness.state().0.response.is_none());
    }

    fn type_url(harness: &mut Harness<'static, (App, Clicked)>, text: &str) {
        harness.get_by_label("URL").focus();
        harness.run();
        harness.get_by_label("URL").type_text(text);
        harness.run();
    }

    fn file_url(path: &Path) -> Option<String> {
        collection::load_request(path).unwrap().http.unwrap().url
    }

    #[test]
    fn edit_shows_dot_and_save_writes_file() {
        let (dir, app) = with_request("http://ping");
        let ping = dir.path().join("ping.yml");
        let mut harness = harness(app);
        assert!(harness.get_by_label("Save").accesskit_node().is_disabled());
        type_url(&mut harness, "/v2");
        assert!(harness.state().0.dirty());
        harness.get_by_label("ping •");
        harness.get_by_label("Save").click();
        harness.run();
        assert!(!harness.state().0.dirty());
        harness.get_by_label("ping");
        assert_eq!(file_url(&ping).as_deref(), Some("http://ping/v2"));
    }

    #[test]
    fn send_uses_unsaved_edits() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/edited");
            then.status(200);
        });
        let (_dir, app) = with_request(&server.base_url());
        let mut harness = harness(app);
        type_url(&mut harness, "/edited");
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        mock.assert();
    }

    #[test]
    fn unsaved_dialog_cancel_discard_and_save() {
        let (dir, app) = with_request("http://ping");
        let ping = dir.path().join("ping.yml");
        let pong = dir.path().join("pong.yml");
        let mut harness = harness(app);

        type_url(&mut harness, "/a");
        harness.get_by_label("pong").click();
        harness.run();
        harness.get_by_label("This request has unsaved changes.");
        harness.get_by_label("Cancel").click();
        harness.run();
        assert_eq!(harness.state().0.selected.as_ref(), Some(&ping));
        assert!(harness.state().0.dirty());

        harness.get_by_label("pong").click();
        harness.run();
        harness.get_by_label("Discard").click();
        harness.run();
        assert_eq!(harness.state().0.selected.as_ref(), Some(&pong));
        assert_eq!(file_url(&ping).as_deref(), Some("http://ping"));

        type_url(&mut harness, "/b");
        harness.get_by_label("ping").click();
        harness.run();
        harness.get_by_label("Save changes").click();
        harness.run();
        assert_eq!(harness.state().0.selected.as_ref(), Some(&ping));
        assert_eq!(file_url(&pong).as_deref(), Some("http://pong/b"));
        assert!(
            harness
                .query_by_label("This request has unsaved changes.")
                .is_none()
        );
    }

    #[test]
    fn clicking_the_selected_request_does_nothing() {
        let (dir, app) = with_request("http://ping");
        let mut harness = harness(app);
        type_url(&mut harness, "/a");
        harness.get_by_label("ping •").click();
        harness.run();
        assert!(harness.state().0.pending.is_none());
        assert_eq!(
            harness.state().0.selected.as_ref(),
            Some(&dir.path().join("ping.yml"))
        );
    }

    #[test]
    fn failed_save_shows_error_and_keeps_dialog_choice_safe() {
        let (dir, mut app) = with_request("http://ping");
        app.edit.as_mut().unwrap().http = None;
        fs::remove_file(dir.path().join("ping.yml")).unwrap();
        fs::create_dir(dir.path().join("ping.yml")).unwrap();
        fs::write(dir.path().join("ping.yml/x"), "x").unwrap();
        app.pending = Some(dir.path().join("pong.yml"));
        let mut harness = harness(app);
        harness.get_by_label("Save changes").click();
        harness.run();
        let app = &harness.state().0;
        assert!(app.error.as_deref().unwrap().starts_with("cannot write"));
        assert_eq!(app.selected.as_ref(), Some(&dir.path().join("ping.yml")));
        assert!(app.pending.is_none());
    }

    #[test]
    fn save_without_selection_does_nothing() {
        let mut app = App::default();
        assert!(!app.save());
        assert!(!app.dirty());
    }

    #[test]
    fn save_of_a_request_outside_the_tree_still_writes() {
        let (dir, mut app) = with_request("http://ping");
        let path = dir.path().join("new.yml");
        app.selected = Some(path.clone());
        assert!(app.save());
        assert_eq!(file_url(&path).as_deref(), Some("http://ping"));
    }

    fn name_and_create(harness: &mut Harness<'static, (App, Clicked)>, button: &str, name: &str) {
        harness.get_by_label(button).click();
        harness.run();
        harness.get_by_label("Name").focus();
        harness.run();
        harness.get_by_label("Name").type_text(name);
        harness.run();
        harness.get_by_label("Create").click();
        harness.run();
    }

    #[test]
    fn new_request_is_created_and_selected() {
        let (dir, app) = with_request("http://ping");
        let mut harness = harness(app);
        name_and_create(&mut harness, "New request", "Get Users");
        let path = dir.path().join("get-users.yml");
        assert!(path.exists());
        assert_eq!(harness.state().0.selected.as_ref(), Some(&path));
        harness.get_by_label("Get Users");
        assert!(harness.query_by_label("Name of the new request").is_none());
    }

    #[test]
    fn new_folder_keeps_selection() {
        let (dir, app) = with_request("http://ping");
        let mut harness = harness(app);
        name_and_create(&mut harness, "New folder", "Admin");
        assert!(dir.path().join("admin/folder.yml").exists());
        harness.get_by_label("Admin");
        assert_eq!(
            harness.state().0.selected.as_ref(),
            Some(&dir.path().join("ping.yml"))
        );
    }

    #[test]
    fn new_folder_without_selection_goes_to_root() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        let mut harness = harness(opened(dir.path()));
        name_and_create(&mut harness, "New folder", "Docs");
        assert!(dir.path().join("docs/folder.yml").exists());
        assert!(harness.state().0.selected.is_none());
    }

    #[test]
    fn new_collection_name_is_reported() {
        let mut harness = harness(App::default());
        name_and_create(&mut harness, "New collection", "  Shop API ");
        assert_eq!(
            harness.state().1.new_collection.as_deref(),
            Some("Shop API")
        );
    }

    #[test]
    fn create_collection_in_opens_it_or_shows_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::default();
        app.create_collection_in(dir.path(), "Shop API");
        assert_eq!(app.collection.as_ref().unwrap().name(), "Shop API");
        app.create_collection_in(&dir.path().join("missing"), "X");
        assert!(app.error.as_deref().unwrap().starts_with("cannot write"));
    }

    #[test]
    fn naming_dialog_cancel_and_empty_name() {
        let (_dir, app) = with_request("http://ping");
        let mut harness = harness(app);
        harness.get_by_label("New request").click();
        harness.run();
        assert!(
            harness
                .get_by_label("Create")
                .accesskit_node()
                .is_disabled()
        );
        harness.get_by_label("Cancel").click();
        harness.run();
        assert!(harness.state().0.naming.is_none());
    }

    #[test]
    fn new_items_need_a_clean_collection() {
        let harness = harness(App::default());
        assert!(
            harness
                .get_by_label("New request")
                .accesskit_node()
                .is_disabled()
        );
        let (_dir, app) = with_request("http://ping");
        let mut harness = self::harness(app);
        type_url(&mut harness, "/x");
        assert!(
            harness
                .get_by_label("New folder")
                .accesskit_node()
                .is_disabled()
        );
    }

    #[test]
    fn create_error_is_shown() {
        let (dir, mut app) = with_request("http://ping");
        app.selected = Some(dir.path().join("gone/ping.yml"));
        app.create(NewKind::Request, "X");
        assert!(app.error.as_deref().unwrap().starts_with("cannot write"));
        app.collection = None;
        app.error = None;
        app.create(NewKind::Folder, "X");
        assert!(app.error.is_none());
    }

    #[test]
    fn command_s_saves_and_command_enter_sends() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/k");
            then.status(200);
        });
        let (dir, app) = with_request(&server.base_url());
        let mut harness = harness(app);
        type_url(&mut harness, "/k");
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
        harness.run();
        assert_eq!(
            file_url(&dir.path().join("ping.yml")),
            Some(format!("{}/k", server.base_url()))
        );
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Enter);
        wait_for_response(&mut harness);
        mock.assert();
    }

    fn with_file(content: &str) -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        fs::write(dir.path().join("r.yml"), content).unwrap();
        let mut app = opened(dir.path());
        app.select(dir.path().join("r.yml"));
        (dir, app)
    }

    fn pick(harness: &mut Harness<'static, (App, Clicked)>, combo: &str, option: &str) {
        harness.get_by_label(combo).click();
        harness.run();
        harness.get_by_label(option).click();
        harness.run();
    }

    fn shop() -> App {
        let mut app = opened(&fixture("bruno-env"));
        app.select(fixture("bruno-env/users/get-user.yml"));
        app
    }

    #[test]
    fn environment_selector_lists_environments() {
        let mut harness = harness(shop());
        assert_eq!(
            harness.get_by_label("Environment").value().as_deref(),
            Some("No environment")
        );
        pick(&mut harness, "Environment", "production");
        assert_eq!(harness.state().0.environment.as_deref(), Some("production"));
        pick(&mut harness, "Environment", "No environment");
        assert_eq!(harness.state().0.environment, None);
    }

    #[test]
    fn missing_variables_are_named() {
        let mut harness = harness(shop());
        harness
            .get_by_label("Missing variables: limit, region, token. Tern sends them as {{name}}.");
        pick(&mut harness, "Environment", "production");
        harness.get_by_label("Missing variables: token. Tern sends them as {{name}}.");
        let (_dir, app) = with_file("info:\n  name: r\nhttp:\n  url: http://x\n");
        assert!(
            self::harness(app)
                .query_by_label_contains("Missing variables")
                .is_none()
        );
    }

    #[test]
    fn open_keeps_environment_only_when_it_exists() {
        let mut app = shop();
        app.environment = Some("local".into());
        app.open(&fixture("bruno-env"));
        assert_eq!(app.environment.as_deref(), Some("local"));
        app.open(&fixture("minimal"));
        assert_eq!(app.environment, None);
        assert!(app.variables().is_empty());
    }

    #[test]
    fn send_uses_selected_environment() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/v1/users/request-user")
                .header("authorization", "Bearer t0k");
            then.status(200);
        });
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        fs::create_dir_all(root.join("environments")).unwrap();
        for name in [
            "opencollection.yml",
            "users/folder.yml",
            "users/get-user.yml",
        ] {
            let target = root.join(name);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(fixture("bruno-env").join(name), target).unwrap();
        }
        fs::write(
            root.join("environments/mock.yml"),
            format!(
                "name: mock\nvariables:\n  - name: baseUrl\n    value: {}\n  - name: token\n    value: t0k\n",
                server.base_url()
            ),
        )
        .unwrap();
        let mut app = opened(&root);
        app.select(root.join("users/get-user.yml"));
        let mut harness = harness(app);
        pick(&mut harness, "Environment", "mock");
        harness.get_by_label("Send").click();
        wait_for_response(&mut harness);
        mock.assert();
    }

    #[test]
    fn inherited_auth_source_is_shown() {
        let mut app = opened(&fixture("bruno-env"));
        app.select(fixture("bruno-env/admin/stats.yml"));
        app.tab = editor::Tab::Auth;
        let harness = harness(app);
        harness.get_by_label("Inherited from folder Admin: Basic.");
        assert!(!harness.get_by_label("Send").accesskit_node().is_disabled());
    }

    #[test]
    fn inherited_unsupported_auth_blocks_send() {
        let mut app = opened(&fixture("bruno-env"));
        app.select(fixture("bruno-env/legacy/old-orders.yml"));
        let harness = harness(app);
        harness.get_by_label(
            "The inherited auth type oauth2 is not supported. Tern does not send this request.",
        );
        assert!(harness.get_by_label("Send").accesskit_node().is_disabled());
    }

    #[test]
    fn other_request_types_are_not_supported() {
        for (kind, label) in [
            ("graphql", "GraphQL"),
            ("grpc", "gRPC"),
            ("websocket", "WebSocket"),
            ("soap", "soap"),
        ] {
            let (_dir, app) = with_file(&format!("info:\n  name: r\n  type: {kind}\n"));
            let harness = harness(app);
            harness.get_by_label(&format!(
                "{label} requests are not supported in version 1.0. Tern shows them in the tree only."
            ));
            assert!(harness.query_by_label("Send").is_none());
        }
    }
}
