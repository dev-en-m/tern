use std::path::{Path, PathBuf};

use collection::{Environment, possible_parents};
use eframe::egui::{self, TextEdit, Ui};

use crate::env_editor::{self, EnvEditor};

const LIST_WIDTH: f32 = 120.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Save(Environment),
    Create(String),
    Copy(PathBuf, String),
    Rename(PathBuf, String),
    Delete(PathBuf),
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Edit,
    Create,
    Copy,
    Rename,
    Delete,
}

#[derive(Debug, Clone)]
pub struct EnvManager {
    current: Option<(Environment, EnvEditor)>,
    step: Step,
    name: String,
    pub error: Option<String>,
}

impl EnvManager {
    pub fn new(environments: &[Environment], selected: Option<&Path>) -> Self {
        let current = environments
            .iter()
            .find(|e| Some(e.path.as_path()) == selected)
            .or(environments.first())
            .map(|e| (e.clone(), EnvEditor::new(e.clone())));
        Self {
            current,
            step: Step::Edit,
            name: String::new(),
            error: None,
        }
    }

    pub fn idle(&self) -> bool {
        self.step == Step::Edit && !self.dirty()
    }

    fn dirty(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|(saved, editor)| *saved != editor.environment)
    }

    fn refresh(&mut self, environments: &[Environment]) {
        if self.dirty() {
            return;
        }
        if let Some((saved, editor)) = &mut self.current
            && let Some(new) = environments.iter().find(|e| e.path == saved.path)
            && new != saved
        {
            *saved = new.clone();
            editor.environment = new.clone();
        }
    }

    fn start(&mut self, step: Step) {
        self.step = step;
        self.error = None;
        self.name = match (&self.current, step) {
            (Some((saved, _)), Step::Rename) => saved.name.clone(),
            (Some((saved, _)), Step::Copy) => format!("{} copy", saved.name),
            _ => String::new(),
        };
    }

    pub fn show(&mut self, ui: &mut Ui, environments: &[Environment]) -> Option<Action> {
        self.refresh(environments);
        let mut action = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(LIST_WIDTH);
                ui.add_enabled_ui(self.idle(), |ui| self.list(ui, environments));
            });
            ui.separator();
            ui.vertical(|ui| {
                action = match self.step {
                    Step::Edit => self.edit(ui, environments),
                    Step::Delete => self.confirm(ui),
                    _ => self.ask_name(ui),
                };
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            });
        });
        action
    }

    fn list(&mut self, ui: &mut Ui, environments: &[Environment]) {
        let path = self.current.as_ref().map(|(saved, _)| saved.path.clone());
        egui::ScrollArea::vertical()
            .max_height(240.0)
            .show(ui, |ui| {
                for environment in environments {
                    let selected = Some(&environment.path) == path.as_ref();
                    if ui
                        .add(egui::Button::selectable(selected, &environment.name).truncate())
                        .clicked()
                    {
                        *self = Self::new(environments, Some(&environment.path));
                    }
                }
            });
        ui.separator();
        if ui.button("New environment").clicked() {
            self.start(Step::Create);
        }
        ui.add_enabled_ui(path.is_some(), |ui| {
            for (label, step) in [
                ("Rename", Step::Rename),
                ("Copy", Step::Copy),
                ("Delete", Step::Delete),
            ] {
                if ui.button(label).clicked() {
                    self.start(step);
                }
            }
        });
    }

    fn edit(&mut self, ui: &mut Ui, environments: &[Environment]) -> Option<Action> {
        let dirty = self.dirty();
        let Some((saved, editor)) = &mut self.current else {
            ui.weak("There is no environment yet.");
            return ui.button("Close").clicked().then_some(Action::Close);
        };
        let parents = possible_parents(environments, &saved.path);
        let action = env_editor::show(ui, editor, &parents).map(|action| match action {
            env_editor::Action::Save => Action::Save(editor.environment.clone()),
            env_editor::Action::Close => Action::Close,
        });
        if dirty {
            ui.horizontal(|ui| {
                ui.weak("Changes are not saved.");
                if ui.button("Discard changes").clicked() {
                    *editor = EnvEditor::new(saved.clone());
                    self.error = None;
                }
            });
        }
        action
    }

    fn path(&self) -> PathBuf {
        self.current
            .as_ref()
            .map(|(saved, _)| saved.path.clone())
            .unwrap_or_default()
    }

    fn ask_name(&mut self, ui: &mut Ui) -> Option<Action> {
        let (title, button) = match self.step {
            Step::Rename => ("Rename the environment", "Rename environment"),
            Step::Copy => ("Copy the environment", "Copy environment"),
            _ => ("New environment name", "Create environment"),
        };
        ui.label(title);
        let field = ui
            .add(TextEdit::singleline(&mut self.name).hint_text("Name"))
            .accessible_name("Environment name");
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.memory(|m| m.focused().is_none()) {
            field.request_focus();
        }
        let mut done = false;
        ui.horizontal(|ui| {
            done = ui.button(button).clicked() || enter;
            if ui.button("Cancel").clicked() {
                self.start(Step::Edit);
            }
        });
        done.then(|| match self.step {
            Step::Rename => Action::Rename(self.path(), self.name.clone()),
            Step::Copy => Action::Copy(self.path(), self.name.clone()),
            _ => Action::Create(self.name.clone()),
        })
    }

    fn confirm(&mut self, ui: &mut Ui) -> Option<Action> {
        let name = self.current.as_ref().map_or("", |(saved, _)| &saved.name);
        ui.label(format!(
            "Delete the environment {name}? Tern deletes its file and its secret values."
        ));
        let mut action = None;
        ui.horizontal(|ui| {
            if ui.button("Delete environment").clicked() {
                action = Some(Action::Delete(self.path()));
            }
            if ui.button("Cancel").clicked() {
                self.start(Step::Edit);
            }
        });
        action
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use collection::{MemoryStore, SecretStore, secret_key};
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    use super::*;
    use crate::app::App;

    type Window = Harness<'static, App>;

    struct Setup {
        dir: tempfile::TempDir,
        store: MemoryStore,
        window: Window,
    }

    impl Setup {
        fn new(names: &[&str]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            fs::write(
                dir.path().join("opencollection.yml"),
                "opencollection: 1.0.0\ninfo:\n  name: c\n",
            )
            .unwrap();
            let store = MemoryStore::default();
            for name in names {
                fs::create_dir_all(dir.path().join("environments")).unwrap();
                fs::write(
                    dir.path().join(format!("environments/{name}.yml")),
                    format!("name: {name}\nvariables:\n  - name: host\n    value: {name}.example\n  - secret: true\n    name: token\n"),
                )
                .unwrap();
                store
                    .set(&secret_key(dir.path(), name, "token"), "s3cret")
                    .unwrap();
            }
            let mut app = App::with_store(Box::new(store.clone()));
            app.open(dir.path());
            let window = Harness::builder()
                .with_size(egui::vec2(800.0, 600.0))
                .build_ui_state(
                    |ui, app: &mut App| {
                        app.show(ui);
                    },
                    app,
                );
            Self { dir, store, window }
        }

        fn click(&mut self, label: &str) {
            self.window.get_all_by_label(label).last().unwrap().click();
            self.window.run();
        }

        fn select(&mut self, name: &str) {
            self.click("Environment");
            self.click(name);
        }

        fn selected(&self) -> Option<String> {
            self.window.get_by_label("Environment").value()
        }

        fn has(&self, label: &str) -> bool {
            self.window.query_all_by_label(label).next().is_some()
        }

        fn enabled(&self, label: &str) -> bool {
            !self
                .window
                .get_by_label(label)
                .accesskit_node()
                .is_disabled()
        }

        fn type_name(&mut self, name: &str) {
            let field = |w: &Window| {
                w.get_all_by_label("Environment name")
                    .find(|n| n.accesskit_node().role() != Role::Label)
                    .unwrap()
                    .focus()
            };
            field(&self.window);
            self.window.run();
            self.window
                .key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            self.window.run();
            self.window
                .get_all_by_label("Environment name")
                .find(|n| n.accesskit_node().role() != Role::Label)
                .unwrap()
                .type_text(name);
            self.window.run();
        }

        fn files(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.dir.path().join("environments"))
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }

        fn secret(&self, name: &str) -> Option<String> {
            self.store.get(&secret_key(self.dir.path(), name, "token"))
        }
    }

    #[test]
    fn first_environment_is_created_and_selected() {
        let mut setup = Setup::new(&[]);
        setup.click("Environments");
        assert!(setup.has("There is no environment yet."));
        assert!(!setup.enabled("Rename"));
        setup.click("New environment");
        setup.type_name("dev");
        setup.click("Create environment");
        assert_eq!(setup.files(), ["dev.yml"]);
        assert!(setup.has("Environment: dev"));
        assert_eq!(setup.selected().as_deref(), Some("dev"));
        setup.click("Close");
        assert!(!setup.has("Environment: dev"));
    }

    #[test]
    fn an_empty_window_closes() {
        let mut setup = Setup::new(&[]);
        setup.click("Environments");
        setup.click("Close");
        assert!(!setup.has("There is no environment yet."));
    }

    #[test]
    fn enter_creates_and_keeps_the_selection() {
        let mut setup = Setup::new(&["local"]);
        setup.select("local");
        setup.click("Environments");
        setup.click("New environment");
        setup.type_name("dev");
        setup.window.key_press(egui::Key::Enter);
        setup.window.run();
        assert_eq!(setup.files(), ["dev.yml", "local.yml"]);
        assert!(setup.has("Environment: dev"));
        assert_eq!(setup.selected().as_deref(), Some("local"));
    }

    #[test]
    fn the_window_opens_at_the_selected_environment() {
        let mut setup = Setup::new(&["a", "b"]);
        setup.click("Environments");
        assert!(setup.has("Environment: a"));
        setup.click("b");
        assert!(setup.has("Environment: b"));
        setup.click("Close");
        assert_eq!(setup.selected().as_deref(), Some("No environment"));
        setup.select("b");
        setup.click("Environments");
        assert!(setup.has("Environment: b"));
    }

    #[test]
    fn rename_keeps_the_selection_and_the_secret() {
        let mut setup = Setup::new(&["local"]);
        setup.select("local");
        setup.click("Environments");
        setup.click("Rename");
        setup.type_name("dev");
        setup.click("Rename environment");
        assert_eq!(setup.files(), ["dev.yml"]);
        assert_eq!(setup.selected().as_deref(), Some("dev"));
        assert_eq!(setup.secret("dev").as_deref(), Some("s3cret"));
        assert_eq!(setup.secret("local"), None);
    }

    #[test]
    fn rename_of_another_environment_keeps_the_selection() {
        let mut setup = Setup::new(&["a", "b"]);
        setup.select("a");
        setup.click("Environments");
        setup.click("b");
        setup.click("Rename");
        setup.type_name("c");
        setup.click("Rename environment");
        assert_eq!(setup.files(), ["a.yml", "c.yml"]);
        assert_eq!(setup.selected().as_deref(), Some("a"));
        assert!(setup.has("Environment: c"));
    }

    #[test]
    fn copy_offers_a_name() {
        let mut setup = Setup::new(&["local"]);
        setup.click("Environments");
        setup.click("Copy");
        setup.click("Copy environment");
        assert_eq!(setup.files(), ["local copy.yml", "local.yml"]);
        assert!(setup.has("Environment: local copy"));
        assert_eq!(setup.secret("local copy").as_deref(), Some("s3cret"));
        assert_eq!(setup.selected().as_deref(), Some("No environment"));
    }

    #[test]
    fn delete_asks_first() {
        let mut setup = Setup::new(&["a", "b"]);
        setup.select("a");
        setup.click("Environments");
        setup.click("Delete");
        assert!(!setup.enabled("New environment"));
        setup.click("Cancel");
        assert_eq!(setup.files(), ["a.yml", "b.yml"]);
        setup.click("Delete");
        setup.click("Delete environment");
        assert_eq!(setup.files(), ["b.yml"]);
        assert_eq!(setup.selected().as_deref(), Some("No environment"));
        assert_eq!(setup.secret("a"), None);
        assert!(setup.has("Environment: b"));
    }

    #[test]
    fn a_bad_name_shows_an_error_and_cancel_clears_it() {
        let mut setup = Setup::new(&["local"]);
        setup.click("Environments");
        setup.click("New environment");
        setup.type_name("LOCAL");
        setup.click("Create environment");
        let error = "An environment with the name LOCAL exists.";
        assert!(setup.has(error));
        setup.click("Cancel");
        assert!(!setup.has(error));
        assert_eq!(setup.files(), ["local.yml"]);
    }

    #[test]
    fn unsaved_changes_lock_the_list() {
        let mut setup = Setup::new(&["a", "b"]);
        setup.click("Environments");
        assert!(setup.enabled("New environment"));
        setup.click("Add variable");
        assert!(!setup.enabled("New environment"));
        setup.click("Discard changes");
        assert!(setup.enabled("New environment"));
        setup.click("Add variable");
        setup.click("Save environment");
        assert!(setup.enabled("New environment"));
        assert!(!setup.has("Discard changes"));
    }

    #[test]
    fn values_from_a_script_reach_the_open_editor() {
        let mut environment: Environment = serde_saphyr::from_str("name: a\n").unwrap();
        environment.path = "a.yml".into();
        let mut manager = EnvManager::new(std::slice::from_ref(&environment), None);
        environment
            .other
            .insert("color".into(), serde_json::json!("red"));
        manager.refresh(std::slice::from_ref(&environment));
        assert!(!manager.dirty());
        assert_eq!(manager.current.as_ref().unwrap().0, environment);
        manager.current.as_mut().unwrap().1.environment.name = "edited".into();
        manager.refresh(&[]);
        assert!(manager.dirty());
    }

    #[test]
    fn the_window_fits() {
        let mut setup = Setup::new(&["local"]);
        setup.click("Environments");
        for label in ["Remove", "Run collection"] {
            for node in setup.window.get_all_by_label(label) {
                assert!(node.rect().right() <= 800.0, "{label}: {:?}", node.rect());
            }
        }
        for (label, width) in [("Variable name", 140.0), ("Variable value", 200.0)] {
            for node in setup.window.get_all_by_label(label) {
                assert!(node.rect().width() >= width, "{label}: {:?}", node.rect());
            }
        }
        for node in setup.window.get_all_by_label("New environment") {
            assert!(node.rect().left() >= 0.0, "{:?}", node.rect());
        }
    }

    #[test]
    fn a_long_name_keeps_the_toolbar_in_the_window() {
        let name = "a very long environment name";
        let mut setup = Setup::new(&[name]);
        setup.select(name);
        assert_eq!(setup.selected().as_deref(), Some(name));
        let right = setup.window.get_by_label("Run collection").rect().right();
        assert!(right <= 800.0, "{right}");
    }
}
