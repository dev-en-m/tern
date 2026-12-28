use std::path::{Path, PathBuf};

use collection::{Item, ItemKind, RequestFile};
use eframe::egui;

use crate::search::contains;

const MOVE_MENU_HEIGHT: f32 = 300.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Open(PathBuf),
    Rename(PathBuf, String),
    Delete(PathBuf),
    Run(PathBuf, String),
    ImportCurl(PathBuf),
    Settings(PathBuf, String),
    Duplicate(PathBuf, String),
    Shift { path: PathBuf, down: bool },
    MoveTo(PathBuf, PathBuf),
}

fn method(file: &RequestFile) -> &str {
    if file.is_graphql() {
        return "GQL";
    }
    let http = file.http.as_ref();
    http.and_then(|h| h.method.as_deref()).unwrap_or_default()
}

pub fn matches(item: &Item, filter: &str) -> bool {
    contains(&item.name, filter)
        || match &item.kind {
            ItemKind::Folder(children, _) => children.iter().any(|item| matches(item, filter)),
            ItemKind::Request(file) => [method(file), &file.request().url.unwrap_or_default()]
                .into_iter()
                .any(|text| contains(text, filter)),
        }
}

fn move_menu(
    ui: &mut egui::Ui,
    item: &Item,
    (first, last): (bool, bool),
    folders: &[(PathBuf, String)],
) -> Option<Action> {
    let mut action = None;
    for (label, enabled, down) in [("Move up", !first, false), ("Move down", !last, true)] {
        if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
            action = Some(Action::Shift {
                path: item.path.clone(),
                down,
            });
        }
    }
    let targets: Vec<_> = folders
        .iter()
        .filter(|(path, _)| !path.starts_with(&item.path) && item.path.parent() != Some(path))
        .collect();
    ui.add_enabled_ui(!targets.is_empty(), |ui| {
        ui.menu_button("Move to", |ui| {
            egui::ScrollArea::vertical()
                .max_height(MOVE_MENU_HEIGHT)
                .show(ui, |ui| {
                    for (path, name) in targets {
                        if ui.button(name).clicked() {
                            action = Some(Action::MoveTo(item.path.clone(), path.clone()));
                        }
                    }
                });
        });
    });
    action
}

pub fn show(
    ui: &mut egui::Ui,
    items: &[Item],
    selected: Option<&Path>,
    folders: &[(PathBuf, String)],
    filter: &str,
) -> Option<Action> {
    let mut action = None;
    for (i, item) in items.iter().enumerate() {
        if !matches(item, filter) {
            continue;
        }
        let response = match &item.kind {
            ItemKind::Folder(children, _) => {
                let inner = if contains(&item.name, filter) {
                    ""
                } else {
                    filter
                };
                egui::CollapsingHeader::new(&item.name)
                    .id_salt((&item.path, !filter.is_empty()))
                    .default_open(true)
                    .show(ui, |ui| {
                        action = action
                            .take()
                            .or(show(ui, children, selected, folders, inner));
                    })
                    .header_response
            }
            ItemKind::Request(file) => {
                ui.horizontal(|ui| {
                    ui.weak(method(file));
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
            if ui.button("Duplicate").clicked() {
                action = Some(Action::Duplicate(item.path.clone(), item.name.clone()));
            }
            let ends = (i == 0, i + 1 == items.len());
            if let Some(moved) = move_menu(ui, item, ends, folders) {
                action = Some(moved);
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
