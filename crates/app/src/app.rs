use std::path::{Path, PathBuf};

use collection::{Collection, load_collection};
use eframe::egui;

use crate::tree;

#[derive(Default)]
pub struct App {
    collection: Option<Collection>,
    selected: Option<PathBuf>,
    error: Option<String>,
}

impl App {
    pub fn open(&mut self, dir: &Path) {
        match load_collection(dir) {
            Ok(collection) => {
                self.collection = Some(collection);
                self.selected = None;
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) -> bool {
        let mut open_clicked = false;
        egui::Panel::top("toolbar").show(ui, |ui| {
            open_clicked = ui.button("Open collection").clicked();
        });
        egui::Panel::left("tree").show(ui, |ui| match &self.collection {
            None => {
                ui.weak("No collection open");
            }
            Some(collection) => {
                ui.heading(collection.name());
                egui::ScrollArea::vertical().show(ui, |ui| {
                    tree::show(ui, &collection.items, &mut self.selected);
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
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            match &self.selected {
                Some(path) => ui.label(path.display().to_string()),
                None => ui.weak("Select a request"),
            };
        });
        open_clicked
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.show(ui)
            && let Some(dir) = rfd::FileDialog::new().pick_folder()
        {
            self.open(&dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/collections")
            .join(name)
    }

    fn harness(app: App) -> Harness<'static, (App, bool)> {
        Harness::new_ui_state(
            |ui, (app, open_clicked): &mut (App, bool)| *open_clicked |= app.show(ui),
            (app, false),
        )
    }

    fn opened(name: &str) -> App {
        let mut app = App::default();
        app.open(&fixture(name));
        app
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
        assert!(harness.state().1);
    }

    #[test]
    fn shows_collection_tree() {
        let harness = harness(opened("sample"));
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
        let harness = harness(opened("sample"));
        harness.get_by_label("2 files could not load");
    }

    #[test]
    fn clean_collection_shows_no_error_list() {
        let harness = harness(opened("minimal"));
        harness.get_by_label("ping");
        assert!(harness.query_by_label_contains("could not load").is_none());
    }

    #[test]
    fn click_selects_request() {
        let mut harness = harness(opened("sample"));
        harness.get_by_label("get-user").click();
        harness.run();
        let path = fixture("sample").join("users/get-user.yml");
        assert_eq!(harness.state().0.selected.as_ref(), Some(&path));
        harness.get_by_label(&path.display().to_string());
    }

    #[test]
    fn open_error_is_shown() {
        let harness = harness(opened("bru"));
        harness.get_by_label("This is a .bru collection. It is not supported.");
    }

    #[test]
    fn open_replaces_collection_and_clears_error() {
        let mut app = opened("bru");
        app.selected = Some(PathBuf::from("old.yml"));
        app.open(&fixture("sample"));
        assert!(app.error.is_none());
        assert!(app.selected.is_none());
        assert_eq!(app.collection.unwrap().name(), "Sample API");
    }
}
