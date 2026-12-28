use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui;
use engine::Tls;
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub struct Preferences {
    path: Option<PathBuf>,
    pub ca_certificate: String,
    pub verify: bool,
    pub cookies: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            path: None,
            ca_certificate: String::new(),
            verify: true,
            cookies: true,
        }
    }
}

impl Preferences {
    pub fn load(path: PathBuf) -> Result<Self, (Self, String)> {
        let default = Self {
            path: Some(path.clone()),
            ..Default::default()
        };
        if !path.exists() {
            return Ok(default);
        }
        let text = fs::read_to_string(&path).map_err(|e| e.to_string());
        match text.and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string())) {
            Ok(value) => Ok(Self {
                ca_certificate: value["caCertificate"].as_str().unwrap_or_default().into(),
                verify: value["verifyTlsCertificates"].as_bool().unwrap_or(true),
                cookies: value["storeCookies"].as_bool().unwrap_or(true),
                ..default
            }),
            Err(e) => Err((
                default,
                format!("Could not read the preferences in {}: {e}", path.display()),
            )),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        if !self.ca_certificate.is_empty() && !Path::new(&self.ca_certificate).is_file() {
            return Err(format!("The file was not found: {}", self.ca_certificate));
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        let value = json!({
            "caCertificate": self.ca_certificate,
            "verifyTlsCertificates": self.verify,
            "storeCookies": self.cookies,
        });
        path.parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(path, format!("{value:#}\n")))
            .map_err(|e| format!("Could not save the preferences: {e}"))
    }

    pub fn tls(&self) -> Tls {
        Tls {
            ca_certificate: Some(&self.ca_certificate)
                .filter(|path| !path.is_empty())
                .map(PathBuf::from),
            insecure: !self.verify,
        }
    }
}

pub struct Editor {
    pub edit: Preferences,
    error: Option<String>,
}

impl Editor {
    pub fn new(preferences: &Preferences) -> Self {
        Self {
            edit: preferences.clone(),
            error: None,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Option<bool> {
        egui::Modal::new(egui::Id::unique("preferences"))
            .show(ctx, |ui| {
                ui.heading("Preferences");
                ui.label("CA certificate (PEM file)");
                ui.add(
                    egui::TextEdit::singleline(&mut self.edit.ca_certificate)
                        .hint_text("/path/to/ca.pem"),
                )
                .accessible_name("CA certificate");
                ui.checkbox(&mut self.edit.verify, "Verify TLS certificates");
                ui.checkbox(&mut self.edit.cookies, "Store and send cookies");
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.horizontal(|ui| {
                    let save = ui.button("Save preferences").clicked();
                    if ui.button("Cancel").clicked() {
                        return Some(false);
                    }
                    if !save {
                        return None;
                    }
                    self.edit.ca_certificate = self.edit.ca_certificate.trim().into();
                    self.error = self.edit.save().err();
                    self.error.is_none().then_some(true)
                })
                .inner
            })
            .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_are_saved_and_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Tern/preferences.json");
        let ca = dir.path().join("ca.pem");
        fs::write(&ca, "").unwrap();
        let mut preferences = Preferences::load(path.clone()).unwrap();
        assert!(preferences.tls().ca_certificate.is_none());
        assert!(!preferences.tls().insecure);
        preferences.ca_certificate = ca.display().to_string();
        preferences.verify = false;
        preferences.cookies = false;
        preferences.save().unwrap();
        let loaded = Preferences::load(path).unwrap();
        assert_eq!(loaded, preferences);
        assert_eq!(loaded.tls().ca_certificate, Some(ca));
        assert!(loaded.tls().insecure);
    }

    #[test]
    fn a_broken_file_keeps_the_checks_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.json");
        for text in ["{", "{\"verifyTlsCertificates\": false"] {
            fs::write(&path, text).unwrap();
            let (preferences, error) = Preferences::load(path.clone()).unwrap_err();
            assert!(preferences.verify);
            assert!(error.starts_with("Could not read the preferences"));
        }
        fs::write(&path, "{\"verifyTlsCertificates\": \"no\"}").unwrap();
        assert!(Preferences::load(path).unwrap().verify);
    }

    #[test]
    fn save_errors_are_shown() {
        assert_eq!(Preferences::default().save(), Ok(()));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        let preferences = Preferences {
            path: Some(file.join("p.json")),
            ..Default::default()
        };
        let error = preferences.save().unwrap_err();
        assert!(error.starts_with("Could not save the preferences"));
    }
}
