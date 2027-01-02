//! The five quality levels and the controls behind "Advanced". Everything a level changes is
//! in one table, and every control changes a single number of it. The screens, the command
//! line and the MCP server all read these tables.
use crate::matches::Compare;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Paint {
    /// Color on the corners of the mesh.
    Corners,
    /// A picture wrapped around it, this many pixels wide.
    Picture(u32),
}

#[derive(Clone, Debug)]
pub struct Level {
    pub id: &'static str,
    pub label: &'static str,
    pub summary: &'static str,
    /// Photos or video frames to place. Placing is quick and needs overlap.
    pub frames: usize,
    /// How many of them get a depth picture, the slow part.
    pub maps: usize,
    /// Long side for finding details, and details per photo.
    pub side: u32,
    pub points: usize,
    pub contrast: f32,
    pub compare: Compare,
    pub partners: usize,
    /// Place all photos at once, FlashSfM's way, in place of one after the other.
    pub flash: bool,
    /// Long side of a depth picture, photos compared for each, sweeps.
    pub depth_side: u32,
    pub sources: usize,
    pub sweeps: u32,
    pub window: i32,
    pub thorough: bool,
    /// Second looks, each with what the other photos measured.
    pub again: u32,
    pub agree: usize,
    pub alike: f32,
    pub thin: usize,
    pub mesh: u32,
    pub follow: f32,
    pub crumbs: f64,
    pub fill: bool,
    pub paint: Paint,
    /// Video: candidates looked at for every frame kept, and how picky the blur filter is.
    pub oversample: f64,
    pub strict: f64,
    /// Work on the graphics card.
    pub card: bool,
}

const BASE: Level = Level {
    id: "",
    label: "",
    summary: "",
    frames: 90,
    maps: 32,
    side: 1200,
    points: 3500,
    contrast: 0.01,
    compare: Compare::Auto,
    partners: 28,
    flash: false,
    depth_side: 400,
    sources: 4,
    sweeps: 3,
    window: 3,
    thorough: false,
    again: 1,
    agree: 2,
    alike: 0.1,
    thin: 1,
    mesh: 7,
    follow: 4.0,
    crumbs: 0.05,
    fill: true,
    paint: Paint::Corners,
    oversample: 6.0,
    strict: 1.0,
    card: true,
};

pub const LEVELS: [Level; 5] = [
    Level { id: "preview", label: "Preview", summary: "Checks that your photos work. Do this first.", ..BASE },
    Level { id: "low", label: "Low", summary: "A quick, simple model.", frames: 110, maps: 44, side: 1600, points: 5000, depth_side: 560, sources: 5, mesh: 7, paint: Paint::Picture(2048), ..BASE },
    Level { id: "medium", label: "Medium", summary: "The everyday choice for prints and class work.", frames: 140, maps: 64, side: 2400, points: 8000, depth_side: 800, sources: 7, sweeps: 4, thorough: true, mesh: 8, paint: Paint::Picture(4096), ..BASE },
    Level { id: "high", label: "High", summary: "Fine detail. Needs sharp photos.", frames: 200, maps: 110, side: 3200, points: 12000, depth_side: 1280, sources: 8, sweeps: 5, thorough: true, mesh: 9, paint: Paint::Picture(8192), ..BASE },
    Level { id: "extra", label: "Extra high", summary: "Everything your photos hold. Slow and heavy.", frames: 320, maps: 180, side: 4800, points: 20000, depth_side: 2000, sources: 10, sweeps: 5, thorough: true, again: 2, mesh: 10, paint: Paint::Picture(8192), ..BASE },
];

