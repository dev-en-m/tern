use std::path::{Path, PathBuf};

use collection::{Item, ItemKind};
use eframe::egui;

pub fn show(
    ui: &mut egui::Ui,
    items: &[Item],
    selected: Option<&Path>,
    dirty: bool,
) -> Option<PathBuf> {
    let mut clicked = None;
    for item in items {
        match &item.kind {
            ItemKind::Folder(children, _) => {
                egui::CollapsingHeader::new(&item.name)
                    .id_salt(&item.path)
                    .default_open(true)
                    .show(ui, |ui| {
                        clicked = clicked.take().or(show(ui, children, selected, dirty));
                    });
            }
            ItemKind::Request(file) => {
                let method = file.http.as_ref().and_then(|h| h.method.as_deref());
                ui.horizontal(|ui| {
                    ui.weak(method.unwrap_or_default());
                    let is_selected = selected == Some(item.path.as_path());
                    let label = if is_selected && dirty {
                        format!("{} •", item.name)
                    } else {
                        item.name.clone()
                    };
                    if ui.selectable_label(is_selected, label).clicked() {
                        clicked = Some(item.path.clone());
                    }
                });
            }
        }
    }
    clicked
}
