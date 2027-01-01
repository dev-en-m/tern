use std::fs;
use std::io::Cursor;
use std::path::Path;

use collection::json_text;
use eframe::egui;
use engine::Response;
use image::{ImageFormat, ImageReader, Limits};
use serde_json::Value;

const SIDE_LIMIT: u32 = 16384;
const MEMORY_LIMIT: u64 = 256 * 1024 * 1024;
const SHOWN_SIDE: u32 = 2048;
const ROW_LIMIT: usize = 500;

pub struct Picture {
    image: egui::ColorImage,
    size: [u32; 2],
    texture: Option<egui::TextureHandle>,
}

fn decode(body: &[u8], format: ImageFormat) -> Result<Picture, image::ImageError> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(SIDE_LIMIT);
    limits.max_image_height = Some(SIDE_LIMIT);
    limits.max_alloc = Some(MEMORY_LIMIT);
    let mut reader = ImageReader::with_format(Cursor::new(body), format);
    reader.limits(limits);
    let mut image = reader.decode()?;
    let size = [image.width(), image.height()];
    if size[0].max(size[1]) > SHOWN_SIDE {
        image = image.thumbnail(SHOWN_SIDE, SHOWN_SIDE);
    }
    let image = image.to_rgba8();
    let shown = [image.width() as usize, image.height() as usize];
    Ok(Picture {
        image: egui::ColorImage::from_rgba_unmultiplied(shown, image.as_raw()),
        size,
        texture: None,
    })
}

pub fn picture(response: &Response) -> Option<Result<Picture, String>> {
    let content = response.content_type.as_deref().unwrap_or_default();
    if !content.is_empty()
        && !content.starts_with("image/")
        && !content.starts_with("application/octet-stream")
    {
        return None;
    }
    let format = image::guess_format(&response.body).ok()?;
    let known = [
        ImageFormat::Gif,
        ImageFormat::Ico,
        ImageFormat::Jpeg,
        ImageFormat::Png,
        ImageFormat::WebP,
    ];
    if !known.contains(&format) {
        return None;
    }
    let picture = decode(&response.body, format);
    Some(picture.map_err(|e| format!("The image cannot be shown: {e}")))
}

impl Picture {
    pub fn show(&mut self, ui: &mut egui::Ui, room: egui::Vec2) {
        let [width, height] = self.size;
        ui.weak(format!("{width} × {height} pixels"));
        let texture = self.texture.get_or_insert_with(|| {
            let options = egui::TextureOptions::LINEAR;
            ui.load_texture("response", self.image.clone(), options)
        });
        let size = egui::vec2(width as f32, height as f32);
        let scale = (room / size).min_elem().clamp(0.05, 1.0);
        let image = egui::Image::new((texture.id(), size * scale));
        ui.add(image.alt_text("Response image"));
    }
}

pub fn is_page(response: &Response) -> bool {
    match response.content_type.as_deref() {
        Some(content) => content.contains("html") || content.contains("svg"),
        None => {
            let start = &response.body[..response.body.len().min(100)];
            let start = String::from_utf8_lossy(start).trim_start().to_lowercase();
            start.starts_with("<!doctype html") || start.starts_with("<html")
        }
    }
}

pub fn page(content: &str, address: &str) -> String {
    let quoted = |text: &str| text.replace('&', "&amp;").replace('"', "&quot;");
    let base = match address {
        "" => String::new(),
        address => format!("<base href=\"{}\">", quoted(address)),
    };
    let content = quoted(&format!("<!doctype html>{base}{content}"));
    format!(
        "<!doctype html>\n<meta charset=\"utf-8\">\n<title>Tern</title>\n<style>html, body, iframe {{ margin: 0; width: 100%; height: 100%; border: 0; display: block; }}</style>\n<iframe sandbox=\"allow-scripts\" srcdoc=\"{content}\"></iframe>\n"
    )
}

pub fn open(ctx: &egui::Context, page: &str, folder: &Path) -> Result<(), String> {
    let path = folder.join("tern-preview.html");
    fs::write(&path, page).map_err(|e| format!("Could not write the page: {e}"))?;
    ctx.open_url(egui::OpenUrl::new_tab(format!("file://{}", path.display())));
    Ok(())
}

fn cell(row: &Value, key: &str) -> String {
    let value = row.get(key).cloned().unwrap_or_else(|| {
        let mut keys = key.split('.');
        let found = keys.try_fold(row, |value, key| value.get(key));
        found.cloned().unwrap_or_default()
    });
    match value {
        Value::Null => String::new(),
        value => json_text(&value),
    }
}

fn table(ui: &mut egui::Ui, index: usize, props: &Value) {
    let list = |name: &str| props[name].as_array();
    let (Some(rows), Some(columns)) = (list("rowData"), list("columnDefinitions")) else {
        let message = "The table needs the lists rowData and columnDefinitions.";
        ui.colored_label(ui.visuals().error_fg_color, message);
        return;
    };
    let text = |column: &Value, names: &[&str]| {
        let mut values = names.iter().filter_map(|name| column[name].as_str());
        values.next().unwrap_or_default().to_string()
    };
    let keys: Vec<String> = columns
        .iter()
        .map(|column| text(column, &["field", "accessorKey", "id"]))
        .collect();
    egui::Grid::new(("visual", index))
        .striped(true)
        .show(ui, |ui| {
            for (column, key) in columns.iter().zip(&keys) {
                ui.strong(match text(column, &["headerName", "header"]) {
                    title if title.is_empty() => key.clone(),
                    title => title,
                });
            }
            ui.end_row();
            for row in rows.iter().take(ROW_LIMIT) {
                for key in &keys {
                    ui.label(cell(row, key));
                }
                ui.end_row();
            }
        });
    if rows.len() > ROW_LIMIT {
        ui.weak(format!(
            "Showing the first {ROW_LIMIT} of {} rows.",
            rows.len()
        ));
    }
}

pub fn visuals(ui: &mut egui::Ui, visuals: &[Value]) -> Option<String> {
    let mut opened = None;
    for (i, visual) in visuals.iter().enumerate() {
        let data = &visual["data"];
        let name = data["name"].as_str().unwrap_or_default();
        ui.push_id(i, |ui| {
            if !name.is_empty() {
                ui.strong(name);
            }
            match data["content"].as_str() {
                Some(content) if visual["type"] == "html" => {
                    if ui.button("Open page in browser").clicked() {
                        opened = Some(page(content, ""));
                    }
                }
                _ => table(ui, i, &data["props"]),
            }
            ui.separator();
        });
    }
    opened
}
