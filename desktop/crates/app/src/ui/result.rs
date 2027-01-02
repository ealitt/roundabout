//! The finished model: look at it, give it its size, take it along.
use super::{add::count, in_words, theme, App, Msg};
use eframe::egui::{self, vec2, RichText, Ui};
use roundabout_engine::clean::{self, Faces};
use roundabout_engine::export::{self, FORMATS};
use roundabout_engine::model::{Edits, Scan};
use roundabout_engine::quality::LEVELS;

fn copy(s: &Scan) -> Scan {
    Scan { solid: s.solid.clone(), wrapped: s.wrapped.clone(), cleaned: s.cleaned.clone(), eyes: vec![], facts: s.facts.clone(), edits: s.edits, points: s.points.clone() }
}

impl App {
    pub(super) fn model_screen(&mut self, ui: &mut Ui) {
        let p = theme::paint(ui);
        self.side("model").exact_size(360.0).frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin { left: 20, right: 8, top: 16, bottom: 0 })).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.set_width(ui.available_width() - 14.0);
                self.model_panel(ui);
                ui.add_space(20.0);
            });
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.stage)).show(ui, |ui| {
            let size = ui.available_size();
            let Some(v) = &mut self.view else {
                ui.centered_and_justified(|ui| ui.label("This computer can't show 3D here. Export still works."));
                return;
            };
            let r = v.ui(ui, size, "3D model. Drag to turn it, scroll to come closer");
            if v.missing {
                let font = egui::FontId::proportional(15.0);
                let g = ui.painter().layout("The graphics card has no room to show all of this model. The model itself is whole, and Export writes all of it.".into(), font, p.ink, 380.0);
                let at = egui::Rect::from_center_size(r.rect.center(), g.size() + vec2(32.0, 24.0));
                ui.painter().rect_filled(at, 8, p.panel);
                ui.painter().galley(at.min + vec2(16.0, 12.0), g, p.ink);
            }
            let corner = r.rect.left_top() + vec2(16.0, 16.0);
            egui::Area::new(egui::Id::unique("over")).fixed_pos(corner).order(egui::Order::Middle).show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    let (icon, word) = if v.shape_only { ("color", "Show color") } else { ("cube", "Show shape only") };
                    if theme::with_icon(ui, icon, word).clicked() {
                        v.shape_only = !v.shape_only;
                        v.redraw();
                    }
                    if v.has_edges() && theme::with_icon(ui, "mesh", if v.faces { "Hide the faces" } else { "Show the faces" }).clicked() {
                        v.faces = !v.faces;
                        v.redraw();
                    }
                    if theme::with_icon(ui, if v.turning { "stop" } else { "turn" }, if v.turning { "Stop turning" } else { "Turn slowly" }).clicked() {
                        v.turning = !v.turning;
                    }
                });
            });
        });
    }

    fn model_panel(&mut self, ui: &mut Ui) {
        let p = theme::paint(ui);
        self.depth_switch(ui);
        let advanced = self.prefs.advanced;
        let Some(o) = &mut self.open else { return };
        let mut edited = false;
        ui.add_space(4.0);
        let r = ui.add(egui::TextEdit::singleline(&mut o.entry.name).font(egui::FontId::new(19.0, theme::strong())).desired_width(f32::INFINITY).margin(vec2(8.0, 6.0)));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Name"));
        edited |= r.lost_focus();
        let f = &o.entry.facts;
        let level = LEVELS.iter().find(|l| l.id == f.quality).map_or("", |l| l.label);
        theme::soft(ui, format!("{level} quality, {} triangles, {} of {} pictures placed, built in {}", count(f.triangles), f.placed, f.used, spent(f.seconds)));
        let mut notes: Vec<String> = vec![];
        if f.shell {
            notes.push("Large parts were never seen, so this is a hollow wall and not a solid. Photos of the missing sides fix it.".into());
        } else if !f.closed {
            notes.push("The surface has small gaps. Most slicers close them.".into());
        }
        notes.extend(f.unseen());
        if f.moved {
            notes.push(roundabout_engine::model::MOVED.into());
        }
        if f.placed * 10 < f.used * 8 {
            notes.push("Many pictures found no place. More overlap between them helps more than a higher quality.".into());
        }
        if let Some(w) = &f.cut_missed {
            notes.push(format!("Built without the cut-out. {w}"));
        }
        for n in notes {
            egui::Frame::new().fill(p.well).corner_radius(6).inner_margin(10).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(n).color(p.mark).size(13.5));
            });
        }

        ui.add_space(10.0);
        theme::heading(ui, "Real size");
        let sized = o.scan.edits.mm_per_unit;
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("axis").width(92.0).selected_text(["Width", "Depth", "Height"][o.axis]).show_ui(ui, |ui| {
                for (i, l) in [(2, "Height"), (0, "Width"), (1, "Depth")] {
                    ui.selectable_value(&mut o.axis, i, l);
                }
            });
            let r = ui.add(egui::TextEdit::singleline(&mut o.length).hint_text(sized.map_or("120".into(), |_| format!("{:.1}", o.size[o.axis]))).desired_width(80.0).margin(vec2(8.0, 7.0)));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Length in millimeters"));
            ui.label("mm");
            let v = o.length.trim().replace(',', ".").parse::<f64>().ok().filter(|v| *v > 0.0);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.add_enabled(v.is_some(), egui::Button::new("Set")).clicked() || enter) && v.is_some() {
                o.scan.set_length(o.axis, v.unwrap());
                o.length.clear();
                edited = true;
            }
        });
        if o.scan.edits.mm_per_unit.is_some() {
            theme::soft(ui, format!("{:.1} × {:.1} × {:.1} mm, width × depth × height", o.size[0], o.size[1], o.size[2]));
        } else {
            theme::soft(ui, "Photos don't tell how large something is. Measure one side and set it here before you print.");
        }

        ui.add_space(10.0);
        theme::heading(ui, "Stand it up");
        ui.horizontal(|ui| {
            for (a, l) in [(0, "Tip forward"), (1, "Tip sideways"), (2, "Turn")] {
                if ui.button(l).clicked() {
                    // The same length stays set: only the axes change names.
                    o.scan.edits.quarter(a);
                    edited = true;
                }
            }
        });
        if advanced {
            ui.add_space(10.0);
            theme::heading(ui, "Crop");
            let (lo, hi) = o.scan.turned();
            let (mut a, mut b) = o.scan.edits.crop.unwrap_or((lo, hi));
            let mut touched = false;
            for (i, l) in ["Width", "Depth", "Height"].iter().enumerate() {
                let long = hi[i] - lo[i];
                let (mut x, mut y) = ((a[i] - lo[i]) / long * 100.0, (b[i] - lo[i]) / long * 100.0);
                ui.horizontal(|ui| {
                    ui.add_sized([52.0, 20.0], egui::Label::new(*l));
                    ui.spacing_mut().slider_width = (ui.available_width() - 16.0) / 2.0;
                    let r1 = ui.add(egui::Slider::new(&mut x, 0.0..=100.0).show_value(false));
                    r1.widget_info(|| egui::WidgetInfo::slider(true, x as f64, format!("{l} from, percent")));
                    let r2 = ui.add(egui::Slider::new(&mut y, 0.0..=100.0).show_value(false));
                    r2.widget_info(|| egui::WidgetInfo::slider(true, y as f64, format!("{l} to, percent")));
                    if r1.changed() || r2.changed() {
                        if r1.changed() { x = x.min(y - 1.0) } else { y = y.max(x + 1.0) }
                        a[i] = lo[i] + x.max(0.0) / 100.0 * long;
                        b[i] = lo[i] + y.min(100.0) / 100.0 * long;
                        touched = true;
                    }
                    // Saved once the slider is let go.
                    edited |= r1.drag_stopped() || r2.drag_stopped() || r1.lost_focus() || r2.lost_focus();
                });
            }
            if touched {
                let all = (0..3).all(|i| a[i] <= lo[i] + 1e-6 && b[i] >= hi[i] - 1e-6);
                o.scan.edits.crop = (!all).then_some((a, b));
                o.measure();
                if let Some(v) = &mut self.view {
                    v.edits(&o.scan);
                }
            }
        }
        if o.scan.edits != Edits::default() && theme::quiet(ui, "Undo all changes").clicked() {
            o.scan.edits = Edits::default();
            edited = true;
        }

        let mut tidy = None;
        ui.add_space(10.0);
        theme::heading(ui, "Clean up");
        if let Some((job, note, inside)) = &o.cleaning {
            ui.add(egui::ProgressBar::new(*inside).desired_height(8.0));
            ui.horizontal(|ui| {
                theme::soft(ui, if note.is_empty() { "Cleaning up" } else { note });
                if theme::quiet(ui, "Stop").clicked() {
                    job.cancel();
                }
            });
        } else {
            if advanced {
                let c = &mut o.clean;
                ui.horizontal(|ui| {
                    ui.label("Drop pieces under");
                    let mut p = c.pieces * 100.0;
                    if ui.add(egui::DragValue::new(&mut p).range(0.0..=100.0).speed(0.5).suffix(" %")).on_hover_text("Share of the largest piece. 0 keeps every loose piece.").changed() {
                        c.pieces = p / 100.0;
                    }
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut c.spikes, "Spikes");
                    ui.checkbox(&mut c.holes, "Close holes");
                });
                ui.horizontal(|ui| {
                    ui.label("Even out noise");
                    ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(60.0);
                    ui.add(egui::Slider::new(&mut c.smooth, 0..=10)).on_hover_text("Edges stay sharp. 0 is off.");
                });
                ui.horizontal(|ui| {
                    let name = |f: Faces| match f { Faces::Keep => "Keep all faces", Faces::Fewer => "Fewest, same shape", Faces::Triangles => "Triangles", Faces::Quads => "Squares" };
                    egui::ComboBox::from_id_salt("faces").width(150.0).selected_text(name(c.faces)).show_ui(ui, |ui| {
                        for f in [Faces::Keep, Faces::Fewer, Faces::Triangles, Faces::Quads] {
                            ui.selectable_value(&mut c.faces, f, name(f));
                        }
                    });
                    if matches!(c.faces, Faces::Triangles | Faces::Quads) {
                        let most = if c.faces == Faces::Quads { clean::QUADS } else { clean::COUNT.1 };
                        c.count = c.count.clamp(clean::COUNT.0, most);
                        let r = ui.add(egui::DragValue::new(&mut c.count).range(clean::COUNT.0..=most).speed(200));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Number of faces"));
                    }
                });
                if theme::with_icon(ui, "broom", "Clean up").clicked() {
                    tidy = Some(Some(o.clean));
                }
            } else {
                for c in clean::PRESETS {
                    if theme::with_icon(ui, match c.id { "tidy" => "broom", "quads" => "squares", _ => "mesh" }, c.label).on_hover_text(c.about).clicked() {
                        o.clean = c.how;
                        tidy = Some(Some(c.how));
                    }
                }
            }
            match &o.entry.cleaned {
                Some(d) => {
                    theme::soft(ui, d.words(o.scan.longest_mm()));
                    if theme::quiet(ui, "Undo the clean-up").clicked() {
                        tidy = Some(None);
                    }
                }
                None => {
                    theme::soft(ui, if advanced { "The model as built is kept, so a clean-up can be undone." } else { "Tidy up takes away loose bits, spikes and noise. The model as built is kept, so you can go back." });
                }
            }
        }

        ui.add_space(10.0);
        theme::heading(ui, "Export");
        let mut kind = None;
        if theme::main_button(ui, if o.saving { "Saving" } else { "Export for 3D printing (3MF)" }, true, !o.saving).clicked() {
            kind = Some("3mf");
        }
        ui.horizontal_wrapped(|ui| {
            for (k, l, about) in FORMATS.iter().skip(1) {
                if ui.add_enabled(!o.saving, egui::Button::new(*l)).on_hover_text(*about).clicked() {
                    kind = Some(k);
                }
            }
        });
        match &o.saved {
            Some(Ok(f)) if !f.is_empty() => {
                theme::soft(ui, format!("Saved {}", f[0].file_name().unwrap_or_default().to_string_lossy()));
            }
            Some(Err(e)) => {
                ui.colored_label(p.stop, e);
            }
            _ => {
                theme::soft(ui, "OBJ and GLB keep the photo color.");
            }
        }
        if advanced && ui.button("Point cloud…").clicked() {
            self.points.source = super::points::Source::Scan;
            (self.points.open, self.points.told) = (true, None);
        }
        if let Some(k) = kind {
            o.saving = true;
            let s = copy(&o.scan);
            let name = o.entry.name.clone();
            self.aside(move |post| {
                let clean: String = name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '-' }).collect();
                let label = FORMATS.iter().find(|f| f.0 == k).unwrap().1;
                let to = rfd::FileDialog::new().set_title("Export").set_file_name(format!("{}.{k}", clean.trim())).add_filter(label, &[k]).save_file();
                post.send(Msg::Saved(match to {
                    None => Ok(vec![]),
                    Some(t) => export::save(&s, &if t.extension().is_none() { t.with_extension(k) } else { t }).map_err(|e| in_words(&e)),
                }));
            });
        }
        if edited {
            self.edited();
        }
        if let Some(how) = tidy {
            self.clean(how);
        }

        ui.add_space(10.0);
        theme::heading(ui, "Build it again");
        let mut go = None;
        if let Some(o) = &mut self.open {
            let names: Vec<(String, &str)> = LEVELS.iter().map(|l| (l.id.to_string(), if l.id == "extra" { "Extra" } else { l.label })).collect();
            theme::choose(ui, &mut o.again, &names);
            theme::soft(ui, LEVELS.iter().find(|l| l.id == o.again).map_or("", |l| l.summary));
            ui.horizontal(|ui| {
                if theme::with_icon(ui, "cube", "Build").clicked() {
                    go = Some(Some(o.again.clone()));
                }
                if ui.button("Change photos or settings").clicked() {
                    go = Some(None);
                }
            });
        }
        if let Some(q) = go {
            self.again(q);
            return;
        }
        let Some(o) = &self.open else { return };
        if let Some(e) = o.entry.inputs.first().and_then(|i| crate::examples::of(&i.path)) {
            let c = &e.credit;
            ui.add_space(10.0);
            theme::heading(ui, "Photos");
            theme::soft(ui, format!("{} by {}. {}. Keep this credit if you share the model.", c.title, c.by, c.changes));
            ui.horizontal(|ui| {
                ui.hyperlink_to(RichText::new("Source").small(), &c.source);
                ui.hyperlink_to(RichText::new(&c.license).small(), &c.license_url);
            });
        }
        if advanced {
            ui.add_space(10.0);
            theme::heading(ui, "Details");
            let f = &o.entry.facts;
            let mut rows = vec![("Worked on".to_string(), f.device.clone()), ("Pictures measured for depth".into(), f.measured.to_string()), ("Points".into(), count(f.points)), ("Closed".into(), if f.closed { "yes" } else { "no" }.into())];
            if let Some(by) = &f.placed_by {
                rows.insert(1, ("Photos placed by".into(), by.clone()));
            }
            let s = &o.entry.sorted;
            if s.blurry + s.still + s.exposure > 0 {
                rows.push(("Left out".into(), format!("{} blurry, {} still, {} badly lit", s.blurry, s.still, s.exposure)));
            }
            for (k, t) in &f.spent {
                rows.push((roundabout_engine::pipeline::STEPS.iter().find(|s| s.0 == k).map_or(k.as_str(), |s| s.2).into(), format!("{t:.1} s")));
            }
            egui::Grid::new("facts").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                for (a, b) in rows {
                    theme::soft(ui, a);
                    ui.label(RichText::new(b).size(13.0));
                    ui.end_row();
                }
            });
        }
        ui.add_space(12.0);
        if theme::quiet_icon(ui, "trash", "Delete this scan…").clicked() {
            self.ask_delete = Some(o.entry.id.clone());
        }
    }
}
fn spent(s: f64) -> String {
    let s = s.round() as u64;
    if s < 90 { format!("{s} seconds") } else { format!("{} minutes", (s + 30) / 60) }
}
