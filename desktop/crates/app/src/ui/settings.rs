//! Settings, behind the cog: how the app looks, where the controls stand, what it works on,
//! and the log.
use super::{theme, App, Side};
use eframe::egui;

impl App {
    pub(super) fn settings_box(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let before = (self.prefs.theme.clone(), self.prefs.side, self.prefs.log);
        let mut points = false;
        let r = theme::modal(ctx, "settings", |ui| {
            ui.set_width(440.0);
            let shut = ui
                .horizontal(|ui| {
                    theme::heading(ui, "Settings");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| theme::icon(ui, "close", "Close settings", false).clicked()).inner
                })
                .inner;
            ui.add_space(4.0);
            ui.label("Colors");
            theme::pick(ui, &mut self.prefs.theme, &[("system".to_string(), "As the computer", "auto"), ("light".to_string(), "Light", "sun"), ("dark".to_string(), "Dark", "moon")]);
            ui.add_space(8.0);
            ui.label("Toolbar");
            theme::pick(ui, &mut self.prefs.side, &[(Side::Left, "On the left", "left"), (Side::Right, "On the right", "right")]);
            ui.add_space(8.0);
            self.card_choice(ui);
            theme::soft(ui, "The graphics card is much faster. Use the processor if builds fail or look wrong.");
            ui.add_space(8.0);
            theme::switch(ui, &mut self.prefs.log, "Show the log", "Every step the app takes, line by line, along the bottom. For finding out why something goes wrong.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                points = ui.button("Point clouds…").clicked();
                theme::soft(ui, "From Gaussian splats or a scan");
            });
            ui.add_space(12.0);
            theme::main_button(ui, "Done", false, true).clicked() || shut
        });
        if before != (self.prefs.theme.clone(), self.prefs.side, self.prefs.log) {
            self.prefs.write();
            self.apply_theme(ctx);
        }
        if points {
            (self.points.open, self.points.told) = (true, None);
        }
        if r.inner || r.should_close() || points {
            self.settings_open = false;
        }
    }
}
