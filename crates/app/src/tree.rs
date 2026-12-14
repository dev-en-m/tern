use std::path::PathBuf;

use collection::{Item, ItemKind};
use eframe::egui;

pub fn show(ui: &mut egui::Ui, items: &[Item], selected: &mut Option<PathBuf>) {
    for item in items {
        match &item.kind {
            ItemKind::Folder(children) => {
                egui::CollapsingHeader::new(&item.name)
                    .id_salt(&item.path)
                    .default_open(true)
                    .show(ui, |ui| show(ui, children, selected));
            }
            ItemKind::Request(file) => {
                let method = file.http.as_ref().and_then(|h| h.method.as_deref());
                ui.horizontal(|ui| {
                    ui.weak(method.unwrap_or_default());
                    let is_selected = selected.as_ref() == Some(&item.path);
                    if ui.selectable_label(is_selected, &item.name).clicked() {
                        *selected = Some(item.path.clone());
                    }
                });
            }
        }
    }
}
