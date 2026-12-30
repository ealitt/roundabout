//! What a running build tells the outside, and how it is told to stop.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Why a build stopped, in words for the person, with what to try next.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Trouble {
    pub code: &'static str,
    pub title: &'static str,
    pub advice: &'static str,
    pub detail: String,
}
impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} {}", self.title, self.advice)?;
        if !self.detail.is_empty() {
            write!(f, " ({})", self.detail)?;
        }
        Ok(())
    }
}
impl std::error::Error for Trouble {}

const TROUBLES: &[(&str, &str, &str)] = &[
    ("cancelled", "Stopped.", "Nothing was changed. Start again whenever you like."),
    ("too-few", "There are too few photos to build from.", "Add more, so that each part of the object shows in at least three."),
    ("unreadable", "These files could not be opened.", "Use JPEG, PNG, TIFF, WebP or HEIC photos, or a video from your phone."),
    ("no-ffmpeg", "Reading this file needs FFmpeg, which was not found.", "Put ffmpeg next to Roundabout or install it, then try again. JPEG and PNG photos work without it."),
    ("no-features", "The photos show too little to hold on to.", "Shoot in even light, keep the object in focus, and put it on newspaper or a patterned cloth."),
    ("no-matches", "The photos do not overlap enough.", "Move in small steps, so that each photo shares about two thirds of its view with the one before."),
    ("no-cameras", "The photos could not be placed around the object.", "Take more photos in between, all the way around, and avoid plain or shiny backgrounds."),
    ("no-depth", "The photos were placed, but no surface could be measured.", "Shiny, see-through or plain objects do this. Dust them with powder, or use more light."),
    ("photos-disagree", "The photos show the object in different positions.", "Leave the object still while you walk around it. If you turned it over, build each side on its own."),
    ("no-pick", "The object could not be outlined.", "Click on its middle, in a photo that shows all of it."),
    ("no-words", "SAM 3 did not find that in the photos.", "Try a plainer name, like \"cup\", or click on the object instead."),
    ("sam3-terms", "SAM 3 needs your yes to Meta's license first.", "Read and accept it under Cut out the object, or click on the object, which works without SAM 3."),
    ("no-surface", "The points did not make a closed surface.", "Take more photos of the sides that are missing."),
];

pub fn trouble(code: &str, detail: impl Into<String>) -> anyhow::Error {
    let t = TROUBLES.iter().find(|t| t.0 == code).unwrap_or(&("failed", "Something went wrong.", "Try again, or try a lower quality."));
    Trouble { code: t.0, title: t.1, advice: t.2, detail: detail.into() }.into()
}

/// The model as it grows, for the 3D view.
#[derive(Clone, Default)]
pub struct Snapshot {
    pub eyes: Vec<[f32; 3]>,
    pub up: [f32; 3],
    pub points: Vec<[f32; 3]>,
    pub colors: Vec<[u8; 3]>,
}

pub enum Event {
    Progress { step: &'static str, fraction: f32, note: String },
    Live(Snapshot),
    Log(String),
}

pub struct Job {
    stop: AtomicBool,
    sink: Box<dyn Fn(Event) + Send + Sync>,
    begun: Instant,
    pub spent: Mutex<Vec<(&'static str, f64)>>,
}
impl Job {
    pub fn new(sink: impl Fn(Event) + Send + Sync + 'static) -> Arc<Job> {
        Arc::new(Job { stop: AtomicBool::new(false), sink: Box::new(sink), begun: Instant::now(), spent: Mutex::new(vec![]) })
    }
    pub fn quiet() -> Arc<Job> {
        Job::new(|_| {})
    }
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed)
    }
    pub fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    pub fn check(&self) -> anyhow::Result<()> {
        if self.cancelled() { Err(trouble("cancelled", "")) } else { Ok(()) }
    }
    pub fn progress(&self, step: &'static str, fraction: f64, note: impl Into<String>) {
        (self.sink)(Event::Progress { step, fraction: fraction.clamp(0.0, 1.0) as f32, note: note.into() })
    }
    pub fn live(&self, s: Snapshot) {
        (self.sink)(Event::Live(s))
    }
    pub fn log(&self, text: impl AsRef<str>) {
        crate::log::note(format!("  {}", text.as_ref()));
        (self.sink)(Event::Log(format!("{:7.1}s  {}", self.begun.elapsed().as_secs_f64(), text.as_ref())))
    }
    /// Runs one step, notes how long it took, and stops first if the person asked to.
    pub fn step<T>(&self, step: &'static str, run: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
        self.check()?;
        self.progress(step, 0.0, "");
        crate::log::note(format!("{step}: started"));
        let t = Instant::now();
        let out = run();
        let took = t.elapsed().as_secs_f64();
        let (used, all) = crate::log::memory();
        let how = out.as_ref().err().map_or("done".to_string(), |e| format!("FAILED, {e:#},"));
        crate::log::note(format!("{step}: {how} in {took:.1} s, {:.1} of {:.0} GB memory in use", used as f64 / 1e9, all as f64 / 1e9));
        self.spent.lock().unwrap().push((step, took));
        self.check()?;
        out
    }
}
