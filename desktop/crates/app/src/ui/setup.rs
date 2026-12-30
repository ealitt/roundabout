//! What goes in, and how good it should get. Basic shows the few things that matter to
//! everybody; Advanced adds every control the engine has.
use super::{add, models_dialog, theme, App, CutBy, Item};
use eframe::egui::{self, pos2, vec2, Color32, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use roundabout_engine::quality::{self, Kind, LEVELS, LEVERS};
use roundabout_engine::sharp::{self, Why};
use serde_json::json;

impl App {
    pub(super) fn setup_screen(&mut self, ui: &mut Ui) {
        let p = theme::paint(ui);
        self.side("setup").exact_size(380.0).frame(egui::Frame::new().fill(p.panel)).show(ui, |ui| {
            egui::Panel::bottom("go").show_separator_line(false).frame(egui::Frame::new().fill(p.panel).inner_margin(20)).show(ui, |ui| {
                let missing = self.missing();
                if theme::main_button(ui, "Create model", true, missing.is_none()).clicked() {
                    self.start();
                }
                if let Some(m) = missing {
                    theme::soft(ui, m);
                }
            });
            egui::CentralPanel::default().frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin { left: 20, right: 8, top: 16, bottom: 0 })).show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 14.0);
                    self.depth_switch(ui);
                    ui.add_space(8.0);
                    self.quality(ui);
                    ui.add_space(12.0);
                    self.cutting(ui);
                    if self.prefs.advanced {
                        ui.add_space(12.0);
                        self.levers(ui);
                    }
                    ui.add_space(12.0);
                });
            });
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.page).inner_margin(egui::Margin { left: 24, right: 8, top: 16, bottom: 0 })).show(ui, |ui| {
            if self.cut == CutBy::Click && self.clicking.picture.is_some() {
                self.click_picture(ui);
            } else {
                self.media(ui);
            }
        });
    }

    fn quality(&mut self, ui: &mut Ui) {
        theme::heading(ui, "Quality");
        let names: Vec<(String, &str)> = LEVELS.iter().map(|l| (l.id.to_string(), if l.id == "extra" { "Extra" } else { l.label })).collect();
        theme::choose(ui, &mut self.settings.quality, &names);
        let l = quality::level(&self.settings.quality).unwrap_or_else(|_| LEVELS[0].clone());
        theme::soft(ui, l.summary);
    }

    fn cutting(&mut self, ui: &mut Ui) {
        theme::heading(ui, "Cut out the object");
        let before = self.cut;
        theme::choose(ui, &mut self.cut, &[(CutBy::Off, "Off"), (CutBy::Auto, "By itself"), (CutBy::Click, "Click"), (CutBy::Words, "Words")]);
        if self.cut != before && self.cut == CutBy::Click && self.clicking.picture.is_none() {
            let first = self.items.iter().position(|i| i.use_it && i.bad.is_none());
            if let Some(i) = first {
                self.pick_picture(i);
            }
        }
        match self.cut {
            CutBy::Off => {
                theme::soft(ui, "The surface under the object is found and removed. Turn this on if other things end up in the model.");
            }
            CutBy::Auto => {
                theme::soft(ui, "SAM 2 outlines whatever the photos go around. It works on this computer, and also closes parts no photo saw.");
            }
            CutBy::Click => {
                theme::soft(ui, if self.clicking.note.is_empty() { "Click on the object in the picture. The clear part is what will be kept. SAM 2 carries it over to the other photos." } else { &self.clicking.note });
            }
            CutBy::Words => {
                ui.add(egui::TextEdit::singleline(&mut self.words).hint_text("red mug").desired_width(f32::INFINITY).margin(vec2(10.0, 8.0)));
                if models_dialog::ready() {
                    theme::soft(ui, "SAM 3 looks for this in the photos. Plain English words work best. Meta's SAM License applies.");
                } else {
                    theme::soft(ui, "Words need SAM 3. It is made by Meta, comes with Meta's own license, and is downloaded once.");
                    if ui.button("Set up SAM 3…").clicked() {
                        self.sam3.open = true;
                    }
                }
            }
        }
    }

    fn levers(&mut self, ui: &mut Ui) {
        theme::heading(ui, "The scene");
        theme::switch(ui, &mut self.settings.remove_table, "Remove the surface it stands on", "");
        theme::switch(ui, &mut self.settings.flat_base, "Close the underside flat", "For printing. Needs a surface that was seen.");
        if theme::switch(ui, &mut self.settings.turntable, "The object was turned, not the camera", "Paints the background away first. Uses a cut-out.") && self.settings.turntable && self.cut == CutBy::Off {
            self.cut = CutBy::Auto;
        }
        let base = quality::level(&self.settings.quality).unwrap_or_else(|_| LEVELS[0].clone());
        let mut group = "";
        for l in LEVERS {
            if l.group != group {
                group = l.group;
                ui.add_space(12.0);
                theme::heading(ui, group);
                if group == "This computer" {
                    self.card_choice(ui);
                }
            }
            let usual = l.get(&base);
            let now = self.settings.own.get(l.id).cloned().unwrap_or_else(|| usual.clone());
            let mut new = now.clone();
            if let Kind::Toggle = l.kind {
                let mut on = now.as_bool().unwrap_or(false);
                theme::switch(ui, &mut on, l.label, l.about);
                new = json!(on);
            } else {
                ui.horizontal(|ui| {
                    ui.label(l.label);
                    if now != usual {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(egui::Button::new(RichText::new("Reset").small()).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).min_size(vec2(0.0, 20.0))).clicked() {
                                new = usual.clone();
                            }
                        });
                    }
                });
                match &l.kind {
                    Kind::Number { min, max, step, unit } => {
                        let mut v = now.as_f64().unwrap_or(*min);
                        ui.spacing_mut().slider_width = ui.available_width() - 84.0;
                        let suffix = if unit.is_empty() { String::new() } else { format!(" {unit}") };
                        let s = ui.add(egui::Slider::new(&mut v, *min..=*max).step_by(*step).logarithmic(max / min.max(1.0) > 15.0).suffix(suffix));
                        s.widget_info(|| egui::WidgetInfo::slider(true, v, l.label));
                        if s.changed() {
                            new = json!(v);
                        }
                    }
                    Kind::Choice(c) => {
                        let mut v = now.as_str().unwrap_or("").to_string();
                        egui::ComboBox::from_id_salt(l.id).width(ui.available_width() - 8.0).selected_text(c.iter().find(|x| x.0 == v).map_or("", |x| x.1)).show_ui(ui, |ui| {
                            for (id, label) in *c {
                                ui.selectable_value(&mut v, id.to_string(), *label);
                            }
                        });
                        if json!(v) != now {
                            new = json!(v);
                        }
                    }
                    Kind::Toggle => {}
                }
                theme::soft(ui, l.about);
                ui.add_space(4.0);
            }
            if new != now {
                if new == usual || new.as_f64().is_some_and(|v| usual.as_f64() == Some(v)) {
                    self.settings.own.remove(l.id);
                } else {
                    self.settings.own.insert(l.id.into(), new);
                }
            }
        }
        if !self.settings.own.is_empty() && ui.button("Reset all controls").clicked() {
            self.settings.own.clear();
        }
    }
    pub(super) fn card_choice(&mut self, ui: &mut Ui) {
        if self.cards.is_empty() {
            self.cards = crate::work::choices();
        }
        ui.label("Work on");
        let label = self.cards.iter().find(|c| c.0 == self.prefs.card).map_or("Best for this computer", |c| &c.1).to_string();
        let before = self.prefs.card.clone();
        egui::ComboBox::from_id_salt("card").width(ui.available_width() - 8.0).selected_text(label).show_ui(ui, |ui| {
            for (id, label) in &self.cards {
                ui.selectable_value(&mut self.prefs.card, id.clone(), label);
            }
        });
        if self.prefs.card != before {
            self.prefs.write();
        }
    }

    fn media(&mut self, ui: &mut Ui) {
        let p = theme::paint(ui);
        let (used, all) = (self.items.iter().filter(|i| i.use_it && i.bad.is_none()).count(), self.items.len());
        let videos = self.items.iter().filter(|i| i.input.is_video()).count();
        let word = if videos == 0 { "photos" } else if videos == all { if all == 1 { "video" } else { "videos" } } else { "photos and videos" };
        ui.horizontal(|ui| {
            theme::heading(ui, &format!("{used} {word} will be used"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(12.0);
                if theme::with_icon(ui, "video", "Add a video").clicked() {
                    add::ask_files(self, true);
                }
                if theme::with_icon(ui, "photo", "Add photos").clicked() {
                    add::ask_files(self, false);
                }
            });
        });
        let blurry = self.items.iter().filter(|i| i.blurry && !i.use_it).count();
        let most = self.level().frames;
        let mut line = String::new();
        if blurry > 0 {
            line = format!("{blurry} left out because they are far blurrier than the rest. ");
        }
        if videos < all {
            line += "Click a photo to see it large. Its tick leaves it out or brings it back.";
        }
        if used - videos.min(used) > most {
            line += &format!(" This quality uses {most} of them, evenly spread.");
        }
        if !line.is_empty() {
            theme::soft(ui, line);
        }
        ui.add_space(4.0);
        let mut clicked = None;
        let mut large = None;
        let mut moved = None;
        let mut picked = None;
        let mut gone = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let level = self.level();
            for (i, it) in self.items.iter_mut().enumerate().filter(|x| x.1.input.is_video()) {
                theme::card(ui).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 16.0);
                    let (a, b, c) = clip(ui, it, &level, self.prefs.advanced);
                    if a {
                        moved = Some(i);
                    }
                    if b {
                        picked = Some(i);
                    }
                    if c {
                        gone = Some(i);
                    }
                });
                ui.add_space(8.0);
            }
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let across = ((ui.available_width() - 8.0) / 128.0).floor().max(3.0);
            let w = (ui.available_width() - 16.0 + 8.0) / across - 8.0;
            ui.horizontal_wrapped(|ui| {
                for (i, it) in self.items.iter().enumerate().filter(|x| !x.1.input.is_video()) {
                    let (rect, r) = ui.allocate_exact_size(vec2(w, w * 0.75), Sense::click());
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let name = it.input.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Look at {name}")));
                    ui.painter().rect_filled(rect, 6, p.stage);
                    if let Some(t) = &it.picture {
                        let s = t.resolution_vec2();
                        let k = (rect.width() / s.x).max(rect.height() / s.y);
                        let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(rect.width() / (s.x * k), rect.height() / (s.y * k)));
                        egui::Image::new((t.id(), rect.size())).uv(uv).corner_radius(6).tint(if it.use_it { Color32::WHITE } else { Color32::from_white_alpha(70) }).paint_at(ui, rect);
                    }
                    let tag = if it.bad.is_some() { Some(("Can't be opened", p.stop)) } else if it.blurry { Some(("Blurry", p.mark)) } else if !it.use_it { Some(("Left out", p.soft)) } else { None };
                    if let Some((t, c)) = tag {
                        let g = ui.painter().layout_no_wrap(t.into(), egui::FontId::new(12.0, theme::strong()), c);
                        let at = rect.left_bottom() + vec2(6.0, -6.0 - g.size().y - 4.0);
                        ui.painter().rect_filled(Rect::from_min_size(at, g.size() + vec2(12.0, 4.0)), 4, p.panel);
                        ui.painter().galley(at + vec2(6.0, 2.0), g, c);
                    }
                    if r.hovered() || r.has_focus() {
                        ui.painter().rect_stroke(rect, 6, Stroke::new(2.0, p.mat), StrokeKind::Inside);
                    }
                    if it.bad.is_none() && tick(ui, Rect::from_min_size(rect.right_top() + vec2(-32.0, 4.0), vec2(28.0, 28.0)), it.use_it, &name) {
                        clicked = Some(i);
                    }
                    let r = r.on_hover_text(it.bad.clone().unwrap_or(name));
                    if r.clicked() {
                        large = Some(i);
                    }
                    r.context_menu(|ui| {
                        if ui.button("Click on the object here").clicked() {
                            picked = Some(i);
                            ui.close();
                        }
                    });
                }
            });
            ui.add_space(24.0);
        });
        if let Some(i) = clicked {
            self.items[i].use_it = !self.items[i].use_it;
        }
        if let Some(i) = large {
            self.look_at(i);
        }
        if let Some(i) = moved {
            self.moment(i);
        }
        if let Some(i) = picked {
            self.cut = CutBy::Click;
            self.pick_picture(i);
        }
        if let Some(i) = gone {
            self.items.remove(i);
        }
    }

    fn click_picture(&mut self, ui: &mut Ui) {
        let p = theme::paint(ui);
        ui.horizontal(|ui| {
            theme::heading(ui, "Click on the object");
            if self.clicking.working {
                ui.spinner();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(12.0);
                if ui.add_enabled(!self.clicking.on.is_empty() || !self.clicking.off.is_empty(), egui::Button::new("Start over")).clicked() {
                    self.clicking.on.clear();
                    self.clicking.off.clear();
                    self.outline();
                }
                if ui.button("Other picture").on_hover_text("Go back to all pictures. Right-click one to use it.").clicked() {
                    self.clicking.picture = None;
                }
            });
        });
        let mut off = self.clicking.marking_off;
        ui.scope(|ui| {
            ui.set_max_width(340.0);
            theme::choose(ui, &mut off, &[(false, "This is the object"), (true, "This is not")]);
        });
        self.clicking.marking_off = off;
        let Some(t) = &self.clicking.shown else {
            ui.spinner();
            return;
        };
        let room = ui.available_size() - vec2(16.0, 24.0);
        let s = t.resolution_vec2();
        let k = (room.x / s.x).min(room.y / s.y);
        let (rect, r) = ui.allocate_exact_size(s * k, Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Picture to click on"));
        let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(t.id(), rect, full, Color32::WHITE);
        if let Some(o) = &self.clicking.outline {
            ui.painter().image(o.id(), rect, full, Color32::WHITE);
        }
        for (list, c) in [(&self.clicking.on, p.mat), (&self.clicking.off, p.stop)] {
            for q in list {
                ui.painter().circle(rect.lerp_inside(vec2(q[0], q[1])), 7.0, c, Stroke::new(2.5, Color32::WHITE));
            }
        }
        let mut changed = false;
        if let Some(at) = r.interact_pointer_pos().filter(|_| r.clicked()) {
            let q = [((at.x - rect.left()) / rect.width()).clamp(0.0, 1.0), ((at.y - rect.top()) / rect.height()).clamp(0.0, 1.0)];
            let list = if off { &mut self.clicking.off } else { &mut self.clicking.on };
            // A click on a spot takes it away.
            let near = |s: &[f32; 2]| ((s[0] - q[0]) * rect.width()).hypot((s[1] - q[1]) * rect.height()) < 9.0;
            if list.iter().any(near) { list.retain(|s| !near(s)) } else { list.push(q) }
            changed = true;
        }
        if changed {
            self.outline();
        }
    }
}

