use std::path::PathBuf;
use std::time::Duration;

use eframe::egui;
use runner::{BODY_LIMIT, Exchange, Source};

use crate::response::{format_duration, format_size, status_color};

pub const LIMIT: usize = 200;

pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub exchange: Exchange,
}

pub fn add(history: &mut Vec<Entry>, path: PathBuf, name: String, exchanges: Vec<Exchange>) {
    history.extend(exchanges.into_iter().map(|exchange| Entry {
        path: path.clone(),
        name: name.clone(),
        exchange,
    }));
    history.drain(..history.len().saturating_sub(LIMIT));
}

fn age(time: Duration) -> String {
    match time.as_secs() {
        seconds @ 0..60 => format!("{seconds} s ago"),
        seconds @ 60..3600 => format!("{} min ago", seconds / 60),
        seconds => format!("{} h ago", seconds / 3600),
    }
}

fn message(ui: &mut egui::Ui, title: &str, headers: &[(String, String)], body: &[u8]) {
    ui.strong(title);
    for (name, value) in headers {
        ui.monospace(format!("{name}: {value}"));
    }
    if body.is_empty() {
        ui.weak("No body");
        return;
    }
    ui.monospace(String::from_utf8_lossy(body));
    if body.len() >= BODY_LIMIT {
        ui.weak("Showing the first 64 KB.");
    }
}

pub fn list<'a>(
    ui: &mut egui::Ui,
    entries: impl DoubleEndedIterator<Item = &'a Entry>,
    all: bool,
) -> Option<PathBuf> {
    let mut open = None;
    for entry in entries.rev() {
        let Exchange {
            time,
            source,
            sent,
            result,
        } = &entry.exchange;
        let (status, color) = match result {
            Ok(r) => (format!("{} {}", r.status, r.status_text), r.status),
            Err(_) => ("Failed".into(), 0),
        };
        let mut title = format!(
            "{} · {} {} · {}",
            status.trim(),
            sent.method,
            sent.url,
            age(time.elapsed().unwrap_or_default())
        );
        if all {
            title = format!("{title} · {}", entry.name);
        }
        title.push_str(match source {
            Source::Request => "",
            Source::Before => " · script before the request",
            Source::After => " · script after the request",
        });
        let title = egui::RichText::new(title).color(status_color(color));
        egui::CollapsingHeader::new(title)
            .id_salt((time, &sent.url))
            .show(ui, |ui| {
                if all && ui.button("Open request").clicked() {
                    open = Some(entry.path.clone());
                }
                message(ui, "Sent request", &sent.headers, &sent.body);
                ui.separator();
                match result {
                    Ok(response) => {
                        ui.label(format!(
                            "{} · {}",
                            format_duration(response.duration),
                            format_size(response.size_bytes)
                        ));
                        message(ui, "Received response", &response.headers, &response.body);
                    }
                    Err(error) => {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                }
            });
    }
    open
}

pub fn window(ctx: &egui::Context, history: &mut Vec<Entry>, open: &mut bool) -> Option<PathBuf> {
    egui::Window::new("Request history")
        .collapsible(false)
        .default_pos([80.0, 80.0])
        .default_width(620.0)
        .open(open)
        .show(ctx, |ui| {
            if history.is_empty() {
                ui.weak("No requests. Tern keeps the sent requests until you close it.");
                return None;
            }
            let request = egui::ScrollArea::both()
                .max_height(400.0)
                .show(ui, |ui| list(ui, history.iter(), true))
                .inner;
            if ui.button("Clear history").clicked() {
                history.clear();
            }
            request
        })
        .and_then(|r| r.inner)
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_have_one_unit() {
        for (seconds, text) in [(5, "5 s ago"), (125, "2 min ago"), (7300, "2 h ago")] {
            assert_eq!(age(Duration::from_secs(seconds)), text);
        }
    }
}
