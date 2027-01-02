//! Clouds of points, apart from the way from photos to a model: from the scan that is open,
//! or from a file of Gaussian splats.
use super::{in_words, theme, App, Msg, Post, Screen};
use crate::work;
use eframe::egui::{self, RichText};
use roundabout_engine::job::{Event, Job};
use roundabout_engine::points::{self, Color, From, FORMATS};
use roundabout_engine::splat::{self, How};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Source {
    Scan,
    Splats,
}
pub struct PointsDialog {
    pub open: bool,
    pub source: Source,
    pub file: Option<PathBuf>,
    pub from: From,
    pub how: How,
    /// "own", "one" or "none".
    pub color: &'static str,
    pub one: [u8; 3],
    /// The work under way, how far it is and what it is at.
    pub job: Option<Arc<Job>>,
    pub at: (f32, String),
    pub told: Option<Result<String, String>>,
}
impl Default for PointsDialog {
    fn default() -> Self {
        PointsDialog { open: false, source: Source::Splats, file: None, from: From::Surface, how: How::default(), color: "own", one: [224, 122, 64], job: None, at: (0.0, String::new()), told: None }
    }
}

impl App {
    pub(super) fn points_box(&mut self, ctx: &egui::Context) {
        if !self.points.open {
            return;
        }
        let scan = self.open.as_ref().filter(|_| self.screen == Screen::Model).map(|o| (o.entry.id.clone(), o.entry.name.clone()));
        let d = &mut self.points;
        if scan.is_none() {
            d.source = Source::Splats;
        }
        let mut save = None;
        let mut find = false;
        let r = theme::modal(ctx, "points", |ui| {
            ui.set_width(500.0);
            let shut = ui
                .horizontal(|ui| {
                    theme::heading(ui, "Point cloud");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| theme::icon(ui, "close", "Close point cloud", false).clicked()).inner
                })
                .inner;
            if d.job.is_some() {
                ui.add(egui::ProgressBar::new(d.at.0).text(d.at.1.clone()));
                return ui.button("Stop").clicked() || shut;
            }
            if let Some((_, name)) = &scan {
                theme::choose(ui, &mut d.source, &[(Source::Scan, "This scan"), (Source::Splats, "Gaussian splats")]);
                if d.source == Source::Scan {
                    theme::soft(ui, format!("{name}, turned, cropped and at its size"));
                }
            }
            ui.add_space(6.0);
            match d.source {
                Source::Scan => {
                    theme::choose(ui, &mut d.from, &[(From::Surface, "Even over the surface"), (From::Measured, "As measured")]);
                    theme::soft(ui, if d.from == From::Surface { "Points at even distances on the finished model." } else { "What the photos measured, before it became a surface. It has gaps where they saw nothing." });
                }
                Source::Splats => {
                    ui.horizontal(|ui| {
                        find = ui.button("Choose a file…").clicked();
                        ui.label(d.file.as_ref().map_or(format!("{} files", splat::KINDS.iter().map(|k| k.0.to_uppercase()).collect::<Vec<_>>().join(", ")), |f| f.file_name().unwrap_or_default().to_string_lossy().into_owned()));
                    });
                    theme::switch(ui, &mut d.how.surface, "Only the surface", "Leaves out fog, insides and loose specks, and lays the points flat on what can be seen.");
                    theme::switch(ui, &mut d.how.whole, "With the background", "Keeps the far surroundings and the sky too.");
                }
            }
            ui.add_space(6.0);
            ui.label("Points");
            theme::choose(ui, &mut d.how.count, &[(50_000, "50,000"), (200_000, "200,000"), (1_000_000, "1 million"), (5_000_000, "5 million")]);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Color");
                if d.color == "one" {
                    ui.color_edit_button_srgb(&mut d.one).on_hover_text("Pick the color");
                }
            });
            theme::choose(ui, &mut d.color, &[("own", "One for each point"), ("one", "One for all"), ("none", "None")]);
            ui.add_space(10.0);
            ui.label(RichText::new("Save as").font(egui::FontId::new(15.0, theme::strong())));
            let on = d.source == Source::Scan || d.file.is_some();
            ui.horizontal(|ui| {
                for (k, l, about) in FORMATS {
                    if ui.add_enabled(on, egui::Button::new(*l)).on_hover_text(*about).clicked() {
                        save = Some(*k);
                    }
                }
            });
            match &d.told {
                Some(Ok(t)) => { theme::soft(ui, t.clone()); }
                Some(Err(t)) => { ui.colored_label(theme::paint(ui).stop, t); }
                None => { theme::soft(ui, "PLY opens in most programs."); }
            }
            shut
        });
        if r.inner || (r.should_close() && d.job.is_none()) {
            match d.job.take() {
                Some(j) => j.cancel(),
                None => d.open = false,
            }
        }
        if find {
            self.aside(|p| {
                let kinds: Vec<&str> = splat::KINDS.iter().map(|k| k.0).collect();
                if let Some(f) = rfd::FileDialog::new().set_title("Gaussian splats").add_filter("Gaussian splats", &kinds).add_filter("All files", &["*"]).pick_file() {
                    p.send(Msg::Splats(f));
                }
            });
        }
        if let Some(kind) = save {
            let d = &self.points;
            let name = match d.source {
                Source::Scan => scan.map_or(String::new(), |s| s.1),
                Source::Splats => d.file.as_ref().and_then(|f| f.file_stem()).unwrap_or_default().to_string_lossy().into_owned(),
            };
            let clean: String = name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '-' }).collect();
            self.aside(move |p| {
                let label = FORMATS.iter().find(|f| f.0 == kind).unwrap().1;
                if let Some(to) = rfd::FileDialog::new().set_title("Save the points").set_file_name(format!("{} points.{kind}", clean.trim())).add_filter(label, &[kind]).save_file() {
                    p.send(Msg::PointsTo(if to.extension().is_none() { to.with_extension(kind) } else { to }));
                }
            });
        }
    }
    /// Makes the cloud that the box describes and writes it.
    pub fn save_points(&mut self, to: PathBuf) {
        let d = &mut self.points;
        let scan = self.open.as_ref().map(|o| o.entry.id.clone()).filter(|_| d.source == Source::Scan);
        let file = d.file.clone().filter(|_| d.source == Source::Splats);
        let (from, how) = (d.from, d.how);
        let color = match d.color { "own" => Color::Own, "one" => Color::One(d.one), _ => Color::None };
        let post: Arc<std::sync::OnceLock<Post>> = Arc::default();
        let tell = post.clone();
        let job = Job::new(move |e| if let (Event::Progress { fraction, note, .. }, Some(p)) = (e, tell.get()) { p.send(Msg::Step("points file", fraction, note)) });
        d.job = Some(job.clone());
        d.at = (0.0, "Reading".into());
        d.told = None;
        self.aside(move |p| {
            let _ = post.set(p.clone());
            let run = || -> anyhow::Result<String> {
                let (cloud, mm) = match (&scan, &file) {
                    (Some(id), _) => work::scan_points(id, from, how.count)?,
                    (_, Some(f)) => (splat::to_points(&splat::read(f)?, &how, &job)?, false),
                    _ => anyhow::bail!("Choose a file of splats first"),
                };
                points::save(&cloud, &to, color, mm)?;
                Ok(format!("Saved {} with {} points", to.file_name().unwrap_or_default().to_string_lossy(), super::add::count(cloud.len())))
            };
            let out = run();
            p.send(Msg::PointsDone(if job.cancelled() && out.is_err() { None } else { Some(out.map_err(|e| in_words(&e))) }));
        });
    }
}
