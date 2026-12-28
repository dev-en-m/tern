use std::ops::Range;
use std::sync::Arc;

use eframe::egui::text::{CCursor, Galley, LayoutJob, LayoutSection};
use eframe::egui::text_selection::LabelSelectionState;
use eframe::egui::{self, Align, Color32, Key, KeyboardShortcut, Modifiers, Role, Stroke, Ui};

const LIMIT: usize = 1000;
const FIELD_WIDTH: f32 = 180.0;
const MATCH: Color32 = Color32::from_rgba_premultiplied(0x3c, 0x24, 0x08, 0x46);
const CURRENT: Color32 = Color32::from_rgba_premultiplied(0x98, 0x5b, 0x15, 0xb4);

pub fn contains(text: &str, query: &str) -> bool {
    text.to_lowercase().contains(&query.to_lowercase())
}

fn find(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    text.to_ascii_lowercase()
        .match_indices(&query.to_ascii_lowercase())
        .take(LIMIT)
        .map(|(start, found)| start..start + found.len())
        .collect()
}

pub fn plain_job(ui: &Ui, text: &str) -> LayoutJob {
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    LayoutJob::simple(text.into(), font, ui.visuals().text_color(), f32::INFINITY)
}

fn mark(job: &mut LayoutJob, found: &[Range<usize>], current: usize) {
    let mut sections = Vec::new();
    let mut next = 0;
    for section in std::mem::take(&mut job.sections) {
        let end = section.byte_range.end.0;
        let mut start = section.byte_range.start.0;
        let mut push = |range: Range<usize>, background: Option<Color32>| {
            if range.is_empty() {
                return;
            }
            let mut part = LayoutSection {
                byte_range: range.start.into()..range.end.into(),
                ..section.clone()
            };
            if let Some(color) = background {
                part.format.background = color;
            }
            sections.push(part);
        };
        while let Some(range) = found.get(next).filter(|range| range.start < end) {
            let color = if next == current { CURRENT } else { MATCH };
            let from = range.start.max(start);
            let to = range.end.min(end);
            push(start..from, None);
            push(from..to, Some(color));
            start = to;
            if range.end > end {
                break;
            }
            next += 1;
        }
        push(start..end, None);
    }
    job.sections = sections;
}

#[derive(Default)]
pub struct Search {
    query: String,
    searched: Option<(usize, String)>,
    found: Vec<Range<usize>>,
    current: usize,
    scroll: bool,
    source: Option<(Arc<Galley>, usize)>,
    job: LayoutJob,
    galley: Option<Arc<Galley>>,
}

