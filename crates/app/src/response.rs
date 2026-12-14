use std::time::Duration;

use eframe::egui::{self, Color32};
use engine::{EngineError, Response};

pub fn format_size(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

pub fn format_duration(duration: Duration) -> String {
    match duration.as_millis() {
        0..1000 => format!("{} ms", duration.as_millis()),
        _ => format!("{:.2} s", duration.as_secs_f64()),
    }
}

pub fn status_line(response: &Response) -> String {
    format!(
        "{} {} · {} · {}",
        response.status,
        response.status_text,
        format_duration(response.duration),
        format_size(response.size_bytes)
    )
    .replace("  ·", " ·")
}

pub fn status_color(status: u16) -> Color32 {
    match status {
        200..300 => Color32::from_rgb(0x2e, 0xa0, 0x43),
        300..500 => Color32::from_rgb(0xd9, 0x82, 0x1e),
        _ => Color32::from_rgb(0xd0, 0x3b, 0x3b),
    }
}

pub fn show(ui: &mut egui::Ui, response: &Result<Response, EngineError>) {
    match response {
        Ok(response) => {
            ui.colored_label(status_color(response.status), status_line(response));
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.monospace(String::from_utf8_lossy(&response.body));
            });
        }
        Err(error) => {
            ui.colored_label(status_color(0), error.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(status: u16, status_text: &str) -> Response {
        Response {
            status,
            status_text: status_text.into(),
            duration: Duration::from_millis(142),
            size_bytes: 3277,
            headers: Vec::new(),
            body: Vec::new(),
            content_type: None,
        }
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(3277), "3.2 KB");
        assert_eq!(format_size(5 * 1_048_576), "5.0 MB");
    }

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration(Duration::from_millis(142)), "142 ms");
        assert_eq!(format_duration(Duration::from_millis(1240)), "1.24 s");
    }

    #[test]
    fn status_line_has_status_time_and_size() {
        assert_eq!(
            status_line(&response(200, "OK")),
            "200 OK · 142 ms · 3.2 KB"
        );
        assert_eq!(status_line(&response(599, "")), "599 · 142 ms · 3.2 KB");
    }

    #[test]
    fn status_colors() {
        assert_eq!(status_color(204), status_color(200));
        assert_eq!(status_color(301), status_color(404));
        assert_ne!(status_color(200), status_color(404));
        assert_eq!(status_color(500), status_color(0));
        assert_ne!(status_color(404), status_color(500));
    }
}
