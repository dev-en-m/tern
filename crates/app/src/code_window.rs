use std::collections::BTreeSet;

use collection::{Auth, AuthField};
use eframe::egui;
use engine::Code;
use runner::Prepared;

pub struct CodeWindow {
    name: String,
    result: Result<Code, String>,
    left_out: Option<String>,
}

impl CodeWindow {
    pub fn new(name: String, prepared: &Prepared, secrets: &BTreeSet<String>) -> Self {
        let result = match engine::to_code(&prepared.http, &prepared.options, secrets) {
            Ok(Some(code)) => Ok(code),
            Ok(None) => Err("The request sends a file. Use Copy as cURL.".into()),
            Err(error) => Err(error.to_string()),
        };
        let left_out = prepared.http.auth.as_ref().filter(|auth| {
            matches!(
                auth,
                AuthField::Known(
                    Auth::Digest { .. }
                        | Auth::Ntlm { .. }
                        | Auth::Wsse { .. }
                        | Auth::Awsv4(_)
                        | Auth::EdgeGrid(_)
                        | Auth::Oauth1(_)
                )
            )
        });
        let left_out = left_out.map(|auth| {
            let name = runner::auth_name(auth);
            format!("The code does not have the {name} authentication.")
        });
        Self {
            name,
            result,
            left_out,
        }
    }

    pub fn show(&self, ctx: &egui::Context, language: &mut usize) -> bool {
        let mut open = true;
        egui::Window::new("Generated code")
            .collapsible(false)
            .default_pos([80.0, 80.0])
            .default_width(620.0)
            .open(&mut open)
            .show(ctx, |ui| self.content(ui, language));
        open
    }

    fn content(&self, ui: &mut egui::Ui, language: &mut usize) {
        ui.strong(&self.name);
        let code = match &self.result {
            Ok(code) => code,
            Err(message) => {
                ui.colored_label(ui.visuals().error_fg_color, message);
                return;
            }
        };
        let text = code.text(*language);
        ui.horizontal(|ui| {
            let selected = engine::languages().nth(*language);
            egui::ComboBox::from_id_salt("code-language")
                .width(180.0)
                .selected_text(selected.unwrap_or_default())
                .show_ui(ui, |ui| {
                    for (i, name) in engine::languages().enumerate() {
                        ui.selectable_value(language, i, name);
                    }
                })
                .response
                .accessible_name("Language");
            if ui.button("Copy code").clicked() {
                ui.copy_text(text.clone());
            }
        });
        ui.weak("Scripts do not run. Secret values stay as {{name}}.");
        if let Some(message) = &self.left_out {
            ui.colored_label(ui.visuals().warn_fg_color, message);
        }
        if !code.kept.is_empty() {
            let names = code.kept.iter().map(|name| format!("{{{{{name}}}}}"));
            let names = names.collect::<Vec<_>>().join(", ");
            let message = format!("Replace {names} before you run the code.");
            ui.colored_label(ui.visuals().warn_fg_color, message);
        }
        ui.separator();
        egui::ScrollArea::both().max_height(400.0).show(ui, |ui| {
            let text = egui::RichText::new(text).monospace();
            ui.add(egui::Label::new(text).selectable(true).extend());
        });
    }
}