impl Search {
    pub fn shortcut(ui: &Ui) -> bool {
        ui.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::F)))
    }

    fn step(&mut self, back: bool) {
        let count = self.found.len().max(1);
        self.current = (self.current + if back { count - 1 } else { 1 }) % count;
        self.scroll = true;
        self.galley = None;
    }

    fn status(&self) -> String {
        match self.found.len() {
            0 => "No match".into(),
            LIMIT => format!("{} of {LIMIT}+", self.current + 1),
            count => format!("{} of {count}", self.current + 1),
        }
    }

    pub fn bar(&mut self, ui: &mut Ui, focus: bool) {
        let field = ui
            .add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Find")
                    .desired_width(FIELD_WIDTH),
            )
            .on_hover_text("Command+F")
            .accessible_name("Find in response");
        if focus {
            field.request_focus();
        }
        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.step(ui.input(|i| i.modifiers.shift));
            field.request_focus();
        }
        if self.query.is_empty() {
            return;
        }
        ui.label(self.status());
        ui.add_enabled_ui(!self.found.is_empty(), |ui| {
            for (label, back) in [("Previous", true), ("Next", false)] {
                if ui.button(label).clicked() {
                    self.step(back);
                }
            }
        });
    }

    fn layout(&mut self, ui: &Ui, view: usize, make: impl FnOnce(&Ui) -> LayoutJob) -> Arc<Galley> {
        let probe = plain_job(ui, " ");
        let probe = ui.fonts_mut(|fonts| fonts.layout_job(probe));
        let known =
            |(old, shown): &(Arc<Galley>, usize)| *shown == view && Arc::ptr_eq(old, &probe);
        if !self.source.as_ref().is_some_and(known) {
            self.job = make(ui);
            self.source = Some((probe, view));
            self.galley = None;
        }
        let search = (view, self.query.clone());
        if self.searched.as_ref() != Some(&search) {
            self.found = find(&self.job.text, &self.query);
            self.current = 0;
            self.scroll = !self.found.is_empty();
            self.searched = Some(search);
            self.galley = None;
            ui.ctx().request_repaint();
        }
        let Self {
            galley,
            job,
            found,
            current,
            ..
        } = self;
        galley
            .get_or_insert_with(|| {
                let mut job = job.clone();
                if !found.is_empty() {
                    mark(&mut job, found, *current);
                }
                ui.fonts_mut(|fonts| fonts.layout_job(job))
            })
            .clone()
    }

    pub fn text(&mut self, ui: &mut Ui, view: usize, make: impl FnOnce(&Ui) -> LayoutJob) {
        let galley = self.layout(ui, view, make);
        let label = egui::Label::new(galley).selectable(true);
        let (position, galley, response) = label.layout_in_ui(ui);
        response
            .widget_info(|| egui::WidgetInfo::labeled(Role::Label, ui.is_enabled(), galley.text()));
        if let (true, Some(range)) = (
            std::mem::take(&mut self.scroll),
            self.found.get(self.current),
        ) {
            let start = galley.text()[..range.start].chars().count();
            let place = galley.pos_from_cursor(CCursor::new(start));
            ui.scroll_to_rect(place.translate(position.to_vec2()), Some(Align::Center));
        }
        let color = ui.visuals().text_color();
        LabelSelectionState::label_text_selection(
            ui,
            &response,
            position,
            galley,
            color,
            Stroke::NONE,
        );
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;

    use super::*;

    fn pieces(found: &[Range<usize>], current: usize) -> Vec<(Range<usize>, Color32)> {
        let mut job = LayoutJob::default();
        for (text, italics) in [("abc", false), ("def", true), ("ghi", false)] {
            let format = egui::TextFormat {
                italics,
                ..Default::default()
            };
            job.append(text, 0.0, format);
        }
        mark(&mut job, found, current);
        job.sections
            .into_iter()
            .map(|s| {
                let range = s.byte_range.start.0..s.byte_range.end.0;
                (range, s.format.background)
            })
            .collect()
    }

    #[test]
    fn find_ignores_the_case_and_has_a_limit() {
        assert_eq!(find("Aa ä a", "a"), [0..1, 1..2, 6..7]);
        assert_eq!(find("ä Ä", "ä").len(), 1);
        assert!(find("abc", "").is_empty());
        assert_eq!(find(&"a".repeat(5000), "a").len(), LIMIT);
        assert!(contains("Größe", "GRÖ"));
    }

    #[test]
    fn matches_split_the_colored_parts() {
        let none = Color32::TRANSPARENT;
        assert_eq!(
            pieces(&[1..2, 2..7], 0),
            [
                (0..1, none),
                (1..2, CURRENT),
                (2..3, MATCH),
                (3..6, MATCH),
                (6..7, MATCH),
                (7..9, none),
            ]
        );
        assert_eq!(pieces(&[], 0).len(), 3);
        assert_eq!(pieces(&[3..6, 8..9], 0)[1], (3..6, CURRENT));
    }

    #[test]
    fn a_layout_is_made_again_only_after_a_change() {
        let mut harness = Harness::new_ui_state(
            |ui, (search, view, made): &mut (Search, usize, usize)| {
                search.text(ui, *view, |ui| {
                    *made += 1;
                    plain_job(ui, "one two one")
                });
            },
            (Search::default(), 0, 0),
        );
        harness.ctx.set_theme(egui::Theme::Dark);
        harness.run();
        let galley = |harness: &Harness<'_, (Search, usize, usize)>| {
            harness.state().0.galley.clone().unwrap()
        };
        let made = |harness: &Harness<'_, (Search, usize, usize)>| harness.state().2;
        let first = galley(&harness);
        let count = made(&harness);
        harness.run_steps(3);
        assert!(Arc::ptr_eq(&first, &galley(&harness)));

        harness.state_mut().0.query = "one".into();
        harness.run();
        let marked = galley(&harness);
        assert_eq!(marked.job.sections[0].format.background, CURRENT);
        harness.state_mut().0.step(false);
        harness.run();
        let next = galley(&harness);
        assert_eq!(next.job.sections[0].format.background, MATCH);
        assert_eq!(made(&harness), count);

        harness.state_mut().1 = 1;
        harness.run();
        assert_eq!(made(&harness), count + 1);

        let color = |galley: Arc<Galley>| galley.job.sections[0].format.color;
        let before = color(galley(&harness));
        harness.ctx.set_theme(egui::Theme::Light);
        harness.run();
        assert_ne!(color(galley(&harness)), before);

        let count = made(&harness);
        harness.ctx.all_styles_mut(|style| {
            let options = &mut style.visuals.text_options;
            options.subpixel_binning = !options.subpixel_binning;
        });
        harness.run();
        assert_eq!(made(&harness), count + 1);
    }
}
