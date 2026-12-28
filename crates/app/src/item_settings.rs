use std::path::PathBuf;

use collection::{InfoFile, InheritedSettings, LoadError, Other, load_info, save_info};
use eframe::egui::{self, Ui};
use serde_json::{Value, json};

use crate::details::{self, edit_part};
use crate::{editor, network};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Headers,
    Auth,
    Variables,
    Scripts,
    Tests,
    Docs,
    Settings,
    Proxy,
    Certificates,
}

const TABS: [(Tab, &str); 9] = [
    (Tab::Headers, "Headers"),
    (Tab::Auth, "Auth"),
    (Tab::Variables, "Variables"),
    (Tab::Scripts, "Scripts"),
    (Tab::Tests, "Tests"),
    (Tab::Docs, "Docs"),
    (Tab::Settings, "Settings"),
    (Tab::Proxy, "Proxy"),
    (Tab::Certificates, "Certificates"),
];

const WIDTH: f32 = 720.0;
const HEIGHT: f32 = 380.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    Saved,
    Discarded,
}

pub struct ItemSettings {
    path: PathBuf,
    title: String,
    is_folder: bool,
    saved: InfoFile,
    edit: InfoFile,
    tab: Tab,
    error: Option<String>,
}

fn edit_config(other: &mut Other, edit: impl FnOnce(&mut Value)) {
    let before = other.get("config").cloned().unwrap_or(json!({}));
    let mut after = before.clone();
    edit(&mut after);
    if after == json!({}) && before != after {
        other.remove("config");
    } else if after != before {
        other.insert("config".into(), after);
    }
}

impl ItemSettings {
    pub fn collection(root: PathBuf, name: &str) -> Result<Self, LoadError> {
        let title = format!("Settings of the collection {name}");
        Self::new(root.join("opencollection.yml"), title, false)
    }

    pub fn folder(folder: PathBuf, name: &str) -> Result<Self, LoadError> {
        let title = format!("Settings of the folder {name}");
        Self::new(folder.join("folder.yml"), title, true)
    }

    fn new(path: PathBuf, title: String, is_folder: bool) -> Result<Self, LoadError> {
        let saved = load_info(&path)?;
        Ok(Self {
            path,
            title,
            is_folder,
            edit: saved.clone(),
            saved,
            tab: Tab::Headers,
            error: None,
        })
    }

    fn tab_content(&mut self, ui: &mut Ui) {
        let InfoFile {
            info,
            request,
            other,
        } = &mut self.edit;
        match self.tab {
            Tab::Docs => details::docs(
                ui,
                other,
                |text| json!({ "content": text, "type": "text/markdown" }),
            ),
            Tab::Settings if self.is_folder => {
                details::tags(ui, info, "folder");
                ui.add_space(8.0);
            }
            Tab::Proxy => edit_config(other, |config| network::proxy(ui, config)),
            Tab::Certificates => edit_config(other, |config| network::certificates(ui, config)),
            _ => {}
        }
        let is_folder = self.is_folder;
        edit_part(request, |defaults| match self.tab {
            Tab::Headers => {
                editor::key_values(ui, "headers", &mut defaults.headers, "Add header");
            }
            Tab::Auth if is_folder => {
                let text = "The requests in this folder use the auth of the next level up.";
                editor::auth(ui, &mut defaults.auth, Some(text), text);
            }
            Tab::Auth => {
                editor::auth(ui, &mut defaults.auth, None, "The collection sets no auth.");
            }
            Tab::Variables => {
                details::all_variables(ui, &mut defaults.variables, &mut defaults.other);
            }
            Tab::Scripts => details::scripts(ui, &mut defaults.scripts),
            Tab::Tests => details::script(ui, &mut defaults.scripts, "tests", "Tests text"),
            Tab::Settings => edit_part(&mut defaults.settings, |settings| {
                editor::settings(ui, &mut settings.http, &InheritedSettings::default());
            }),
            _ => {}
        });
    }