/// The round tick on a photo. → it was pressed
fn tick(ui: &mut Ui, rect: Rect, on: bool, name: &str) -> bool {
    let p = theme::paint(ui);
    let r = ui.interact(rect, ui.scope_id().with(("tick", name)), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, format!("Use {name}")));
    let hot = r.hovered() || r.has_focus();
    let (fill, line) = if on { (p.mat, Color32::WHITE) } else { (Color32::from_black_alpha(if hot { 150 } else { 90 }), Color32::WHITE) };
    ui.painter().circle(rect.center(), if hot { 12.5 } else { 11.0 }, fill, Stroke::new(1.8, line));
    if on || hot {
        super::icons::draw(ui.painter(), rect.shrink(6.5), "check", if on { p.mat_ink } else { Color32::from_white_alpha(170) });
    }
    r.on_hover_text(if on { "Leave it out" } else { "Use it" }).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// A clip: the moment shown, the part to use, and which moments the filter would keep.
/// → another moment is wanted; click on the object here; remove it
fn clip(ui: &mut Ui, it: &mut Item, level: &quality::Level, advanced: bool) -> (bool, bool, bool) {
    let p = theme::paint(ui);
    let name = it.input.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut gone = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(&name).font(egui::FontId::new(15.0, theme::strong())));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| gone = theme::quiet(ui, "Remove").clicked());
    });
    if let Some(b) = &it.bad {
        ui.colored_label(p.stop, b);
        return (false, false, gone);
    }
    let Some(c) = it.clip.clone() else {
        ui.spinner();
        return (false, false, gone);
    };
    let w = ui.available_width();
    let shape = c.h as f32 / c.w as f32;
    let h = (w * shape).min(300.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter().rect_filled(rect, 6, p.stage);
    if let Some(t) = &it.picture {
        let s = vec2((h / shape).min(w), h.min(w * shape));
        ui.painter().image(t.id(), Rect::from_center_size(rect.center(), s), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
    let mut moved = false;
    let mut from = it.input.range.from;
    let mut to = it.input.range.to.unwrap_or(c.seconds).min(c.seconds);
    // The strip: sharpness over time. Dragging the ends trims; anywhere else moves the
    // moment shown.
    let (strip, r) = ui.allocate_exact_size(vec2(w, 56.0), Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, format!("Part of {name} to use, {from:.1} to {to:.1} seconds")));
    let x = |t: f64| strip.left() + (t / c.seconds.max(0.1)) as f32 * strip.width();
    ui.painter().rect_filled(strip, 6, p.well);
    let mut line = String::from("Looking for sharp moments");
    if let Some(s) = &it.samples {
        let inside: Vec<sharp::Sample> = s.iter().filter(|s| s.t >= from && s.t <= to).cloned().collect();
        let why = sharp::pick(&inside, level.frames, level.strict);
        let top = s.iter().map(|s| s.sharp).fold(1e-9, f64::max);
        let bar = (strip.width() / s.len() as f32).max(1.0);
        let mut k = 0;
        for q in s {
            let used = q.t >= from && q.t <= to;
            let color = if used {
                k += 1;
                match why[k - 1] {
                    Why::Kept => p.mat,
                    Why::Blurry | Why::Exposure => p.mark,
                    _ => p.soft.gamma_multiply(0.45),
                }
            } else {
                p.line
            };
            let y = 6.0 + (q.sharp / top) as f32 * (strip.height() - 12.0);
            ui.painter().rect_filled(Rect::from_min_max(pos2(x(q.t), strip.bottom() - y), pos2(x(q.t) + (bar - 0.5).max(1.0), strip.bottom())), 0, color);
        }
        let n = |w: Why| why.iter().filter(|x| **x == w).count();
        let (keep, bad, still) = (n(Why::Kept), n(Why::Blurry) + n(Why::Exposure), n(Why::Still));
        line = format!("{keep} sharp frames at least");
        if bad > 0 {
            line += &format!(", {bad} blurry or badly lit moments left out");
        }
        if still > 0 {
            line += &format!(", {still} where the camera stood still");
        }
    }
    for t in [from, to] {
        ui.painter().rect_filled(Rect::from_center_size(pos2(x(t).clamp(strip.left() + 3.0, strip.right() - 3.0), strip.center().y), vec2(6.0, strip.height())), 3, p.ink);
    }
    ui.painter().vline(x(it.at), strip.y_range(), Stroke::new(2.0, p.stop));
    #[derive(Clone, Copy, PartialEq, Default)]
    enum Grip {
        #[default]
        From,
        To,
        At,
    }
    if let Some(m) = r.interact_pointer_pos() {
        let t = ((m.x - strip.left()) / strip.width()).clamp(0.0, 1.0) as f64 * c.seconds;
        if r.drag_started() || r.clicked() || r.is_pointer_button_down_on() && ui.data(|d| d.get_temp::<Grip>(r.id)).is_none() {
            let g = if (m.x - x(from)).abs() < 10.0 { Grip::From } else if (m.x - x(to)).abs() < 10.0 { Grip::To } else { Grip::At };
            ui.data_mut(|d| d.insert_temp(r.id, g));
        }
        match ui.data(|d| d.get_temp::<Grip>(r.id)) {
            Some(Grip::From) => from = t.min(to - 0.5).max(0.0),
            Some(Grip::To) => to = t.max(from + 0.5).min(c.seconds),
            _ => {}
        }
        it.at = t;
        moved = true;
    }
    if !r.is_pointer_button_down_on() && !r.dragged() {
        ui.data_mut(|d| d.remove_temp::<Grip>(r.id));
    }
    let mut pick = false;
    ui.horizontal(|ui| {
        ui.label("Use");
        ui.add(egui::DragValue::new(&mut from).speed(0.1).range(0.0..=(to - 0.5).max(0.0)).fixed_decimals(1).suffix(" s"));
        ui.label("to");
        ui.add(egui::DragValue::new(&mut to).speed(0.1).range(from + 0.5..=c.seconds.max(from + 0.5)).fixed_decimals(1).suffix(" s"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| pick = ui.button("Click on the object here").clicked());
    });
    it.input.range.from = if from < 0.05 { 0.0 } else { from };
    it.input.range.to = (to < c.seconds - 0.05).then_some(to);
    theme::soft(ui, line);
    if advanced {
        ui.horizontal(|ui| {
            let mut own = it.input.rate.is_some();
            ui.checkbox(&mut own, "Look at");
            let mut v = it.input.rate.unwrap_or((level.frames as f64 * level.oversample / it.input.range.seconds(&c)).clamp(0.2, c.fps));
            ui.add_enabled(own, egui::DragValue::new(&mut v).speed(0.1).range(0.2..=c.fps).fixed_decimals(1));
            ui.label(format!("of {:.0} frames each second", c.fps));
            it.input.rate = own.then_some(v);
        });
    }
    (moved, pick, gone)
}
