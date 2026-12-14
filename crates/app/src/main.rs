mod app;
mod editor;
mod response;
mod tree;

fn main() -> eframe::Result {
    eframe::run_native(
        "Tern",
        eframe::NativeOptions::default(),
        Box::new(|_| Ok(Box::new(app::App::default()))),
    )
}
