//! One photo, large, with the arrow keys to go through the set.
use super::{small, theme, App, CutBy, Msg};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Rect, Sense, TextureHandle};
use roundabout_engine::photos;
use std::collections::HashMap;
use std::path::PathBuf;

const LARGE: u32 = 2400;

pub struct Looking {
    /// Which of the app's items.
    pub at: usize,
    /// The one shown and its neighbors. None: on its way, or can't be opened.
    pub pictures: HashMap<PathBuf, Option<TextureHandle>>,
}
impl Looking {
    pub fn got(&mut self, p: PathBuf, t: Option<TextureHandle>) {
        if let Some(slot) = self.pictures.get_mut(&p) {
            *slot = t;
        }
    }
}

impl App {
    fn stills(&self) -> Vec<usize> {
        (0..self.items.len()).filter(|i| !self.items[*i].input.is_video()).collect()
    }
    /// Shows item `i` large, and gets the ones next to it ready.
    pub fn look_at(&mut self, i: usize) {
        let all = self.stills();
        let Some(k) = all.iter().position(|x| *x == i) else { return };
        let near: Vec<PathBuf> = [k, k + 1, k.wrapping_sub(1)].iter().filter_map(|k| all.get(*k)).map(|i| self.items[*i].input.path.clone()).collect();
        let l = self.looking.get_or_insert_with(|| Looking { at: i, pictures: HashMap::new() });
        l.at = i;
        l.pictures.retain(|p, _| near.contains(p));
        let want: Vec<PathBuf> = near.into_iter().filter(|p| !l.pictures.contains_key(p)).collect();
        for p in &want {
            l.pictures.insert(p.clone(), None);
        }
        if !want.is_empty() {
            self.aside(move |post| {
                for p in want {
                    let img = photos::probe(&p).and_then(|x| x.load(LARGE)).ok().map(|i| small(i, LARGE));
                    post.send(Msg::Large(p, img));
                }
            });
        }
    }

    pub(super) fn look_large(&mut self, ctx: &egui::Context) {
        let Some(l) = &self.looking else { return };
        let all = self.stills();
        let Some(k) = all.iter().position(|x| *x == l.at) else {
            self.looking = None;
            return;
        };
        let i = all[k];
        let it = &self.items[i];
        let path = it.input.path.clone();
        let (large, first) = (l.pictures.get(&path).cloned().flatten(), it.picture.clone());
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (used, bad, blurry) = (it.use_it, it.bad.clone(), it.blurry);
        let screen = ctx.content_rect();
        let mut to = None;
        let mut toggle = false;
        let mut pick = false;
        let mut shut = false;
        // Keys first, before a focused button can take them.
        ctx.input_mut(|i| {
            let mut hit = |key| i.consume_key(egui::Modifiers::NONE, key);
            if hit(Key::ArrowLeft) && k > 0 {
                to = Some(all[k - 1]);
            }
            if hit(Key::ArrowRight) && k + 1 < all.len() {
                to = Some(all[k + 1]);
            }
            if hit(Key::Home) {
                to = Some(all[0]);
            }
            if hit(Key::End) {
                to = all.last().copied();
            }
            toggle |= hit(Key::Space);
            shut |= hit(Key::Escape);
        });
        let frame = egui::Frame::new().fill(Color32::from_rgb(0x10, 0x15, 0x14)).corner_radius(12).inner_margin(12);
        let r = egui::Modal::new(egui::Id::unique("looking")).frame(frame).backdrop_color(Color32::from_black_alpha(170)).show(ctx, |ui| {
            // Light on dark, so that the photo's own colors count.
            ui.set_style(ui.ctx().style_of(egui::Theme::Dark));
            let room = screen.size() - vec2(72.0, 64.0);
            ui.set_min_size(room);
            ui.set_max_size(room);
            ui.horizontal(|ui| {
                ui.set_min_height(36.0);
                ui.label(egui::RichText::new(&name).font(FontId::new(16.0, theme::strong())));
                theme::soft(ui, format!("{} of {}{}", k + 1, all.len(), if bad.is_some() { ", can't be opened" } else if blurry { ", blurry" } else { "" }));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    shut |= theme::icon(ui, "close", "Close (Esc)", false).clicked();
                    if bad.is_none() {
                        let r = if used { theme::with_icon(ui, "check", "Used") } else { theme::with_icon(ui, "close", "Left out") };
                        toggle |= r.on_hover_text("Press to leave it out or bring it back (Space)").clicked();
                        pick |= theme::quiet(ui, "Click on the object here").clicked();
                    }
                });
            });
            let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
            match large.as_ref().or(first.as_ref()) {
                Some(t) => {
                    let s = t.resolution_vec2();
                    let z = (rect.width() / s.x).min(rect.height() / s.y);
                    let tint = if used { Color32::WHITE } else { Color32::from_white_alpha(120) };
                    let r = ui.interact(rect, ui.scope_id().with("photo"), Sense::hover());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, format!("Photo {name}, large")));
                    ui.painter().image(t.id(), Rect::from_center_size(rect.center(), s * z), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
                }
                None => {
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, bad.as_deref().unwrap_or("Opening the photo"), FontId::proportional(15.0), theme::paint(ui).soft);
                }
            }
            for (side, icon, label, next) in [(rect.left_center() + vec2(30.0, 0.0), "back", "The photo before (left arrow)", k.checked_sub(1)), (rect.right_center() - vec2(30.0, 0.0), "next", "The next photo (right arrow)", (k + 1 < all.len()).then_some(k + 1))] {
                let Some(n) = next else { continue };
                let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_center_size(side, vec2(40.0, 40.0))));
                ui.painter().circle_filled(side, 24.0, Color32::from_black_alpha(150));
                if theme::icon(&mut ui, icon, label, false).clicked() {
                    to = Some(all[n]);
                }
            }
        });
        shut |= r.should_close();
        if toggle && bad.is_none() {
            self.items[i].use_it = !self.items[i].use_it;
        }
        if let Some(n) = to {
            self.look_at(n);
        }
        if pick {
            self.cut = CutBy::Click;
            self.pick_picture(i);
        }
        if shut || pick {
            self.looking = None;
        }
    }
}
