//! Color, type and the few controls the app is made of. Spacing in steps of 4; one accent
//! color, only for the next thing to do.
use super::icons;
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Response, RichText, Sense, Stroke, StrokeKind, TextStyle, Ui, Vec2, WidgetInfo, Role};

#[derive(Clone, Copy)]
pub struct Paint {
    pub page: Color32,
    pub panel: Color32,
    pub well: Color32,
    pub ink: Color32,
    pub soft: Color32,
    pub line: Color32,
    pub mat: Color32,
    pub mat_ink: Color32,
    pub wash: Color32,
    pub mark: Color32,
    pub stop: Color32,
    pub stage: Color32,
    /// Under the pointer.
    pub hover: Color32,
}
const fn c(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
const LIGHT: Paint = Paint { page: c(0xe9edec), panel: c(0xfbfcfc), well: c(0xdfe5e4), ink: c(0x17201f), soft: c(0x52605e), line: c(0xcbd5d3), mat: c(0x0b6b57), mat_ink: c(0xffffff), wash: c(0xd5e9e3), mark: c(0x9a4708), stop: c(0xb3261e), stage: c(0xd9e0df), hover: c(0xe2eeea) };
const DARK: Paint = Paint { page: c(0x141918), panel: c(0x1d2423), well: c(0x111615), ink: c(0xedf2f1), soft: c(0xa3b1ae), line: c(0x36413f), mat: c(0x37b797), mat_ink: c(0x07211b), wash: c(0x17352e), mark: c(0xf5b54a), stop: c(0xff8a80), stage: c(0x1a2120), hover: c(0x2b3937) };

pub fn paint(ui: &Ui) -> Paint {
    if ui.visuals().dark_mode { DARK } else { LIGHT }
}

/// The computer's own typeface, so the app looks at home. Without it, the one egui brings.
fn system_font() -> Option<(FontData, Option<FontData>)> {
    let read = |p: &str| std::fs::read(p).ok().map(FontData::from_owned);
    let pairs: &[(&str, &str)] = if cfg!(target_os = "macos") {
        &[("/System/Library/Fonts/SFNS.ttf", "")]
    } else if cfg!(windows) {
        &[("C:/Windows/Fonts/segoeui.ttf", "C:/Windows/Fonts/seguisb.ttf")]
    } else {
        &[
            ("/usr/share/fonts/truetype/inter/Inter-Regular.ttf", "/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf"),
            ("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf", "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf"),
            ("/usr/share/fonts/noto/NotoSans-Regular.ttf", "/usr/share/fonts/noto/NotoSans-SemiBold.ttf"),
            ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
        ]
    };
    pairs.iter().find_map(|(a, b)| Some((read(a)?, read(b))))
}
pub fn strong() -> FontFamily {
    FontFamily::Name("strong".into())
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let base = fonts.families[&FontFamily::Proportional].clone();
    let mut heavy = base.clone();
    if let Some((plain, bold)) = system_font() {
        fonts.font_data.insert("system".into(), plain.into());
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "system".into());
        heavy.insert(0, "system".into());
        if let Some(b) = bold {
            fonts.font_data.insert("system-strong".into(), b.into());
            heavy.insert(0, "system-strong".into());
        }
    }
    fonts.families.insert(strong(), heavy);
    ctx.set_fonts(fonts);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let p = if theme == egui::Theme::Dark { DARK } else { LIGHT };
        ctx.style_mut_of(theme, |s| {
            s.text_styles = [(TextStyle::Heading, FontId::new(19.0, strong())), (TextStyle::Body, FontId::proportional(15.0)), (TextStyle::Button, FontId::proportional(15.0)), (TextStyle::Small, FontId::proportional(13.0)), (TextStyle::Monospace, FontId::monospace(13.0))].into();
            s.spacing.item_spacing = Vec2::new(8.0, 8.0);
            s.spacing.button_padding = Vec2::new(14.0, 8.0);
            s.spacing.interact_size.y = 34.0;
            s.spacing.slider_width = 150.0;
            let v = &mut s.visuals;
            v.panel_fill = p.page;
            v.window_fill = p.panel;
            v.extreme_bg_color = p.well;
            v.faint_bg_color = p.well;
            v.window_stroke = Stroke::new(1.0, p.line);
            v.window_corner_radius = CornerRadius::same(12);
            v.selection.bg_fill = p.wash;
            v.selection.stroke = Stroke::new(1.5, p.mat);
            v.hyperlink_color = p.mat;
            v.warn_fg_color = p.mark;
            v.error_fg_color = p.stop;
            v.slider_trailing_fill = true;
            for (w, fill, line) in [(&mut v.widgets.noninteractive, p.panel, p.line), (&mut v.widgets.inactive, p.panel, p.line), (&mut v.widgets.hovered, p.hover, p.mat), (&mut v.widgets.active, p.wash, p.mat), (&mut v.widgets.open, p.well, p.soft)] {
                w.bg_fill = fill;
                w.weak_bg_fill = fill;
                w.bg_stroke = Stroke::new(1.0, line);
                w.fg_stroke = Stroke::new(1.0, p.ink);
                w.corner_radius = CornerRadius::same(6);
                w.expansion = 0.0;
            }
            // The slider's rail has to show on a panel.
            v.widgets.inactive.bg_fill = p.line;
            v.widgets.hovered.bg_fill = p.soft;
        });
    }
}

