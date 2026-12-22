mod app;
mod editor;
mod env_editor;
mod keychain;
mod pipeline;
mod response;
mod runner;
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
        Box::new(|_| Ok(Box::new(app::App::with_store(Box::new(keychain::Keychain))))),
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
