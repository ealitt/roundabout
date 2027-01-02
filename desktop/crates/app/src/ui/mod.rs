//! The window: Add, Set up, Build, Model.
mod add;
mod building;
mod icons;
mod log_panel;
mod looking;
mod models_dialog;
pub mod points;
mod result;
mod settings;
mod setup;
pub mod theme;
pub mod view3d;

use crate::work::{self, Request};
use eframe::egui::{self, ColorImage, RichText, TextureHandle, Ui};
use roundabout_engine::clean::Clean;
use roundabout_engine::ffmpeg::{self, Clip, Range};
use roundabout_engine::job::{Event, Job, Snapshot, Trouble};
use roundabout_engine::library::{self, Entry};
use roundabout_engine::model::Scan;
use roundabout_engine::models::data_dir;
use roundabout_engine::pipeline::{self, Input, Settings};
use roundabout_engine::carve::Outline;
use roundabout_engine::segment::{self, Hint, Sam2};
use roundabout_engine::sharp::{self, Sample};
use roundabout_engine::{export, log, photos};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use view3d::{Ready, View};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Screen {
    Add,
    Setup,
    Building,
    Model,
}

/// Kept between runs.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub advanced: bool,
    pub theme: String,
    pub card: String,
    pub quality: String,
    /// The controls stand on this side of the picture.
    pub side: Side,
    /// Show the log along the bottom.
    pub log: bool,
}
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    #[default]
    Right,
}
impl Default for Prefs {
    fn default() -> Self {
        Prefs { advanced: false, theme: "system".into(), card: "auto".into(), quality: "preview".into(), side: Side::Right, log: false }
    }
}
impl Prefs {
    fn path() -> PathBuf {
        data_dir().join("settings.json")
    }
    fn read() -> Prefs {
        std::fs::read_to_string(Self::path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    fn write(&self) {
        let _ = std::fs::create_dir_all(data_dir());
        let _ = export::write(&Self::path(), &serde_json::to_vec_pretty(self).unwrap());
    }
}

/// One photo or clip that was added.
pub struct Item {
    pub input: Input,
    pub picture: Option<TextureHandle>,
    pub use_it: bool,
    /// Far blurrier than the others.
    pub blurry: bool,
    pub bad: Option<String>,
    pub clip: Option<Clip>,
    pub samples: Option<Vec<Sample>>,
    /// The moment shown, in seconds, and the one asked for.
    pub at: f64,
    asked: f64,
}

/// What the person picked under Cut out the object.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CutBy {
    Off,
    Auto,
    Click,
    Words,
}
#[derive(Default)]
pub struct Clicking {
    /// The picture that is clicked on, as a file and on the screen.
    pub picture: Option<PathBuf>,
    pub shown: Option<TextureHandle>,
    pub on: Vec<[f32; 2]>,
    pub off: Vec<[f32; 2]>,
    /// The next click marks something that is not the object.
    pub marking_off: bool,
    pub outline: Option<TextureHandle>,
    pub working: bool,
    pub note: String,
}

pub enum Msg {
    Picture(PathBuf, ColorImage),
    Bad(PathBuf, String),
    Blurry(Vec<PathBuf>),
    Clip(PathBuf, Clip),
    Moment(PathBuf, f64, ColorImage),
    Samples(PathBuf, Vec<Sample>),
    ToClick(PathBuf, ColorImage),
    Large(PathBuf, Option<ColorImage>),
    Outlined(usize, std::result::Result<Outline, String>),
    Step(&'static str, f32, String),
    Live(Snapshot),
    Built(Box<std::result::Result<(Entry, Scan, Ready), String>>),
    Opened(Box<std::result::Result<(Entry, Scan, Ready), String>>),
    Cover(String, ColorImage),
    Got(std::result::Result<(), String>),
    Saved(std::result::Result<Vec<PathBuf>, String>),
    /// A clean-up of the scan with this id, done or taken back. None: stopped.
    Cleaned(String, Box<Option<std::result::Result<(Entry, Scan, Ready), String>>>),
    Files(Vec<PathBuf>),
    /// A file of splats, where to write a cloud of points, and how that went. None: stopped.
    Splats(PathBuf),
    PointsTo(PathBuf),
    PointsDone(Option<std::result::Result<String, String>>),
}
/// Sends news to the window and wakes it.
#[derive(Clone)]
pub struct Post(Sender<Msg>, egui::Context);
impl Post {
    pub fn send(&self, m: Msg) {
        let _ = self.0.send(m);
        self.1.request_repaint();
    }
}

pub struct Run {
    pub job: Arc<Job>,
    pub step: &'static str,
    pub inside: f32,
    pub note: String,
    pub begun: std::time::Instant,
    pub stopping: bool,
    pub with_cut: bool,
}
pub struct Open {
    pub entry: Entry,
    pub scan: Scan,
    pub axis: usize,
    pub length: String,
    pub saved: Option<std::result::Result<Vec<PathBuf>, String>>,
    pub saving: bool,
    pub again: String,
    /// The finished size, worked out again after every edit.
    pub size: [f32; 3],
    /// The clean-up to do next, and the one under way: what it is at, and how far.
    pub clean: Clean,
    pub cleaning: Option<(Arc<Job>, String, f32)>,
}

pub struct App {
    pub screen: Screen,
    pub prefs: Prefs,
    pub items: Vec<Item>,
    pub settings: Settings,
    pub cut: CutBy,
    pub clicking: Clicking,
    pub words: String,
    pub run: Option<Run>,
    pub open: Option<Open>,
    pub library: Vec<Entry>,
    pub covers: HashMap<String, TextureHandle>,
    pub view: Option<View>,
    /// Shown in a box until it is closed.
    pub trouble: Option<(String, String)>,
    pub cards: Vec<(String, String)>,
    pub ask_delete: Option<String>,
    pub storage: bool,
    pub settings_open: bool,
    /// The photo shown large.
    pub looking: Option<looking::Looking>,
    logo: TextureHandle,
    /// The log as shown, and how long it was then.
    shown: (usize, Vec<String>),
    pub sam3: models_dialog::Sam3Dialog,
    pub points: points::PointsDialog,
    pub about: bool,
    post: Post,
    news: Receiver<Msg>,
    sam: Arc<Mutex<Option<Sam2>>>,
    outline_turn: usize,
}

pub fn open(files: Vec<PathBuf>) -> std::process::ExitCode {
    log::open("Roundabout", log::path());
    work::sweep();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Roundabout").with_inner_size([1180.0, 780.0]).with_min_inner_size([820.0, 560.0]).with_icon(icon()).with_app_id("roundabout"),
        ..Default::default()
    };
    match eframe::run_native("Roundabout", options, Box::new(|cc| Ok(Box::new(App::new(cc, files))))) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            // No window to say it in, so a plain message box does.
            rfd::MessageDialog::new().set_title("Roundabout").set_description(format!("The window could not be opened: {e}\n\nThe command line still works: roundabout-cli help")).show();
            std::process::ExitCode::FAILURE
        }
    }
}
fn logo() -> ColorImage {
    let i = image::load_from_memory(include_bytes!("../../../../assets/logo.png")).expect("the logo").into_rgba8();
    ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], i.as_raw())
}
pub fn icon() -> egui::IconData {
    let i = image::load_from_memory(include_bytes!("../../../../assets/logo.png")).expect("the logo").into_rgba8();
    egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() }
}