    pub fn show(&mut self, ctx: &egui::Context, save_key: bool) -> Option<Closed> {
        egui::Modal::new(egui::Id::unique("item-settings"))
            .show(ctx, |ui| {
                ui.set_width(WIDTH.min(ctx.content_rect().width() - 60.0));
                ui.heading(&self.title);
                ui.horizontal_wrapped(|ui| {
                    for (option, label) in TABS {
                        if self.is_folder && matches!(option, Tab::Proxy | Tab::Certificates) {
                            continue;
                        }
                        ui.selectable_value(&mut self.tab, option, label);
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt(self.tab as usize)
                    .auto_shrink(false)
                    .max_height(HEIGHT)
                    .show(ui, |ui| self.tab_content(ui));
                ui.separator();
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                let dirty = self.edit != self.saved;
                ui.horizontal(|ui| {
                    let save = ui
                        .add_enabled(dirty, egui::Button::new("Save settings"))
                        .on_hover_text("Command+S")
                        .clicked();
                    let close = if dirty { "Discard changes" } else { "Close" };
                    if ui.button(close).clicked() {
                        return Some(Closed::Discarded);
                    }
                    if !(save || save_key && dirty) {
                        return None;
                    }
                    match save_info(&self.path, &self.edit) {
                        Ok(()) => Some(Closed::Saved),
                        Err(e) => {
                            self.error = Some(e.to_string());
                            None
                        }
                    }
                })
                .inner
            })
            .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use std::fs;

    type State = (ItemSettings, Option<Closed>);

    fn harness(settings: ItemSettings) -> Harness<'static, State> {
        Harness::builder()
            .with_size(egui::vec2(900.0, 620.0))
            .build_ui_state(
                |ui, (settings, closed): &mut State| {
                    if let Some(now) = settings.show(ui.ctx(), false) {
                        *closed = Some(now);
                    }
                },
                (settings, None),
            )
    }

    fn click(harness: &mut Harness<'static, State>, label: &str) {
        harness.get_by_label(label).click();
        harness.run();
    }

    fn type_into(harness: &mut Harness<'static, State>, label: &str, text: &str) {
        harness.get_by_label(label).focus();
        harness.run();
        harness.get_by_label(label).type_text(text);
        harness.run();
    }

    fn edit_all(harness: &mut Harness<'static, State>) {
        click(harness, "Add header");
        type_into(harness, "Name", "X-Team");
        click(harness, "Auth");
        click(harness, "Auth type");
        click(harness, "Bearer");
        click(harness, "Variables");
        click(harness, "Add variable");
        type_into(harness, "Name", "id");
        click(harness, "Scripts");
        type_into(harness, "Script: Before the request", "a()");
        click(harness, "Tests");
        type_into(harness, "Tests text", "b()");
        click(harness, "Docs");
        type_into(harness, "Docs text", "About");
        click(harness, "Settings");
        click(harness, "Encode URL");
    }

    fn request() -> Value {
        json!({
            "headers": [{ "name": "X-Team", "value": "" }],
            "auth": { "type": "bearer" },
            "variables": [{ "name": "id", "value": "" }],
            "scripts": [
                { "type": "before-request", "code": "a()" },
                { "type": "tests", "code": "b()" },
            ],
            "settings": { "http": { "encodeUrl": true } },
        })
    }

    fn saved(path: PathBuf) -> Value {
        serde_json::to_value(load_info(&path).unwrap()).unwrap()
    }

    #[test]
    fn each_tab_edits_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("users");
        fs::create_dir(&folder).unwrap();
        let mut harness = harness(ItemSettings::folder(folder.clone(), "users").unwrap());
        harness.get_by_label("Settings of the folder users");
        edit_all(&mut harness);
        type_into(&mut harness, "New tag", "smoke");
        click(&mut harness, "Add tag");
        click(&mut harness, "Save settings");
        assert_eq!(harness.state().1, Some(Closed::Saved));
        assert_eq!(
            saved(folder.join("folder.yml")),
            json!({
                "info": { "name": "users", "type": "folder", "tags": ["smoke"] },
                "request": request(),
                "docs": { "content": "About", "type": "text/markdown" },
            })
        );
    }

    #[test]
    fn the_collection_has_no_inherit_and_no_tags() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("opencollection.yml");
        fs::write(&file, "info: {name: Shop}\nbundled: false\n").unwrap();
        let settings = ItemSettings::collection(dir.path().into(), "Shop").unwrap();
        let mut harness = harness(settings);
        click(&mut harness, "Auth");
        harness.get_by_label("The collection sets no auth.");
        click(&mut harness, "Auth type");
        assert!(harness.query_by_label("Inherit").is_none());
        click(&mut harness, "Bearer");
        click(&mut harness, "Auth type");
        click(&mut harness, "No auth");
        click(&mut harness, "Headers");
        edit_all(&mut harness);
        assert!(harness.query_by_label("New tag").is_none());
        click(&mut harness, "Save settings");
        assert_eq!(
            saved(file),
            json!({
                "info": { "name": "Shop" },
                "bundled": false,
                "request": request(),
                "docs": { "content": "About", "type": "text/markdown" },
            })
        );
    }

    #[test]
    fn a_look_at_each_settings_tab_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("opencollection.yml");
        fs::write(file, "info: {name: Shop}\n").unwrap();
        for (settings, tabs) in [
            (ItemSettings::folder(dir.path().into(), "f"), &TABS[..7]),
            (ItemSettings::collection(dir.path().into(), "c"), &TABS[..]),
        ] {
            let mut harness = harness(settings.unwrap());
            for (_, label) in tabs {
                click(&mut harness, label);
                let save = harness.get_by_label("Save settings");
                assert!(save.accesskit_node().is_disabled(), "{label}");
            }
            click(&mut harness, "Close");
            assert_eq!(harness.state().1, Some(Closed::Discarded));
        }
        assert!(!dir.path().join("folder.yml").exists());
    }

