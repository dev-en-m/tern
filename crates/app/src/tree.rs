use std::path::{Path, PathBuf};

use collection::{Item, ItemKind};
use eframe::egui;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Open(PathBuf),
    Rename(PathBuf, String),
    Delete(PathBuf),
    Run(PathBuf, String),
    ImportCurl(PathBuf),
    Settings(PathBuf, String),
}

pub fn show(ui: &mut egui::Ui, items: &[Item], selected: Option<&Path>) -> Option<Action> {
    let mut action = None;
    for item in items {
        let response = match &item.kind {
            ItemKind::Folder(children, _) => {
                egui::CollapsingHeader::new(&item.name)
                    .id_salt(&item.path)
                    .default_open(true)
                    .show(ui, |ui| {
                        action = action.take().or(show(ui, children, selected));
                    })
                    .header_response
            }
            ItemKind::Request(file) => {
                let method = file.http.as_ref().and_then(|h| h.method.as_deref());
                ui.horizontal(|ui| {
                    ui.weak(method.unwrap_or_default());
                    let is_selected = selected == Some(item.path.as_path());
                    let response = ui.selectable_label(is_selected, &item.name);
                    if response.clicked() {
                        action = Some(Action::Open(item.path.clone()));
                    }
                    response
                })
                .inner
            }
        };
        let is_folder = matches!(item.kind, ItemKind::Folder(..));
        response.context_menu(|ui| {
            if is_folder && ui.button("Run folder").clicked() {
                action = Some(Action::Run(item.path.clone(), item.name.clone()));
            }
            if is_folder && ui.button("Import cURL").clicked() {
                action = Some(Action::ImportCurl(item.path.clone()));
            }
            if is_folder && ui.button("Settings").clicked() {
                action = Some(Action::Settings(item.path.clone(), item.name.clone()));
            }
            if ui.button("Rename").clicked() {
                action = Some(Action::Rename(item.path.clone(), item.name.clone()));
            }
            if ui.button("Delete").clicked() {
                action = Some(Action::Delete(item.path.clone()));
            }
        });
    }
    action
}