pub fn small(img: image::RgbImage, max: u32) -> ColorImage {
    let (w, h) = photos::fit(img.width(), img.height(), max);
    let s = photos::shrink(img, w, h);
    ColorImage::from_rgb([s.width() as usize, s.height() as usize], s.as_raw())
}
pub fn in_words(e: &anyhow::Error) -> String {
    match e.downcast_ref::<Trouble>() {
        Some(t) => format!("{} {}", t.title, t.advice),
        None => format!("{e:#}"),
    }
}

impl App {
    pub fn new(cc: &eframe::CreationContext, files: Vec<PathBuf>) -> App {
        theme::install(&cc.egui_ctx);
        let (tx, news) = std::sync::mpsc::channel();
        let prefs = Prefs::read();
        let mut app = App {
            screen: Screen::Add,
            settings: Settings { quality: prefs.quality.clone(), ..Default::default() },
            prefs,
            items: vec![],
            cut: CutBy::Off,
            clicking: Clicking::default(),
            words: String::new(),
            run: None,
            open: None,
            library: vec![],
            covers: HashMap::new(),
            view: cc.wgpu_render_state.as_ref().map(View::new),
            trouble: None,
            cards: vec![],
            ask_delete: None,
            storage: false,
            settings_open: false,
            looking: None,
            shown: (0, vec![]),
            logo: cc.egui_ctx.load_texture("logo", logo(), egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear))),
            sam3: Default::default(),
            points: Default::default(),
            about: false,
            post: Post(tx, cc.egui_ctx.clone()),
            news,
            sam: Arc::default(),
            outline_turn: 0,
        };
        app.apply_theme(&cc.egui_ctx);
        app.refresh_library();
        app.aside(|p| {
            for e in crate::examples::all() {
                if let Some(i) = e.cover().and_then(|c| image::open(c).ok()) {
                    p.send(Msg::Cover(format!("example {}", e.id), small(i.into_rgb8(), 560)));
                }
            }
        });
        if !files.is_empty() {
            app.add(files);
        }
        app
    }
    /// Runs something beside the window.
    pub fn aside(&self, f: impl FnOnce(Post) + Send + 'static) {
        let p = self.post.clone();
        std::thread::spawn(move || f(p));
    }
    fn apply_theme(&self, ctx: &egui::Context) {
        ctx.set_theme(match self.prefs.theme.as_str() {
            "light" => egui::ThemePreference::Light,
            "dark" => egui::ThemePreference::Dark,
            _ => egui::ThemePreference::System,
        });
    }
    pub fn refresh_library(&mut self) {
        self.library = library::list();
        let want: Vec<String> = self.library.iter().filter(|e| !self.covers.contains_key(&e.id)).map(|e| e.id.clone()).collect();
        self.covers.retain(|id, _| id.starts_with("example ") || self.library.iter().any(|e| e.id == *id));
        if want.is_empty() {
            return;
        }
        self.aside(move |p| {
            for id in want {
                let img = library::path_of(&id).ok().and_then(|d| image::open(d.join("picture.jpg")).ok());
                if let Some(i) = img {
                    p.send(Msg::Cover(id, small(i.into_rgb8(), 256)));
                }
            }
        });
    }

    /// Takes files and folders, and starts to look at them.
    pub fn add(&mut self, paths: Vec<PathBuf>) {
        let fresh: Vec<PathBuf> = photos::gather(&paths).into_iter().filter(|p| !self.items.iter().any(|i| i.input.path == *p)).collect();
        if fresh.is_empty() {
            if self.items.is_empty() {
                self.sorry("Nothing to open there", "Roundabout opens JPEG, PNG, TIFF, WebP and HEIC photos, and videos such as MP4 and MOV.".into());
            }
            return;
        }
        for p in &fresh {
            self.items.push(Item { input: Input::new(p), picture: None, use_it: true, blurry: false, bad: None, clip: None, samples: None, at: 0.0, asked: 0.0 });
        }
        if self.screen != Screen::Setup {
            self.screen = Screen::Setup;
        }
        let strict = self.level().strict;
        self.aside(move |post| {
            use rayon::prelude::*;
            let (videos, stills): (Vec<PathBuf>, Vec<PathBuf>) = fresh.into_iter().partition(|p| Input::new(p).is_video());
            for v in videos {
                match ffmpeg::probe(&v) {
                    Ok(c) => {
                        post.send(Msg::Clip(v.clone(), c.clone()));
                        if let Ok(i) = ffmpeg::frame_at(&v, 0.0, 960) {
                            post.send(Msg::Moment(v.clone(), 0.0, small(i, 960)));
                        }
                        let rate = (400.0 / c.seconds.max(0.1)).clamp(0.5, c.fps);
                        if let Ok(s) = ffmpeg::survey(&v, Range::default(), rate, &c, &Job::quiet()) {
                            post.send(Msg::Samples(v, s));
                        }
                    }
                    Err(e) => post.send(Msg::Bad(v, in_words(&e))),
                }
            }
            let sharp: Vec<f64> = stills
                .par_iter()
                .map(|p| match photos::probe(p).and_then(|x| x.load(512)) {
                    Ok(i) => {
                        let s = sharp::sharpness(&photos::gray_of(&i), i.width() as usize, i.height() as usize);
                        post.send(Msg::Picture(p.clone(), small(i, 240)));
                        s
                    }
                    Err(e) => {
                        post.send(Msg::Bad(p.clone(), in_words(&e)));
                        0.0
                    }
                })
                .collect();
            let ok = sharp::pick_photos(&sharp, strict);
            post.send(Msg::Blurry(stills.into_iter().zip(ok).filter(|x| !x.1).map(|x| x.0).collect()));
        });
    }
    /// Shows the frame at `at`, unless one is on its way.
    pub fn moment(&mut self, i: usize) {
        let it = &mut self.items[i];
        if (it.at - it.asked).abs() < 0.02 {
            return;
        }
        it.asked = it.at;
        let (p, at) = (it.input.path.clone(), it.at);
        self.aside(move |post| {
            if let Ok(img) = ffmpeg::frame_at(&p, at, 960) {
                post.send(Msg::Moment(p, at, small(img, 960)));
            }
        });
    }
    pub fn level(&self) -> roundabout_engine::quality::Level {
        roundabout_engine::quality::tuned(&self.settings.quality, &self.settings.own).unwrap_or_else(|_| roundabout_engine::quality::LEVELS[0].clone())
    }
    pub fn chosen(&self) -> Vec<Input> {
        self.items.iter().filter(|i| i.use_it && i.bad.is_none()).map(|i| i.input.clone()).collect()
    }

    // ── Clicking on the object ──────────────────────────────────────────────────
    /// Brings up a picture to click on: this photo, or the moment shown of this clip.
    pub fn pick_picture(&mut self, i: usize) {
        self.clicking = Clicking { note: "Opening the picture".into(), ..Default::default() };
        let it = &self.items[i];
        let (p, at, video) = (it.input.path.clone(), it.at, it.input.is_video());
        self.aside(move |post| {
            let got = if video {
                let dir = data_dir().join("work/stills");
                let to = dir.join(pipeline::still_name(&p, at));
                std::fs::create_dir_all(&dir).map_err(anyhow::Error::from).and_then(|_| ffmpeg::frame_at(&p, at, 0)).and_then(|i| {
                    std::fs::write(&to, export::jpeg(&i)?)?;
                    Ok((to, i))
                })
            } else {
                photos::probe(&p).and_then(|x| x.load(1536)).map(|i| (p, i))
            };
            match got {
                Ok((path, img)) => post.send(Msg::ToClick(path, small(img, 1536))),
                Err(e) => post.send(Msg::Outlined(0, Err(in_words(&e)))),
            }
        });
    }
    pub fn hint(&self) -> Option<Hint> {
        match self.cut {
            CutBy::Off => None,
            CutBy::Auto => Some(Hint::Auto),
            CutBy::Click => Some(Hint::Click { picture: self.clicking.picture.clone()?, on: self.clicking.on.clone(), off: self.clicking.off.clone() }),
            CutBy::Words => Some(Hint::Words { words: self.words.trim().into() }),
        }
    }
    pub fn outline(&mut self) {
        self.outline_turn += 1;
        self.clicking.outline = None;
        if self.clicking.on.is_empty() {
            self.clicking.working = false;
            return;
        }
        let (Some(hint), Some(path)) = (self.hint(), self.clicking.picture.clone()) else { return };
        self.clicking.working = true;
        self.clicking.note = "Outlining the object".into();
        let (turn, sam, card) = (self.outline_turn, self.sam.clone(), self.prefs.card.clone());
        self.aside(move |post| {
            let run = || -> anyhow::Result<Outline> {
                let mut s = sam.lock().unwrap_or_else(|e| e.into_inner());
                if s.is_none() {
                    *s = Some(Sam2::open(work::card(&card).is_some(), &Job::quiet())?);
                }
                let key = path.to_string_lossy();
                Ok(segment::click(s.as_mut().unwrap(), &key, &|| photos::probe(&path)?.load(1536), &hint)?.outline)
            };
            post.send(Msg::Outlined(turn, run().map_err(|e| in_words(&e))));
        });
    }

    // ── Building ────────────────────────────────────────────────────────────────
    /// Why the button can't be pressed yet, in words.
    pub fn missing(&self) -> Option<String> {
        let list = self.chosen();
        if list.is_empty() {
            return Some("Add photos or a video first".into());
        }
        if !list.iter().any(Input::is_video) && list.len() < 3 {
            return Some("Add more photos. 30 to 80 work best".into());
        }
        match self.cut {
            CutBy::Click if self.clicking.on.is_empty() => Some("Click on the object in the picture".into()),
            CutBy::Words if self.words.trim().is_empty() => Some("Say in a word or two what the object is".into()),
            CutBy::Words if !models_dialog::ready() => Some("SAM 3 has to be set up first".into()),
            _ => None,
        }
    }
    pub fn start(&mut self) {
        if self.run.is_some() || self.missing().is_some() {
            return;
        }
        self.settings.cut = self.hint();
        self.prefs.quality = self.settings.quality.clone();
        self.prefs.write();
        let inputs = self.chosen();
        let name = self.open.as_ref().filter(|o| o.entry.inputs == inputs).map_or_else(|| work::name_for(&inputs), |o| o.entry.name.clone());
        let r = Request { name, inputs, settings: self.settings.clone(), card: self.prefs.card.clone() };
        let post = self.post.clone();
        let job = Job::new(move |e| match e {
            Event::Progress { step, fraction, note } => post.send(Msg::Step(step, fraction, note)),
            Event::Live(s) => post.send(Msg::Live(s)),
            // The log keeps these itself.
            Event::Log(_) => {}
        });
        self.run = Some(Run { job: job.clone(), step: "frames", inside: 0.0, note: String::new(), begun: std::time::Instant::now(), stopping: false, with_cut: r.settings.cut.is_some() });
        if let Some(v) = &mut self.view {
            v.clear();
            v.turning = true;
        }
        self.open = None;
        self.screen = Screen::Building;
        let room = self.room();
        self.aside(move |post| {
            let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work::run(&r, &job).map(|(e, s)| { let v = view3d::ready(&s, room); (e, s, v) })));
            let out = match got {
                Ok(Ok(x)) => Ok(x),
                Ok(Err(e)) => Err(if job.cancelled() { String::new() } else { in_words(&e) }),
                Err(_) => Err("The build broke off. Try again, or try a lower quality.".into()),
            };
            post.send(Msg::Built(Box::new(out)));
        });
    }
    pub fn open_scan(&mut self, id: &str) {
        let id = id.to_string();
        let room = self.room();
        self.aside(move |p| p.send(Msg::Opened(Box::new(library::open(&id).map(|(e, s)| { let v = view3d::ready(&s, room); (e, s, v) }).map_err(|e| in_words(&e))))));
    }
    pub fn room(&self) -> view3d::Room {
        self.view.as_ref().map_or_else(Default::default, View::room)
    }
    /// Brings up a finished model.
    pub fn show(&mut self, entry: Entry, scan: Scan, ready: Ready) {
        if let Some(v) = &mut self.view {
            v.shape_only = false;
            v.turning = false;
            v.away = 2.0;
            v.show_scan(&scan, ready);
        }
        let again = roundabout_engine::quality::LEVELS.iter().skip_while(|l| l.id != entry.facts.quality).nth(1).map_or(entry.facts.quality.clone(), |l| l.id.into());
        let clean = entry.cleaned.as_ref().and_then(|d| d.how).unwrap_or_default();
        let mut o = Open { entry, scan, axis: 2, length: String::new(), saved: None, saving: false, again, size: [0.0; 3], clean, cleaning: None };
        o.measure();
        self.open = Some(o);
        self.screen = Screen::Model;
    }
    /// Keeps an edit, and shows it.
    pub fn edited(&mut self) {
        if let Some(o) = &mut self.open {
            o.measure();
            if let Some(v) = &mut self.view {
                v.edits(&o.scan);
            }
            match library::change(&o.entry.id, Some(&o.entry.name), Some(o.scan.edits)) {
                Ok(e) => o.entry = e,
                Err(e) => self.sorry("This change could not be saved", in_words(&e)),
            }
        }
    }
    /// Cleans the open model beside the window, or takes the clean-up back.
    pub fn clean(&mut self, how: Option<Clean>) {
        let room = self.view.as_ref().map_or(Default::default(), |v| v.room());
        let Some(o) = &self.open else { return };
        let id = o.entry.id.clone();
        let post = self.post.clone();
        let job = Job::new(move |e| if let Event::Progress { step: "clean", fraction, note } = e { post.send(Msg::Step("clean", fraction, note)) });
        let (j, i) = (job.clone(), id.clone());
        self.aside(move |p| {
            let run = || -> anyhow::Result<(Entry, Scan, Ready)> {
                let (e, s) = match &how {
                    Some(h) => work::clean(&i, h, &j)?,
                    None => {
                        let (_, mut s) = library::open(&i)?;
                        (library::keep_clean(&i, &mut s, None)?, s)
                    }
                };
                let r = view3d::ready(&s, room);
                Ok((e, s, r))
            };
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|_| Err(anyhow::anyhow!("The clean-up broke off. Try less smoothing or another number of faces.")));
            p.send(Msg::Cleaned(i, Box::new(if j.cancelled() && out.is_err() { None } else { Some(out.map_err(|e| in_words(&e))) })));
        });
        if let Some(o) = &mut self.open {
            o.cleaning = Some((job, String::new(), 0.0));
            o.saved = None;
        }
    }
    /// The same photos again, to build at another level or with other settings.
    pub fn again(&mut self, quality: Option<String>) {
        let Some(o) = &self.open else { return };
        let (inputs, settings) = (o.entry.inputs.clone(), o.entry.settings.clone());
        if self.chosen() != inputs {
            self.items.clear();
            let paths = inputs.iter().map(|i| i.path.clone()).filter(|p| p.exists()).collect::<Vec<_>>();
            if paths.is_empty() {
                self.sorry("The photos are no longer there", "They were moved or deleted since this model was made. Add them again to build it anew.".into());
                self.screen = Screen::Add;
                return;
            }
            self.add(paths);
            for it in &mut self.items {
                if let Some(i) = inputs.iter().find(|i| i.path == it.input.path) {
                    it.input = i.clone();
                }
            }
        }
        self.cut = match &settings.cut {
            None => CutBy::Off,
            Some(Hint::Auto) => CutBy::Auto,
            Some(Hint::Words { words }) => {
                self.words = words.clone();
                CutBy::Words
            }
            Some(Hint::Click { picture, on, off }) => {
                if picture.exists() {
                    self.clicking = Clicking { picture: Some(picture.clone()), on: on.clone(), off: off.clone(), ..Default::default() };
                    CutBy::Click
                } else {
                    CutBy::Auto
                }
            }
        };
        self.settings = settings;
        match quality {
            Some(q) => {
                self.settings.quality = q;
                self.start();
            }
            None => self.screen = Screen::Setup,
        }
    }

    /// Something went wrong: said in a box, and kept in the log.
    pub fn sorry(&mut self, title: &str, text: String) {
        log::note(format!("SAID: {title}. {text}"));
        self.trouble = Some((title.into(), text));
    }
    fn hear(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.news.try_recv() {
            let show = |name: &str, img: ColorImage| ctx.load_texture(name, img, egui::TextureOptions::LINEAR);
            let find = |items: &mut Vec<Item>, p: &Path| items.iter().position(|i| i.input.path == p);
            match m {
                Msg::Picture(p, img) => {
                    if let Some(i) = find(&mut self.items, &p) {
                        self.items[i].picture = Some(show("photo", img));
                    }
                }
                Msg::Bad(p, why) => {
                    if let Some(i) = find(&mut self.items, &p) {
                        self.items[i].bad = Some(why);
                    }
                }
                Msg::Blurry(list) => {
                    for it in &mut self.items {
                        if list.contains(&it.input.path) && it.bad.is_none() {
                            it.blurry = true;
                            it.use_it = false;
                        }
                    }
                }
                Msg::Clip(p, c) => {
                    if let Some(i) = find(&mut self.items, &p) {
                        self.items[i].clip = Some(c);
                    }
                }
                Msg::Moment(p, at, img) => {
                    if let Some(i) = find(&mut self.items, &p) {
                        if (self.items[i].asked - at).abs() < 0.02 {
                            self.items[i].picture = Some(show("clip", img));
                            self.moment(i);
                        }
                    }
                }
                Msg::Samples(p, s) => {
                    if let Some(i) = find(&mut self.items, &p) {
                        self.items[i].samples = Some(s);
                    }
                }
                Msg::ToClick(p, img) => {
                    self.clicking.picture = Some(p);
                    self.clicking.shown = Some(show("click", img));
                    self.clicking.note.clear();
                    if !self.clicking.on.is_empty() {
                        self.outline();
                    }
                }
                Msg::Large(p, img) => {
                    if let Some(l) = &mut self.looking {
                        l.got(p, img.map(|i| show("large", i)));
                    }
                }
                Msg::Outlined(turn, r) => {
                    if turn != 0 && turn != self.outline_turn {
                        continue;
                    }
                    self.clicking.working = false;
                    match r {
                        Ok(o) => {
                            let px = (0..o.on.len()).map(|i| {
                                let (x, y) = (i % o.w, i / o.w);
                                let on = |x: usize, y: usize| o.on[y * o.w + x] != 0;
                                let edge = on(x, y) && (x == 0 || y == 0 || x + 1 == o.w || y + 1 == o.h || !on(x - 1, y) || !on(x + 1, y) || !on(x, y - 1) || !on(x, y + 1));
                                if edge { egui::Color32::from_rgb(255, 190, 60) } else if on(x, y) { egui::Color32::TRANSPARENT } else { egui::Color32::from_black_alpha(120) }
                            });
                            self.clicking.outline = Some(show("outline", ColorImage::new([o.w, o.h], px.collect())));
                            self.clicking.note.clear();
                        }
                        Err(e) => self.clicking.note = e,
                    }
                }
                Msg::Step("points file", inside, note) => self.points.at = (inside, note),
                Msg::Step("clean", inside, note) => {
                    if let Some((_, n, f)) = self.open.as_mut().and_then(|o| o.cleaning.as_mut()) {
                        (*n, *f) = (note, inside);
                    }
                }
                Msg::Cleaned(id, r) => {
                    let Some(o) = self.open.as_mut().filter(|o| o.entry.id == id) else { continue };
                    o.cleaning = None;
                    match *r {
                        None => {}
                        Some(Err(e)) => self.sorry("The clean-up did not work", e),
                        Some(Ok((e, s, ready))) => {
                            // Edits made meanwhile stay.
                            o.entry.cleaned = e.cleaned;
                            o.scan.cleaned = s.cleaned;
                            o.measure();
                            if let Some(v) = &mut self.view {
                                let from = (v.around, v.above, v.away);
                                v.show_scan(&o.scan, ready);
                                (v.around, v.above, v.away) = from;
                            }
                            self.covers.remove(&id);
                            self.refresh_library();
                        }
                    }
                }
                Msg::Step(step, inside, note) => {
                    if step == "download" {
                        self.sam3.told(inside, note);
                    } else if let Some(r) = &mut self.run {
                        (r.step, r.inside, r.note) = (step, inside, note);
                    }
                }
                Msg::Live(s) => {
                    if let (Some(v), Some(_)) = (&mut self.view, &self.run) {
                        v.show_points(&s);
                    }
                }
                Msg::Built(r) => {
                    self.run = None;
                    self.refresh_library();
                    match *r {
                        Ok((e, s, v)) => self.show(e, s, v),
                        Err(why) => {
                            self.screen = Screen::Setup;
                            if !why.is_empty() {
                                self.sorry("No model this time", why);
                            }
                        }
                    }
                }
                Msg::Opened(r) => match *r {
                    Ok((e, s, v)) => self.show(e, s, v),
                    Err(why) => self.sorry("This scan could not be opened", why),
                },
                Msg::Cover(id, img) => {
                    let t = show("cover", img);
                    self.covers.insert(id, t);
                }
                Msg::Got(r) => self.sam3.done(r),
                Msg::Saved(r) => {
                    if let Some(o) = &mut self.open {
                        o.saving = false;
                        o.saved = Some(r);
                    }
                }
                Msg::Files(f) => self.add(f),
                Msg::Splats(f) => (self.points.file, self.points.told) = (Some(f), None),
                Msg::PointsTo(f) => self.save_points(f),
                Msg::PointsDone(r) => (self.points.job, self.points.told) = (None, r),
            }
        }
    }

    fn bar(&mut self, ui: &mut Ui) {
        let p = theme::paint(ui);
        egui::Panel::top("bar").frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin::symmetric(16, 8))).show(ui, |ui| {
            ui.horizontal(|ui| {
                if self.home(ui).clicked() {
                    self.screen = Screen::Add;
                    self.items.clear();
                    self.clicking = Clicking::default();
                    self.cut = CutBy::Off;
                    self.refresh_library();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if theme::icon(ui, "cog", "Settings", false).clicked() {
                        self.settings_open = true;
                    }
                    if theme::icon(ui, "info", "About", false).clicked() {
                        self.about = true;
                    }
                    if theme::icon(ui, "storage", "Storage", false).clicked() {
                        self.storage = true;
                    }
                    // One press goes to the other look. Settings has the computer's own too.
                    let dark = ui.visuals().dark_mode;
                    if theme::icon(ui, if dark { "sun" } else { "moon" }, if dark { "Use light colors" } else { "Use dark colors" }, false).clicked() {
                        self.prefs.theme = if dark { "light" } else { "dark" }.into();
                        self.prefs.write();
                        self.apply_theme(ui.ctx());
                    }
                    if self.prefs.log && theme::icon(ui, "log", "Hide the log", true).clicked() {
                        self.prefs.log = false;
                        self.prefs.write();
                    }
                });
            });
        });
    }
    /// The logo and the name, which lead back to the first screen.
    fn home(&self, ui: &mut Ui) -> egui::Response {
        let p = theme::paint(ui);
        let on = self.run.is_none();
        let name = ui.painter().layout_no_wrap("Roundabout".into(), egui::FontId::new(17.0, theme::strong()), p.ink);
        let (rect, r) = ui.allocate_exact_size(egui::vec2(28.0 + 10.0 + name.size().x + 20.0, 36.0), if on { egui::Sense::click() } else { egui::Sense::hover() });
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, "Roundabout"));
        if on && (r.hovered() || r.has_focus()) {
            ui.painter().rect_filled(rect, 6, p.hover);
        }
        egui::Image::new((self.logo.id(), egui::vec2(28.0, 28.0))).paint_at(ui, egui::Rect::from_min_size(rect.min + egui::vec2(6.0, 4.0), egui::vec2(28.0, 28.0)));
        ui.painter().galley(egui::pos2(rect.left() + 44.0, rect.center().y - name.size().y / 2.0), name, p.ink);
        if on { r.on_hover_text("Back to all scans").on_hover_cursor(egui::CursorIcon::PointingHand) } else { r }
    }
    /// The panel with the controls, on the side the person chose.
    pub fn side(&self, id: &'static str) -> egui::Panel {
        if self.prefs.side == Side::Left { egui::Panel::left(id) } else { egui::Panel::right(id) }.resizable(false)
    }
    /// Basic or Advanced, the same switch on every screen that has more to offer.
    pub fn depth_switch(&mut self, ui: &mut Ui) {
        if theme::choose(ui, &mut self.prefs.advanced, &[(false, "Basic"), (true, "Advanced")]) {
            self.prefs.write();
        }
    }

    fn boxes(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if let Some((title, text)) = self.trouble.clone() {
            let r = theme::modal(&ctx, "trouble", |ui| {
                ui.set_width(420.0);
                theme::heading(ui, &title);
                ui.label(text);
                ui.add_space(4.0);
                theme::main_button(ui, "OK", false, true).clicked()
            });
            if r.inner || r.should_close() {
                self.trouble = None;
            }
        }
        if let Some(id) = self.ask_delete.clone() {
            let name = self.library.iter().find(|e| e.id == id).map(|e| e.name.clone());
            let r = theme::modal(&ctx, "delete", |ui| {
                ui.set_width(420.0);
                theme::heading(ui, &name.as_ref().map_or("Delete every scan?".into(), |n| format!("Delete {n}?")));
                ui.label("The models are deleted for good. Your photos and videos stay where they are.");
                ui.add_space(4.0);
                ui.horizontal(|ui| (ui.button(RichText::new("Delete for good").color(theme::paint(ui).stop)).clicked(), ui.button("Keep").clicked())).inner
            });
            if r.inner.0 {
                let done = if id == "*" { library::clear().map(|_| ()) } else { library::delete(&id) };
                if let Err(e) = done {
                    self.sorry("Not everything could be deleted", in_words(&e));
                }
                if self.open.as_ref().is_some_and(|o| id == "*" || o.entry.id == id) {
                    self.open = None;
                    self.screen = Screen::Add;
                }
                self.refresh_library();
            }
            if r.inner.0 || r.inner.1 || r.should_close() {
                self.ask_delete = None;
            }
        } else if self.storage {
            let r = theme::modal(&ctx, "storage", |ui| {
                ui.set_width(460.0);
                theme::heading(ui, "Storage");
                let n = self.library.len();
                ui.label(format!("{n} {}, {} on this computer.", if n == 1 { "scan" } else { "scans" }, mb(library::size())));
                theme::soft(ui, library::folder().display().to_string());
                if self.sam3.section(ui) {
                    self.storage = false;
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(n > 0, egui::Button::new(RichText::new("Delete every scan").color(theme::paint(ui).stop))).clicked() {
                        self.ask_delete = Some("*".into());
                        self.storage = false;
                    }
                    ui.button("Close").clicked()
                })
                .inner
            });
            if r.inner || r.should_close() {
                self.storage = false;
            }
        } else if self.about {
            let r = theme::modal(&ctx, "about", |ui| {
                ui.set_width(520.0);
                theme::heading(ui, &format!("Roundabout {}", env!("CARGO_PKG_VERSION")));
                ui.label("Photos or a video of a small object in, a 3D model out. Everything runs on this computer, and no photo leaves it.");
                ui.label("MIT license. Built on work from WebSfM, SAM 2 by Meta (Apache 2.0), ONNX Runtime by Microsoft (MIT) and FFmpeg (LGPL). SAM 3 comes with Meta's own license and only if you ask for it.");
                ui.hyperlink_to("Source code and notices", "https://github.com/ealitt/roundabout/tree/main/desktop");
                ui.add_space(4.0);
                ui.button("Close").clicked()
            });
            if r.inner || r.should_close() {
                self.about = false;
            }
        }
        self.settings_box(&ctx);
        self.points_box(&ctx);
        self.look_large(&ctx);
        if let Some(post) = self.sam3.window(&ctx, &self.post) {
            self.aside(post);
        }
    }
}
pub fn mb(bytes: u64) -> String {
    if bytes >= 1_000_000_000 { format!("{:.1} GB", bytes as f64 / 1e9) } else { format!("{} MB", bytes.div_ceil(1_000_000)) }
}
impl Open {
    pub fn measure(&mut self) {
        let (lo, hi) = self.scan.edits.crop.unwrap_or_else(|| self.scan.turned());
        let k = self.scan.edits.mm_per_unit.unwrap_or(1.0) as f32;
        self.size = std::array::from_fn(|a| (hi[a] - lo[a]) * k);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.hear(ui.ctx());
        if self.run.is_none() {
            let dropped: Vec<PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
            if !dropped.is_empty() {
                if self.screen == Screen::Model {
                    self.items.clear();
                }
                self.add(dropped);
            }
        }
        if ui.ctx().input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) {
            self.settings_open = true;
        }
        self.bar(ui);
        self.log_panel(ui);
        match self.screen {
            Screen::Add => self.add_screen(ui),
            Screen::Setup => self.setup_screen(ui),
            Screen::Building => self.building_screen(ui),
            Screen::Model => self.model_screen(ui),
        }
        self.boxes(ui);
    }
    fn on_exit(&mut self) {
        if let Some(r) = &self.run {
            r.job.cancel();
        }
    }
}
