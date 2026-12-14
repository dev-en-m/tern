use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use collection::{Collection, HttpDetails, RequestFile, load_collection};
use eframe::egui;
use engine::{EngineError, Response};

use crate::response::{self, ResponseView};
use crate::{editor, tree};

const TIMEOUT: Duration = Duration::from_secs(30);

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
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Clicked {
    pub open: bool,
    pub save_response: bool,
}

impl App {
    pub fn open(&mut self, dir: &Path) {
        match load_collection(dir) {
            Ok(collection) => {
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

    fn start_send(&mut self, http: HttpDetails, base_dir: PathBuf, ctx: egui::Context) {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(engine::send(&http, &base_dir, TIMEOUT));
            ctx.request_repaint();
        });
        self.in_flight = Some(receiver);
        self.response = None;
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

    pub fn show(&mut self, ui: &mut egui::Ui) -> Clicked {
        self.poll();
        let mut clicked = Clicked::default();
        egui::Panel::top("toolbar").show(ui, |ui| {
            clicked.open = ui.button("Open collection").clicked();
        });
        let dirty = self.dirty();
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
            let Some(edit) = &mut self.edit else {
                ui.weak("Select a request");
                return;
            };
            let original = edit.http.clone().unwrap_or_default();
            let mut http = original.clone();
            let busy = self.in_flight.is_some();
            let (send_clicked, save_clicked) = ui
                .horizontal(|ui| {
                    editor::request_line(ui, &mut http);
                    let send = ui.add_enabled(!busy, egui::Button::new("Send")).clicked();
                    let save = ui.add_enabled(dirty, egui::Button::new("Save")).clicked();
                    if busy {
                        ui.spinner();
                    }
                    (send, save)
                })
                .inner;
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| {
                editor::show(ui, &mut http, &mut self.tab);
            });
            if http != original {
                edit.http = Some(http.clone());
            }
            if save_clicked {
                self.save();
            }
            if send_clicked && let Some(collection) = &self.collection {
                let root = collection.root.clone();
                self.start_send(http, root, ui.ctx().clone());
            }
        });
        self.unsaved_dialog(ui.ctx());
        clicked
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

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/collections")
            .join(name)
    }

    fn harness(app: App) -> Harness<'static, (App, Clicked)> {
        Harness::new_ui_state(
            |ui, (app, clicked): &mut (App, Clicked)| {
                let now = app.show(ui);
                clicked.open |= now.open;
                clicked.save_response |= now.save_response;
            },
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
            |ui, (app, clicked): &mut (App, Clicked)| {
                let now = app.show(ui);
                clicked.open |= now.open;
                clicked.save_response |= now.save_response;
            },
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
}