pub enum Kind {
    Number { min: f64, max: f64, step: f64, unit: &'static str },
    Choice(&'static [(&'static str, &'static str)]),
    Toggle,
}
/// One control.
pub struct Lever {
    pub id: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    pub kind: Kind,
    get: fn(&Level) -> Value,
    set: fn(&mut Level, &Value),
}
const fn number(min: f64, max: f64, step: f64, unit: &'static str) -> Kind {
    Kind::Number { min, max, step, unit }
}
fn n(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

const VIDEO: &str = "Video";
const PLACE: &str = "Placing the photos";
const DEPTH: &str = "Measuring depth";
const SURFACE: &str = "Building the surface";
const DEVICE: &str = "This computer";
const FAINT: [f32; 6] = [0.0, 0.03, 0.017, 0.01, 0.005, 0.0025];

pub const LEVERS: &[Lever] = &[
    Lever { id: "frames", group: VIDEO, label: "Photos or frames to use", about: "More close gaps. Fewer build faster.", kind: number(20.0, 600.0, 10.0, ""), get: |l| json!(l.frames), set: |l, v| l.frames = n(v) as usize },
    Lever { id: "candidates", group: VIDEO, label: "Frames looked at for each one kept", about: "The sharpest of each group stays. More finds sharper ones and reads the video more slowly.", kind: number(1.0, 20.0, 1.0, ""), get: |l| json!(l.oversample), set: |l, v| l.oversample = n(v) },
    Lever { id: "strict", group: VIDEO, label: "Leave out blurry pictures", about: "0 keeps all of them. Higher drops more, video frames and photos alike.", kind: number(0.0, 1.6, 0.1, ""), get: |l| json!(l.strict), set: |l, v| l.strict = n(v) },
    Lever { id: "flash", group: PLACE, label: "Place all photos at once (FlashSfM)", about: "Quicker. It compares fewer details and chooses by itself which photos to compare. If too few photos find their place, the usual way takes over.", kind: Kind::Toggle, get: |l| json!(l.flash), set: |l, v| l.flash = v.as_bool().unwrap_or(l.flash) },
    Lever { id: "side", group: PLACE, label: "Photo size for finding details", about: "Larger finds more to follow and takes longer.", kind: number(600.0, 6400.0, 200.0, "px"), get: |l| json!(l.side), set: |l, v| l.side = n(v) as u32 },
    Lever { id: "points", group: PLACE, label: "Details per photo", about: "Raise it when too few photos are placed.", kind: number(1000.0, 40000.0, 500.0, ""), get: |l| json!(l.points), set: |l, v| l.points = n(v) as usize },
    Lever { id: "faint", group: PLACE, label: "Faint detail", about: "Higher also follows weak marks, as on plain or smooth objects.", kind: number(1.0, 5.0, 1.0, ""), get: |l| json!(FAINT.iter().position(|f| *f == l.contrast).unwrap_or(3)), set: |l, v| l.contrast = FAINT[(n(v) as usize).clamp(1, 5)] },
    Lever { id: "compare", group: PLACE, label: "Compare photos", about: "Every pair is surest, and slow past 200 photos.", kind: Kind::Choice(&[("auto", "Look-alikes"), ("every", "Every pair"), ("in-order", "In the order taken")]), get: |l| serde_json::to_value(l.compare).unwrap(), set: |l, v| l.compare = serde_json::from_value(v.clone()).unwrap_or(l.compare) },
    Lever { id: "partners", group: PLACE, label: "Look-alikes per photo", about: "How many photos each one is compared with in full.", kind: number(6.0, 100.0, 2.0, ""), get: |l| json!(l.partners), set: |l, v| l.partners = n(v) as usize },
    Lever { id: "maps", group: DEPTH, label: "Depth pictures", about: "How many photos are measured for depth, the slowest step.", kind: number(8.0, 400.0, 2.0, ""), get: |l| json!(l.maps), set: |l, v| l.maps = n(v) as usize },
    Lever { id: "depth-size", group: DEPTH, label: "Depth detail", about: "Size of each depth picture. Twice the size takes four times as long.", kind: number(240.0, 3200.0, 40.0, "px"), get: |l| json!(l.depth_side), set: |l, v| l.depth_side = n(v) as u32 },
    Lever { id: "neighbors", group: DEPTH, label: "Photos compared for depth", about: "More makes depth steadier and slower.", kind: number(2.0, 16.0, 1.0, ""), get: |l| json!(l.sources), set: |l, v| l.sources = n(v) as usize },
    Lever { id: "sweeps", group: DEPTH, label: "Rounds of refining", about: "More sharpens depth, less each time.", kind: number(1.0, 10.0, 1.0, ""), get: |l| json!(l.sweeps), set: |l, v| l.sweeps = n(v) as u32 },
    Lever { id: "window", group: DEPTH, label: "Patch size", about: "Larger steadies plain areas and rounds off edges.", kind: number(2.0, 5.0, 1.0, ""), get: |l| json!(l.window), set: |l, v| l.window = n(v) as i32 },
    Lever { id: "thorough", group: DEPTH, label: "Thorough comparison", about: "Weighs the photos for every pixel. Only on a graphics card.", kind: Kind::Toggle, get: |l| json!(l.thorough), set: |l, v| l.thorough = v.as_bool().unwrap_or(l.thorough) },
    Lever { id: "again", group: DEPTH, label: "Second looks", about: "Each measures again with what the other photos found. Many more points on plain areas, fewer stray ones, more time. 0 is off.", kind: number(0.0, 3.0, 1.0, ""), get: |l| json!(l.again), set: |l, v| l.again = n(v) as u32 },
    Lever { id: "agree", group: DEPTH, label: "Photos that must agree", about: "Lower keeps more points and more noise. Higher keeps only sure ones.", kind: number(1.0, 6.0, 1.0, ""), get: |l| json!(l.agree), set: |l, v| l.agree = n(v) as usize },
    Lever { id: "alike", group: DEPTH, label: "How alike they must look", about: "Lower keeps plain and shiny areas. Higher drops doubtful ones.", kind: number(0.0, 80.0, 5.0, "%"), get: |l| json!((l.alike * 100.0).round()), set: |l, v| l.alike = n(v) as f32 / 100.0 },
    Lever { id: "thin", group: DEPTH, label: "Use every nth depth pixel", about: "1 uses all. Higher needs much less memory.", kind: number(1.0, 4.0, 1.0, ""), get: |l| json!(l.thin), set: |l, v| l.thin = n(v) as usize },
    Lever { id: "mesh", group: SURFACE, label: "Mesh detail", about: "Each step makes about four times the triangles.", kind: number(5.0, 11.0, 1.0, ""), get: |l| json!(l.mesh), set: |l, v| l.mesh = n(v) as u32 },
    Lever { id: "follow", group: SURFACE, label: "Follow the points", about: "Lower is smoother. Higher is closer to the points, noise included.", kind: number(0.0, 16.0, 1.0, ""), get: |l| json!(l.follow), set: |l, v| l.follow = n(v) as f32 },
    Lever { id: "crumbs", group: SURFACE, label: "Drop pieces smaller than", about: "Share of the whole model. 0 keeps every loose piece.", kind: number(0.0, 30.0, 1.0, "%"), get: |l| json!((l.crumbs * 100.0).round()), set: |l, v| l.crumbs = n(v) / 100.0 },
    Lever { id: "fill", group: SURFACE, label: "Fill what no photo saw", about: "Only with Cut out the object. Closes unseen parts by their outlines.", kind: Kind::Toggle, get: |l| json!(l.fill), set: |l, v| l.fill = v.as_bool().unwrap_or(l.fill) },
    Lever {
        id: "color",
        group: SURFACE,
        label: "Color",
        about: "Photo color takes longer and more memory.",
        kind: Kind::Choice(&[("corners", "On the mesh"), ("2048", "Photo, small"), ("4096", "Photo, medium"), ("8192", "Photo, large")]),
        get: |l| match l.paint { Paint::Corners => json!("corners"), Paint::Picture(s) => json!(s.to_string()) },
        set: |l, v| l.paint = v.as_str().and_then(|s| s.parse().ok()).map_or(Paint::Corners, Paint::Picture),
    },
    Lever { id: "card", group: DEVICE, label: "Use the graphics card", about: "Turn it off when builds fail or the screen stutters.", kind: Kind::Toggle, get: |l| json!(l.card), set: |l, v| l.card = v.as_bool().unwrap_or(l.card) },
];

/// The person's own values, by control.
pub type Own = BTreeMap<String, Value>;

impl Lever {
    pub fn get(&self, l: &Level) -> Value {
        (self.get)(l)
    }
    /// The value, in the form the control keeps, or a sentence a person can act on.
    pub fn check(&self, v: &Value) -> Result<Value> {
        match &self.kind {
            Kind::Toggle => v.as_bool().map(Value::Bool).ok_or_else(|| anyhow::anyhow!("{} must be true or false", self.id)),
            Kind::Choice(c) => {
                let s = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
                if !c.iter().any(|x| x.0 == s) {
                    bail!("{} must be one of {}", self.id, c.iter().map(|x| x.0).collect::<Vec<_>>().join(", "));
                }
                Ok(json!(s))
            }
            Kind::Number { min, max, .. } => {
                let x = v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()));
                match x {
                    Some(x) if x >= *min && x <= *max => Ok(json!(x)),
                    _ => bail!("{} must be a number from {min} to {max}", self.id),
                }
            }
        }
    }
}
pub fn lever(id: &str) -> Result<&'static Lever> {
    LEVERS.iter().find(|l| l.id == id).ok_or_else(|| anyhow::anyhow!("There is no control called {id}. Use one of: {}", LEVERS.iter().map(|l| l.id).collect::<Vec<_>>().join(", ")))
}

