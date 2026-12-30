//! Setting up SAM 3: what it is, Meta's license in full, a yes from the person, and only then
//! the download.
use super::{in_words, theme, Msg, Post};
use eframe::egui::{self, RichText, Ui};
use roundabout_engine::job::{Event, Job};
use roundabout_engine::models;
use std::sync::Arc;

#[derive(Default)]
pub struct Sam3Dialog {
    pub open: bool,
    agreed: bool,
    job: Option<Arc<Job>>,
    done: f32,
    note: String,
    trouble: Option<String>,
}
pub fn ready() -> bool {
    models::accepted(&models::SAM3) && models::have(&models::SAM3).is_some()
}

impl Sam3Dialog {
    pub fn told(&mut self, f: f32, note: String) {
        (self.done, self.note) = (f, note);
    }
    pub fn done(&mut self, r: Result<(), String>) {
        self.job = None;
        match r {
            Ok(()) => self.open = false,
            Err(e) => self.trouble = Some(e).filter(|e| !e.is_empty()),
        }
    }
    /// The lines under Storage. → whether to open the setup
    pub fn section(&mut self, ui: &mut Ui) -> bool {
        ui.add_space(4.0);
        ui.label(RichText::new("SAM 3").font(egui::FontId::new(15.0, theme::strong())));
        if ready() {
            ui.horizontal(|ui| {
                ui.label(format!("Set up, {}. Meta's license applies.", super::mb(models::SAM3.size())));
                if ui.button("Remove").clicked() {
                    let _ = models::remove(&models::SAM3);
                }
            });
            return false;
        }
        ui.horizontal(|ui| {
            ui.label("Not set up. Finds the object from words.");
            let r = ui.button("Set up…").clicked();
            self.open |= r;
            r
        })
        .inner
    }
    /// → the download to start, if the person just agreed
    pub fn window(&mut self, ctx: &egui::Context, _post: &Post) -> Option<impl FnOnce(Post) + Send + 'static + use<>> {
        if !self.open {
            return None;
        }
        let mut start = None;
        let r = theme::modal(ctx, "sam3", |ui| {
            ui.set_width(600.0);
            theme::heading(ui, "Set up SAM 3");
            ui.label(models::SAM3_NOTICE);
            if self.job.is_some() {
                ui.add(egui::ProgressBar::new(self.done).text(self.note.clone()));
                return ui.button("Stop").clicked();
            }
            theme::soft(ui, "Meta's SAM License, in full");
            egui::Frame::new().fill(theme::paint(ui).well).corner_radius(6).inner_margin(10).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(190.0).auto_shrink(false).show(ui, |ui| ui.small(models::SAM_LICENSE));
            });
            ui.horizontal(|ui| {
                ui.hyperlink_to("Meta's page", models::SAM3.license_url);
                theme::soft(ui, "·");
                ui.hyperlink_to("Where it is downloaded from", "https://huggingface.co/danilobukvic/sam3-text-onnx");
            });
            ui.checkbox(&mut self.agreed, "I have read Meta's SAM License and accept it");
            if let Some(t) = &self.trouble {
                ui.colored_label(theme::paint(ui).stop, t);
            }
            ui.horizontal(|ui| {
                if theme::main_button(ui, &format!("Download {}", super::mb(models::SAM3.size())), false, self.agreed).clicked() {
                    start = Some(());
                }
                ui.button("Not now").clicked()
            })
            .inner
        });
        if r.inner || (r.should_close() && self.job.is_none()) {
            if let Some(j) = self.job.take() {
                j.cancel();
            }
            self.open = false;
            self.agreed = false;
            self.trouble = None;
        }
        start?;
        self.trouble = None;
        self.done = 0.0;
        self.note.clear();
        let slot: Arc<std::sync::OnceLock<Post>> = Arc::default();
        let to = slot.clone();
        let job = Job::new(move |e| {
            if let (Event::Progress { step, fraction, note }, Some(p)) = (e, to.get()) {
                p.send(Msg::Step(step, fraction, note));
            }
        });
        self.job = Some(job.clone());
        Some(move |post: Post| {
            let _ = slot.set(post.clone());
            let r = models::accept(&models::SAM3).and_then(|_| models::fetch(&models::SAM3, &job)).map(|_| ());
            post.send(Msg::Got(r.map_err(|e| if job.cancelled() { String::new() } else { in_words(&e) })));
        })
    }
}
