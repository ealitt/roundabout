//! While it works: the points as they come in, how far it is, and a way to stop.
use super::{theme, App};
use eframe::egui::{self, vec2, RichText, Ui};
use roundabout_engine::pipeline::{overall, STEPS};

impl App {
    pub(super) fn building_screen(&mut self, ui: &mut Ui) {
        let p = theme::paint(ui);
        self.side("steps").exact_size(340.0).frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin { left: 20, right: 12, top: 16, bottom: 12 })).show(ui, |ui| {
            let Some(r) = &mut self.run else { return };
            let done = overall(r.step, r.inside);
            theme::heading(ui, if r.stopping { "Stopping" } else { "Building your model" });
            ui.add(egui::ProgressBar::new(done).desired_height(8.0).fill(p.mat));
            let t = r.begun.elapsed().as_secs();
            theme::soft(ui, format!("{:.0}%, {}:{:02} so far", done * 100.0, t / 60, t % 60));
            ui.add_space(8.0);
            // Stop stays in sight, however low the window is.
            egui::Panel::bottom("stop").show_separator_line(false).frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin { top: 8, ..Default::default() })).show(ui, |ui| {
                if theme::with_icon(ui, "stop", if r.stopping { "Stopping" } else { "Stop" }).clicked() {
                    r.stopping = true;
                    r.job.cancel();
                }
            });
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                let now = STEPS.iter().position(|s| s.0 == r.step).unwrap_or(0);
                for (i, (id, _, label)) in STEPS.iter().enumerate() {
                    if *id == "flatten" || (*id == "cutout" && !r.with_cut) {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().interact_size.y = 22.0;
                        let (rect, _) = ui.allocate_exact_size(vec2(16.0, 22.0), egui::Sense::hover());
                        let c = rect.center();
                        if i < now {
                            ui.painter().line_segment([c + vec2(-4.0, 0.0), c + vec2(-1.0, 3.5)], egui::Stroke::new(2.0, p.mat));
                            ui.painter().line_segment([c + vec2(-1.0, 3.5), c + vec2(5.0, -4.0)], egui::Stroke::new(2.0, p.mat));
                        } else {
                            ui.painter().circle(c, 4.0, if i == now { p.mat } else { p.panel }, egui::Stroke::new(1.5, if i == now { p.mat } else { p.line }));
                        }
                        ui.label(RichText::new(*label).color(if i <= now { p.ink } else { p.soft }).font(if i == now { egui::FontId::new(15.0, theme::strong()) } else { egui::FontId::proportional(15.0) }));
                    });
                    if i == now && !r.note.is_empty() {
                        ui.horizontal(|ui| {
                            ui.add_space(24.0);
                            theme::soft(ui, r.note.clone());
                        });
                    }
                }
            });
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.stage)).show(ui, |ui| {
            let size = ui.available_size();
            match &mut self.view {
                Some(v) if !v.empty() => {
                    v.ui(ui, size, "The points found so far");
                }
                _ => {
                    ui.centered_and_justified(|ui| ui.label(RichText::new("The object appears here as soon as the first pictures are placed").color(p.soft)));
                }
            }
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    }
}