    #[test]
    fn the_collection_has_a_proxy_and_certificates() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("opencollection.yml");
        fs::write(&file, "info: {name: Shop}\n").unwrap();
        let open = || harness(ItemSettings::collection(dir.path().into(), "Shop").unwrap());
        let mut window = open();
        click(&mut window, "Proxy");
        click(&mut window, "No proxy");
        click(&mut window, "Certificates");
        click(&mut window, "Add certificate");
        click(&mut window, "Save settings");
        let config = &saved(file.clone())["config"];
        assert_eq!(config["proxy"]["disabled"], true);
        assert_eq!(config["clientCertificates"][0]["type"], "pem");

        fs::write(
            &file,
            "info: {name: Shop}\nconfig: {clientCertificates: [{domain: a}]}\n",
        )
        .unwrap();
        let mut window = open();
        click(&mut window, "Certificates");
        click(&mut window, "Remove");
        click(&mut window, "Save settings");
        assert_eq!(saved(file), json!({ "info": { "name": "Shop" } }));

        let folder = harness(ItemSettings::folder(dir.path().into(), "f").unwrap());
        assert!(folder.query_by_label("Proxy").is_none());
    }

    #[test]
    fn a_save_error_keeps_the_window_open() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("gone");
        let mut harness = harness(ItemSettings::folder(folder, "gone").unwrap());
        click(&mut harness, "Add header");
        click(&mut harness, "Save settings");
        assert_eq!(harness.state().1, None);
        harness.get_by_label_contains("cannot write");
        click(&mut harness, "Discard changes");
        assert_eq!(harness.state().1, Some(Closed::Discarded));
    }

    #[test]
    fn a_file_that_does_not_load_gives_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(ItemSettings::collection(dir.path().into(), "x").is_err());
    }
}
