//! The first screen: bring something in, or go back to an earlier scan.
use super::{theme, App, Msg};
use crate::examples;
use eframe::egui::{self, vec2, RichText, Sense, Stroke, Ui};

pub fn ask_files(app: &App, video: bool) {
    app.aside(move |p| {
        let d = rfd::FileDialog::new();
        let d = if video { d.set_title("Choose a video").add_filter("Videos", &["mp4", "mov", "m4v", "webm", "mkv", "avi"]) } else { d.set_title("Choose photos").add_filter("Photos", &["jpg", "jpeg", "png", "heic", "heif", "tif", "tiff", "webp", "bmp"]) };
        if let Some(f) = d.pick_files() {
            p.send(Msg::Files(f));
        }
    });
}
pub fn ask_folder(app: &App) {
    app.aside(|p| {
        if let Some(f) = rfd::FileDialog::new().set_title("Choose a folder of photos").pick_folder() {
            p.send(Msg::Files(vec![f]));
        }
    });
}

impl App {
    pub(super) fn add_screen(&mut self, ui: &mut Ui) {
        let p = theme::paint(ui);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.page)).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let wide = (ui.available_width() - 48.0).min(880.0);
                ui.vertical_centered(|ui| {
                    ui.set_width(wide);
                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        ui.add_space(32.0);
                        theme::title(ui, "Turn photos of a small object into a 3D model");
                        ui.label(RichText::new("Everything runs on this computer. Your photos are not uploaded.").color(p.soft));
                        ui.add_space(12.0);
                        let over = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
                        egui::Frame::new().fill(if over { p.wash } else { p.panel }).stroke(Stroke::new(if over { 2.0 } else { 1.0 }, if over { p.mat } else { p.line })).corner_radius(12).inner_margin(28).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.vertical_centered(|ui| {
                                theme::heading(ui, "Drop photos or a video here");
                                ui.add_space(4.0);
                                let gap = ((ui.available_width() - 540.0) / 2.0).max(0.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(gap);
                                    if theme::big(ui, "photo", "Choose photos", true).clicked() {
                                        ask_files(self, false);
                                    }
                                    if theme::big(ui, "folder", "Choose a folder", false).clicked() {
                                        ask_folder(self);
                                    }
                                    if theme::big(ui, "video", "Choose a video", false).clicked() {
                                        ask_files(self, true);
                                    }
                                });
                                ui.add_space(4.0);
                                theme::soft(ui, "30 to 80 photos, or one slow video of about a minute, all the way around the object");
                            });
                        });
                        ui.add_space(24.0);
                        if !self.library.is_empty() {
                            self.recent(ui);
                            ui.add_space(24.0);
                        }
                        self.examples(ui);
                        if self.library.is_empty() {
                            ui.add_space(24.0);
                            self.tips(ui);
                        }
                        ui.add_space(32.0);
                    });
                });
            });
        });
    }
    fn examples(&mut self, ui: &mut Ui) {
        let all = examples::all();
        if all.is_empty() {
            return;
        }
        let p = theme::paint(ui);
        theme::heading(ui, "Try it with a real scan");
        theme::soft(ui, "Pick one to load it, then press Create model.");
        ui.add_space(4.0);
        let across = ((ui.available_width() + 12.0) / 260.0).floor().max(2.0);
        let w = (ui.available_width() + 12.0) / across - 12.5;
        let tall = w * 0.62;
        let mut go = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
            ui.horizontal_wrapped(|ui| {
                for e in all {
                    let (rect, r) = ui.allocate_exact_size(vec2(w, tall + 96.0), Sense::click());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Load the example {}", e.name)));
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let hot = r.hovered() || r.has_focus();
                    ui.painter().rect(rect, 10, if hot { p.hover } else { p.panel }, Stroke::new(if hot { 1.5 } else { 1.0 }, if hot { p.mat } else { p.line }), egui::StrokeKind::Inside);
                    let pic = egui::Rect::from_min_size(rect.min + vec2(1.0, 1.0), vec2(w - 2.0, tall));
                    match self.covers.get(&format!("example {}", e.id)) {
                        Some(t) => {
                            let s = t.resolution_vec2();
                            let k = (pic.width() / s.x).max(pic.height() / s.y);
                            let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), vec2(pic.width() / (s.x * k), pic.height() / (s.y * k)));
                            egui::Image::new((t.id(), pic.size())).uv(uv).corner_radius(9).paint_at(ui, pic);
                        }
                        None => {
                            ui.painter().rect_filled(pic, 9, p.stage);
                        }
                    }
                    let mut y = tall + 8.0;
                    for (t, size, heavy, rows) in [(e.name.clone(), 14.5, true, 1), (e.about().to_string(), 12.5, false, 2), (format!("By {}. {}", e.credit.by, e.credit.license), 11.5, false, 1)] {
                        let font = if heavy { egui::FontId::new(size, theme::strong()) } else { egui::FontId::proportional(size) };
                        let mut job = egui::text::LayoutJob::simple(t, font, if heavy { p.ink } else { p.soft }, w - 20.0);
                        job.wrap.max_rows = rows;
                        let g = ui.painter().layout_job(job);
                        let h = g.size().y;
                        ui.painter().galley(rect.min + vec2(10.0, y), g, p.ink);
                        y += h + 3.0;
                    }
                    let c = &e.credit;
                    let r = r.on_hover_text(format!("{} by {}. {}. {}.\n{}", c.title, c.by, c.license, c.changes, c.source)).on_hover_cursor(egui::CursorIcon::PointingHand);
                    if r.clicked() {
                        go = Some(e);
                    }
                }
            });
        });
        if let Some(e) = go {
            match e.files() {
                Ok(f) => self.add(f),
                Err(e) => self.sorry("This example could not be opened", super::in_words(&e)),
            }
        }
    }
    fn tips(&mut self, ui: &mut Ui) {
        theme::heading(ui, "Photos that work");
        for (a, b) in [("Go all the way around", "Two circles: one level with the object, one looking down at it."), ("Overlap", "Move a small step at a time, and keep the whole object in view."), ("Give it something to hold on to", "Stand it on newspaper or a patterned cloth, in even light. Leave it still.")] {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(a).font(egui::FontId::new(15.0, theme::strong())));
                ui.label(RichText::new(b).color(theme::paint(ui).soft));
            });
        }
    }
    fn recent(&mut self, ui: &mut Ui) {
        theme::heading(ui, "Your scans");
        let p = theme::paint(ui);
        let across = ((ui.available_width() + 12.0) / 180.0).floor().max(2.0);
        let w = (ui.available_width() + 12.0) / across - 12.5;
        let mut open = None;
        let mut delete = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
            ui.horizontal_wrapped(|ui| {
                for e in &self.library {
                    let (rect, r) = ui.allocate_exact_size(vec2(w, w + 54.0), Sense::click());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Open {}", e.name)));
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let hot = r.hovered() || r.has_focus();
                    ui.painter().rect(rect, 10, if hot { p.hover } else { p.panel }, Stroke::new(if hot { 1.5 } else { 1.0 }, if hot { p.mat } else { p.line }), egui::StrokeKind::Inside);
                    let pic = egui::Rect::from_min_size(rect.min + vec2(1.0, 1.0), vec2(w - 2.0, w - 2.0));
                    match self.covers.get(&e.id) {
                        Some(t) => egui::Image::new((t.id(), pic.size())).corner_radius(9).paint_at(ui, pic),
                        None => {
                            ui.painter().rect_filled(pic, 9, p.stage);
                        }
                    }
                    let text = |ui: &Ui, y: f32, t: String, size: f32, heavy: bool| {
                        let font = if heavy { egui::FontId::new(size, theme::strong()) } else { egui::FontId::proportional(size) };
                        let mut job = egui::text::LayoutJob::simple_singleline(t, font, if heavy { p.ink } else { p.soft });
                        job.wrap = egui::text::TextWrapping::truncate_at_width(w - 20.0);
                        let g = ui.painter().layout_job(job);
                        ui.painter().galley(rect.min + vec2(10.0, w + y), g, p.ink);
                    };
                    text(ui, 7.0, e.name.clone(), 14.5, true);
                    let level = roundabout_engine::quality::LEVELS.iter().find(|l| l.id == e.facts.quality).map_or("", |l| l.label);
                    text(ui, 28.0, format!("{level}, {} triangles", count(e.facts.triangles)), 12.5, false);
                    if r.clicked() {
                        open = Some(e.id.clone());
                    }
                    r.context_menu(|ui| {
                        if ui.button("Delete…").clicked() {
                            delete = Some(e.id.clone());
                            ui.close();
                        }
                    });
                }
            });
        });
        theme::soft(ui, "Right-click a scan to delete it, or open Storage to delete them all.");
        if let Some(id) = open {
            self.open_scan(&id);
        }
        if delete.is_some() {
            self.ask_delete = delete;
        }
    }
}
/// 12,345,678
pub fn count(n: usize) -> String {
    let s = n.to_string();
    s.as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join(",")
}