pub fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(FontId::new(27.0, strong())));
}
pub fn heading(ui: &mut Ui, text: &str) -> Response {
    ui.label(RichText::new(text).font(FontId::new(17.0, strong())))
}
pub fn soft(ui: &mut Ui, text: impl Into<String>) -> Response {
    let c = paint(ui).soft;
    ui.label(RichText::new(text.into()).small().color(c))
}
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Main,
    Plain,
    Quiet,
    /// A switch that is on.
    On,
}
/// Every button of the app that is more than a word: it lights up under the pointer, darkens
/// while pressed, and shows where the keyboard is.
fn press(ui: &mut Ui, icon: Option<&str>, text: &str, name: &str, kind: Kind, size: Vec2, enabled: bool) -> Response {
    let p = paint(ui);
    let font = if kind == Kind::Main { FontId::new(16.0, strong()) } else { FontId::proportional(15.0) };
    let ink = match kind {
        Kind::Main => p.mat_ink,
        Kind::On => p.mat,
        _ => p.ink,
    };
    let words = (!text.is_empty()).then(|| ui.painter().layout_no_wrap(text.into(), font, ink));
    let (pic, gap) = (if icon.is_some() { 20.0 } else { 0.0 }, if icon.is_some() && words.is_some() { 8.0 } else { 0.0 });
    let wide = pic + gap + words.as_ref().map_or(0.0, |w| w.size().x);
    let pad = if words.is_some() { 14.0 } else { 8.0 };
    let (rect, r) = ui.allocate_exact_size(Vec2::new((wide + pad * 2.0).max(size.x), size.y), if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| if kind == Kind::On { WidgetInfo::selected(Role::Button, enabled, true, name) } else { WidgetInfo::labeled(Role::Button, enabled, name) });
    let r = if enabled { r.on_hover_cursor(egui::CursorIcon::PointingHand) } else { r };
    let hot = ui.ctx().animate_bool_with_time(r.id, enabled && (r.hovered() || r.has_focus()), 0.1);
    let down = r.is_pointer_button_down_on() && enabled;
    let (rest, over, held) = match kind {
        Kind::Main => (p.mat, p.mat.lerp_to_gamma(p.ink, 0.22), p.mat.lerp_to_gamma(p.ink, 0.4)),
        Kind::Plain => (p.panel, p.hover, p.wash),
        Kind::Quiet => (p.hover.gamma_multiply(0.0), p.hover, p.wash),
        Kind::On => (p.wash, p.wash.lerp_to_gamma(p.mat, 0.15), p.wash.lerp_to_gamma(p.mat, 0.3)),
    };
    let line = match kind {
        Kind::Main => Color32::TRANSPARENT,
        Kind::Plain => p.line.lerp_to_gamma(p.mat, hot),
        Kind::Quiet => p.mat.gamma_multiply(hot * 0.55),
        Kind::On => p.mat,
    };
    let fade = |c: Color32| if enabled { c } else { c.gamma_multiply(0.45) };
    ui.painter().rect(rect, 6, fade(if down { held } else { rest.lerp_to_gamma(over, hot) }), Stroke::new(1.0, fade(line)), StrokeKind::Inside);
    focus_ring(ui, &r, rect);
    let mut x = rect.center().x - wide / 2.0;
    if let Some(i) = icon {
        let c = if kind == Kind::Quiet { p.ink.lerp_to_gamma(p.mat, hot) } else { ink };
        icons::draw(ui.painter(), egui::Rect::from_center_size(egui::pos2(x + pic / 2.0, rect.center().y), Vec2::splat(pic)), i, fade(c));
        x += pic + gap;
    }
    if let Some(w) = words {
        let c = if kind == Kind::Quiet { p.ink.lerp_to_gamma(p.mat, hot) } else { ink };
        ui.painter().galley_with_override_text_color(egui::pos2(x, rect.center().y - w.size().y / 2.0), w, fade(c));
    }
    r
}
/// The one thing to do next.
pub fn main_button(ui: &mut Ui, text: &str, wide: bool, enabled: bool) -> Response {
    let w = if wide { ui.available_width() } else { 0.0 };
    press(ui, None, text, text, Kind::Main, Vec2::new(w, 42.0), enabled)
}
/// The same with an icon, for the first screen.
pub fn big(ui: &mut Ui, icon: &str, text: &str, main: bool) -> Response {
    press(ui, Some(icon), text, text, if main { Kind::Main } else { Kind::Plain }, Vec2::new(0.0, 42.0), true)
}
pub fn with_icon(ui: &mut Ui, icon: &str, text: &str) -> Response {
    press(ui, Some(icon), text, text, Kind::Plain, Vec2::new(0.0, 34.0), true)
}
/// An icon alone. What it does shows when the pointer rests on it, and is read out.
pub fn icon(ui: &mut Ui, icon: &str, name: &str, on: bool) -> Response {
    press(ui, Some(icon), "", name, if on { Kind::On } else { Kind::Quiet }, Vec2::splat(36.0), true).on_hover_text(name)
}
/// A box over the window.
pub fn modal<T>(ctx: &egui::Context, id: &str, add: impl FnOnce(&mut Ui) -> T) -> egui::ModalResponse<T> {
    let f = egui::Frame::popup(&ctx.global_style()).inner_margin(22).corner_radius(12);
    egui::Modal::new(egui::Id::unique(id)).frame(f).show(ctx, add)
}
pub fn quiet(ui: &mut Ui, text: &str) -> Response {
    press(ui, None, text, text, Kind::Quiet, Vec2::new(0.0, 34.0), true)
}
pub fn quiet_icon(ui: &mut Ui, icon: &str, text: &str) -> Response {
    press(ui, Some(icon), text, text, Kind::Quiet, Vec2::new(0.0, 34.0), true)
}

