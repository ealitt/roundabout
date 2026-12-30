//! The log along the bottom, like a terminal: dark in both looks, newest line last.
use super::{theme, App};
use eframe::egui::{self, Color32, FontId, RichText, Ui};
use roundabout_engine::log;

const BACK: Color32 = Color32::from_rgb(0x0e, 0x14, 0x13);
const TEXT: Color32 = Color32::from_rgb(0xc6, 0xd4, 0xd0);
const FAINT: Color32 = Color32::from_rgb(0x7f, 0x91, 0x8c);
const LOUD: Color32 = Color32::from_rgb(0xf5, 0xb5, 0x4a);

impl App {
    pub(super) fn log_panel(&mut self, ui: &mut Ui) {
        if !self.prefs.log {
            return;
        }
        egui::Panel::bottom("log").resizable(true).default_size(210.0).min_size(110.0).max_size(ui.available_height() * 0.7).frame(egui::Frame::new().fill(BACK).inner_margin(egui::Margin { left: 16, right: 8, top: 6, bottom: 6 })).show(ui, |ui| {
            // Its buttons take the dark look, whatever the rest of the window has.
            ui.set_style(ui.ctx().style_of(egui::Theme::Dark));
            ui.horizontal(|ui| {
                ui.label(RichText::new("Log").font(FontId::new(14.0, theme::strong())).color(TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if theme::icon(ui, "close", "Close the log", false).clicked() {
                        self.prefs.log = false;
                        self.prefs.write();
                    }
                    if theme::icon(ui, "trash", "Clear what is shown", false).clicked() {
                        log::clear();
                    }
                    if theme::icon(ui, "folder", "Show the log file", false).clicked() {
                        reveal(&log::path());
                    }
                    if theme::icon(ui, "copy", "Copy the log", false).clicked() {
                        ui.ctx().copy_text(log::tail(usize::MAX).join("\n"));
                    }
                });
            });
            if self.shown.0 != log::count() {
                self.shown = (log::count(), log::tail(usize::MAX));
            }
            let lines = &self.shown.1;
            ui.spacing_mut().item_spacing.y = 1.0;
            egui::ScrollArea::both().stick_to_bottom(true).auto_shrink(false).show_rows(ui, 16.0, lines.len(), |ui, rows| {
                for l in &lines[rows] {
                    let (time, rest) = l.split_at(l.find("  ").unwrap_or(0));
                    let first = rest.split([':', ' ']).find(|w| !w.is_empty()).unwrap_or("");
                    let loud = first.len() > 2 && first.chars().all(|c| c.is_ascii_uppercase()) || rest.contains("FAILED");
                    let mut job = egui::text::LayoutJob::default();
                    let mut put = |t: &str, color| job.append(t, 0.0, egui::TextFormat { font_id: FontId::monospace(12.0), color, ..Default::default() });
                    put(time, FAINT);
                    put(rest, if loud { LOUD } else { TEXT });
                    ui.add(egui::Label::new(job).extend());
                }
            });
        });
        // Lines come from work beside the window.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(400));
    }
}

/// Shows a file in the computer's own file window.
fn reveal(p: &std::path::Path) {
    let mut c = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(p);
        c
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("explorer");
        c.arg(format!("/select,{}", p.display()));
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(p.parent().unwrap_or(p));
        c
    };
    if let Err(e) = c.spawn() {
        log::note(format!("The file window did not open: {e}. The log is at {}", p.display()));
    }
}