pub fn level(id: &str) -> Result<Level> {
    LEVELS.iter().find(|l| l.id == id).cloned().ok_or_else(|| anyhow::anyhow!("Quality must be one of {}", LEVELS.iter().map(|l| l.id).collect::<Vec<_>>().join(", ")))
}
/// The level with the person's own values in place of its numbers.
pub fn tuned(id: &str, own: &Own) -> Result<Level> {
    let mut l = level(id)?;
    for (k, v) in own {
        let c = lever(k)?;
        (c.set)(&mut l, &c.check(v)?);
    }
    Ok(l)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_control_reads_back_what_it_was_given() {
        for l in LEVERS {
            for base in &LEVELS {
                let now = l.get(base);
                assert_eq!(l.check(&now).unwrap().to_string().trim_end_matches(".0"), now.to_string().trim_end_matches(".0"), "{}", l.id);
                let other = match &l.kind {
                    Kind::Toggle => json!(!now.as_bool().unwrap()),
                    Kind::Choice(c) => json!(c.iter().find(|x| json!(x.0) != now).unwrap().0),
                    Kind::Number { min, max, .. } => json!(if now.as_f64() == Some(*min) { *max } else { *min }),
                };
                let t = tuned(base.id, &Own::from([(l.id.to_string(), other.clone())])).unwrap();
                assert_eq!(l.get(&t).as_f64(), other.as_f64(), "{}", l.id);
                assert_ne!(l.get(&t), now, "{}", l.id);
            }
        }
        assert!(tuned("high", &Own::from([("agree".into(), json!(99))])).is_err());
        assert!(tuned("huge", &Own::new()).is_err());
    }
}