/// A row of choices, one of them on.
pub fn choose<T: PartialEq + Clone>(ui: &mut Ui, now: &mut T, all: &[(T, &str)]) -> bool {
    let all: Vec<_> = all.iter().map(|(v, l)| (v.clone(), *l, "")).collect();
    pick(ui, now, &all)
}
/// The same, with an icon before each word.
pub fn pick<T: PartialEq + Clone>(ui: &mut Ui, now: &mut T, all: &[(T, &str, &str)]) -> bool {
    let p = paint(ui);
    let mut changed = false;
    egui::Frame::new().fill(p.well).corner_radius(8).inner_margin(3).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        // Each gets the room its word needs, and an even share of the rest.
        let need: Vec<f32> = all.iter().map(|(_, l, i)| ui.painter().layout_no_wrap(l.to_string(), FontId::new(13.5, strong()), p.ink).size().x + if i.is_empty() { 0.0 } else { 24.0 }).collect();
        let rest = ((ui.available_width() - 2.0 * (all.len() - 1) as f32 - need.iter().sum::<f32>()) / all.len() as f32).max(8.0);
        ui.horizontal(|ui| {
            for ((v, label, icon), need) in all.iter().zip(&need) {
                let on = v == now;
                let (rect, r) = ui.allocate_exact_size(Vec2::new(need + rest, 32.0), Sense::click());
                r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, *label));
                if on {
                    ui.painter().rect(rect, 6, p.panel, Stroke::new(1.0, p.mat), StrokeKind::Inside);
                } else if r.hovered() {
                    ui.painter().rect_filled(rect, 6, p.hover);
                }
                focus_ring(ui, &r, rect);
                let font = if on { FontId::new(13.5, strong()) } else { FontId::proportional(13.5) };
                let ink = if on { p.mat } else { p.ink };
                let w = ui.painter().layout_no_wrap(label.to_string(), font, ink);
                let shift = if icon.is_empty() { 0.0 } else { 12.0 };
                if !icon.is_empty() {
                    icons::draw(ui.painter(), egui::Rect::from_center_size(rect.center() - Vec2::new(w.size().x / 2.0, 0.0), Vec2::splat(18.0)), icon, ink);
                }
                ui.painter().galley(rect.center() - w.size() / 2.0 + Vec2::new(shift, 0.0), w, ink);
                if r.clicked() && !on {
                    *now = v.clone();
                    changed = true;
                }
            }
        });
    });
    changed
}
fn focus_ring(ui: &Ui, r: &Response, rect: egui::Rect) {
    if r.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), 7, Stroke::new(2.0, paint(ui).mat), StrokeKind::Outside);
    }
}

/// A label on the left, an on-off switch on the right, and a line on what it does.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str, about: &str) -> bool {
    let p = paint(ui);
    let before = *on;
    let full = ui.available_width();
    let r = ui
        .scope(|ui| {
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(Vec2::new(full - 56.0, 0.0), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(label);
                    if !about.is_empty() {
                        soft(ui, about);
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (rect, r) = ui.allocate_exact_size(Vec2::new(40.0, 24.0), Sense::click());
                    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, label));
                    if r.clicked() {
                        *on = !*on;
                    }
                    let t = ui.ctx().animate_bool(r.id, *on);
                    let mix = |a: Color32, b: Color32| a.lerp_to_gamma(b, t);
                    ui.painter().rect_filled(rect, 12, mix(p.soft, p.mat));
                    ui.painter().circle_filled(egui::pos2(egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t), rect.center().y), 8.5, p.panel);
                    focus_ring(ui, &r, rect);
                });
            });
        })
        .response;
    let _ = r;
    *on != before
}

pub fn card(ui: &Ui) -> egui::Frame {
    let p = paint(ui);
    egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line)).corner_radius(12).inner_margin(16)
}
