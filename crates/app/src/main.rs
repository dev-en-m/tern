mod app;
mod code_window;
mod details;
mod editor;
mod env_editor;
mod env_manager;
mod examples;
mod history;
mod item_settings;
mod network;
mod preferences;
mod preview;
mod response;
mod run_window;
mod search;
mod tree;

fn options() -> eframe::NativeOptions {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .expect("icon.png is a valid PNG");
    eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_icon(icon),
        ..Default::default()
    }
}

fn main() -> eframe::Result {
    eframe::run_native(
        "Tern",
        options(),
        Box::new(|_| {
            let app = app::App::with_store(Box::new(runner::Keychain));
            Ok(Box::new(match std::env::home_dir() {
                Some(home) => {
                    let folder = home.join("Library/Application Support/Tern");
                    app.with_session(folder.join("session.json"))
                        .with_preferences(folder.join("preferences.json"))
                }
                None => app,
            }))
        }),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn window_has_bird_icon() {
        let icon = super::options().viewport.icon.unwrap();
        assert_eq!((icon.width, icon.height), (512, 512));
    }
}
