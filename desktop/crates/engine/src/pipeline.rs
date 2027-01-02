//! One build, from files to a finished model.
use crate::depth::{self, Plan};
use crate::ffmpeg::{self, Range};
use crate::fuse::{fuse, seen_through, Agree, Cloud};
use crate::gpu::Gpu;
use crate::job::{trouble, Job, Snapshot};
use crate::model::{Edits, Eye, Facts, Scan};
use crate::photos::{self, Photo};
use crate::quality::{self, Level, Own, Paint};
use crate::segment::{self, Hint};
use crate::sharp::{self, Why};
use crate::views::{self, Cam, Focus};
use crate::{carve, features, flash, matches, object, paint, sfm, solid};
use anyhow::Result;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Steps in order, how much of the time each takes, and what the person reads.
pub const STEPS: &[(&str, f32, &str)] = &[
    ("frames", 0.08, "Choosing sharp pictures"),
    ("features", 0.14, "Finding details"),
    ("matching", 0.08, "Comparing pictures"),
    ("placing", 0.14, "Placing pictures around the object"),
    ("flatten", 0.03, "Straightening pictures"),
    ("depth", 0.26, "Measuring depth"),
    ("points", 0.05, "Joining points"),
    ("cutout", 0.06, "Cutting out the object"),
    ("object", 0.03, "Finding the object"),
    ("surface", 0.07, "Building the surface"),
    ("color", 0.06, "Adding color"),
];
/// How far the whole build is when `step` is at `fraction`.
pub fn overall(step: &str, fraction: f32) -> f32 {
    let mut sum = 0.0;
    for (id, share, _) in STEPS {
        if *id == step {
            return sum + share * fraction;
        }
        sum += share;
    }
    sum
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Input {
    pub path: PathBuf,
    /// For a video: the part to use.
    #[serde(default)]
    pub range: Range,
    /// For a video: frames to look at each second. None: enough for the quality level.
    #[serde(default)]
    pub rate: Option<f64>,
}
impl Input {
    pub fn new(path: impl Into<PathBuf>) -> Input {
        Input { path: path.into(), range: Range::default(), rate: None }
    }
    pub fn is_video(&self) -> bool {
        photos::kind_of(&self.path) == Some("video")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub quality: String,
    pub own: Own,
    pub remove_table: bool,
    pub flat_base: bool,
    /// Cut the object out of its surroundings.
    pub cut: Option<Hint>,
    /// The object was turned in front of a camera that stood still. Needs a cut-out.
    pub turntable: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { quality: "preview".into(), own: Own::new(), remove_table: true, flat_base: true, cut: None, turntable: false }
    }
}

/// What happened to each file or frame, for the person to look at.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Sorted {
    pub kept: usize,
    pub blurry: usize,
    pub still: usize,
    pub exposure: usize,
    pub sharper: usize,
    pub unreadable: Vec<String>,
}

/// The pictures to build from: photos as they are, and the best frames of each video,
/// written into `work`.
pub fn collect(inputs: &[Input], level: &Level, hint: Option<&Hint>, work: &Path, job: &Job) -> Result<(Vec<Photo>, Sorted)> {
    let mut sorted = Sorted::default();
    let (videos, stills): (Vec<&Input>, Vec<&Input>) = inputs.iter().partition(|i| i.is_video());
    let (mut list, bad) = photos::probe_all(&stills.iter().map(|i| i.path.clone()).collect::<Vec<_>>());
    sorted.unreadable = bad;
    // Photos first. Too many: evenly spaced ones, which keeps the overlap.
    let room = if videos.is_empty() { level.frames } else { (level.frames * list.len() / (list.len() + 60 * videos.len()).max(1)).max(level.frames / 3) };
    if list.len() > room {
        let n = list.len();
        job.log(format!("{room} of {n} photos, evenly spaced"));
        let picked = |p: &Photo| matches!(hint, Some(Hint::Click { picture, .. }) if p.path == *picture);
        let own = list.iter().find(|p| picked(p)).cloned();
        list = (0..room).map(|i| list[i * n / room].clone()).collect();
        if let Some(o) = own.filter(|_| !list.iter().any(picked)) {
            list.push(o);
        }
    }
    let left = level.frames.saturating_sub(list.len()).max(20);
    let mut clips = vec![];
    for v in &videos {
        match ffmpeg::probe(&v.path) {
            Ok(c) => clips.push((*v, c)),
            Err(e) if ffmpeg::find().is_none() => return Err(e),
            Err(e) => {
                job.log(format!("{e:#}"));
                sorted.unreadable.push(v.path.display().to_string());
            }
        }
    }
    let total: f64 = clips.iter().map(|(v, c)| v.range.seconds(c)).sum();
    for (k, (v, clip)) in clips.iter().enumerate() {
        let seconds = v.range.seconds(clip);
        let count = ((left as f64 * seconds / total).round() as usize).clamp(8, 1000);
        let rate = v.rate.unwrap_or(count as f64 * level.oversample.max(1.0) / seconds).clamp(0.2, clip.fps);
        let samples = ffmpeg::survey(&v.path, v.range, rate, clip, job)?;
        let why = sharp::pick(&samples, count, level.strict);
        let tally = |w: Why| why.iter().filter(|x| **x == w).count();
        sorted.sharper += tally(Why::Sharper);
        sorted.blurry += tally(Why::Blurry);
        sorted.still += tally(Why::Still);
        sorted.exposure += tally(Why::Exposure);
        let chosen: Vec<usize> = (0..why.len()).filter(|i| why[*i] == Why::Kept).collect();
        job.log(format!("{}: {} of {} frames kept, {} blurry, {} standing still", v.path.display(), chosen.len(), samples.len(), tally(Why::Blurry), tally(Why::Still)));
        if chosen.is_empty() {
            continue;
        }
        let made = ffmpeg::extract(&v.path, v.range, rate, &chosen, level.side.max(1920), work, &format!("clip{}", k + 1), job)?;
        let (mut frames, _) = photos::probe_all(&made);
        // Every frame of a clip came through the same lens, a wider one than the photos'.
        frames.iter_mut().for_each(|f| f.camera = format!("clip {k}"));
        // A still taken from the clip, to click on, came through that lens too.
        list.iter_mut().filter(|p| still_of(&p.path, &v.path)).for_each(|p| p.camera = format!("clip {k}"));
        list.append(&mut frames);
    }
    sorted.kept = list.len();
    if list.len() < 3 {
        return Err(trouble(if list.is_empty() && !sorted.unreadable.is_empty() { "unreadable" } else { "too-few" }, format!("{} usable pictures", list.len())));
    }
    Ok((list, sorted))
}

/// Stills to click on carry the name of their clip: "clip.mp4 at 3.20.jpg".
pub fn still_name(clip: &Path, at: f64) -> String {
    format!("{} at {at:.2}.jpg", clip.file_name().unwrap_or_default().to_string_lossy())
}
fn still_of(still: &Path, clip: &Path) -> bool {
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    name(still).starts_with(&format!("{} at ", name(clip)))
}

/// Memory this computer has, in bytes.
fn memory() -> u64 {
    let mut s = sysinfo::System::new();
    s.refresh_memory();
    s.total_memory().max(2 << 30)
}

/// The points, for the 3D view.
fn show(job: &Job, cloud: &Cloud, focus: &Focus, cams: &[Cam]) {
    let step = (cloud.len() / 60_000).max(1);
    let c = focus.center.map(|v| v as f32);
    let up = cams.iter().fold([0.0f32; 3], |s, c| std::array::from_fn(|a| s[a] - c.pose.r[1][a] as f32));
    job.live(Snapshot {
        eyes: cams.iter().map(|c| c.center.map(|v| v as f32)).collect(),
        up,
        points: cloud.pos.iter().step_by(step).map(|p| std::array::from_fn(|a| p[a] + c[a])).collect(),
        colors: cloud.col.iter().step_by(step).copied().collect(),
    });
}

/// Sets photographed in one position stay under 7%; one that was turned over partway had 17%.
const MOVED: f64 = 0.1;

pub struct Built {
    pub scan: Scan,
    pub sorted: Sorted,
}

pub fn build(inputs: &[Input], settings: &Settings, gpu: Option<&Gpu>, work: &Path, job: &Job) -> Result<Built> {
    let begun = Instant::now();
    let mut level = quality::tuned(&settings.quality, &settings.own)?;
    let gpu = gpu.filter(|_| level.card);
    let device = gpu.map_or("processor".to_string(), |g| g.card().name);
    job.log(format!("{} quality on {device}, {} cores", level.label, rayon::current_num_threads()));

    let mut hint = settings.cut.clone();
    let mut inputs = inputs.to_vec();
    // The picture that was clicked on has to be in the set.
    if let Some(Hint::Click { picture, .. }) = &hint {
        if !inputs.iter().any(|i| i.path == *picture) {
            inputs.push(Input::new(picture));
        }
    }
    let (mut photos, mut sorted) = job.step("frames", || collect(&inputs, &level, hint.as_ref(), work, job))?;
    let given = photos.len();
    let mut ready_masks = None;
    if settings.turntable {
        let h = hint.take().unwrap_or(Hint::Auto);
        let (p, m) = job.step("frames", || segment::paint_over(&photos, &h, gpu.is_some(), &work.join("cut"), job))?;
        photos = p;
        ready_masks = Some(m);
    }
    let mut set = job.step("features", || {
        std::thread::scope(|s| {
            if let Some(g) = gpu.filter(|_| level.flash) {
                let n = photos.len();
                s.spawn(move || flash::warm(g, n));
            }
            features::find_all(&photos, level.side, level.points, level.contrast, gpu, job)
        })
    })?;
    // Photos that are far blurrier than the rest do harm in every later step.
    let stay = sharp::pick_photos(&set.sharp, level.strict);
    let go = stay.iter().filter(|s| !**s).count();
    if go > 0 && photos.len() - go >= 3 {
        sorted.blurry += go;
        sorted.kept -= go;
        photos = photos.into_iter().zip(&stay).filter(|p| *p.1).map(|p| p.0).collect();
        set.keep(&stay);
        job.log(format!("{go} blurry photos left out"));
    }
    if photos.len() < 3 {
        return Err(trouble("too-few", ""));
    }
    let few = |m: &Result<sfm::Model>| m.as_ref().map_or(0, |m| m.placed()) * 10 < photos.len() * 6;
    let mut placed_by = None;
    let mut model = Err(anyhow::anyhow!("not tried"));
    if level.flash {
        let matcher = flash::Matcher::new(&set, gpu, job);
        model = job.step("matching", || matcher.first()).and_then(|m| job.step("placing", || flash::place(&set, m, &matcher, job)));
        job.check()?;
        let had = model.as_ref().map_or(0, |m| m.placed());
        if few(&model) {
            job.log(format!("FlashSfM placed {had} of {}, so the usual way takes over", photos.len()));
        }
        placed_by = Some("FlashSfM".to_string());
    }
    if few(&model) {
        let pairs = job.step("matching", || matches::match_all(&set, level.compare, Some(level.partners), gpu, job))?;
        let usual = job.step("placing", || sfm::place(&set.shots, &pairs, job));
        let had = model.as_ref().map_or(0, |m| m.placed());
        if had <= usual.as_ref().map_or(0, |m| m.placed()) {
            placed_by = level.flash.then(|| format!("the usual way, since FlashSfM placed {had} of {}", photos.len()));
            model = usual;
        }
    }
    // Too few of them found a place: more and fainter details, every pair compared.
    if few(&model) && !job.cancelled() && photos.len() <= 250 {
        let had = model.as_ref().map_or(0, |m| m.placed());
        job.log(format!("{had} of {} placed, once more with fainter details and every pair", photos.len()));
        let again = job.step("features", || features::find_all(&photos, (level.side * 4 / 3).max(1600), level.points * 2, level.contrast * 0.5, gpu, job)).and_then(|s| {
            let p = job.step("matching", || matches::match_all(&s, matches::Compare::Every, None, gpu, job))?;
            let m = job.step("placing", || sfm::place(&s.shots, &p, job))?;
            Ok((s, m))
        });
        match again {
            Ok((s, m)) if m.placed() > had => {
                set.shots = s.shots;
                placed_by = level.flash.then(|| format!("the usual way with every pair compared, since {had} of {} were placed before", photos.len()));
                model = Ok(m);
            }
            Err(e) if job.cancelled() => return Err(e),
            _ => {}
        }
    }
    let model = model?;
    if let Some(g) = gpu {
        g.tidy();
    }
    job.log(format!("{} of {} pictures placed, {} points, {:.2} px apart", model.placed(), photos.len(), model.points.len(), model.error));
    let all = views::cams(&model, &set.shots);
    let focus = views::focus(&all).ok_or_else(|| trouble("no-cameras", format!("{} of {} placed", all.len(), photos.len())))?;

    // The photos to measure: spread around the object.
    let mut some: Vec<Cam> = views::spread_views(&all, level.maps).into_iter().map(|i| all[i].clone()).collect();
    if let Some(Hint::Click { picture, .. }) = &hint {
        let key = picture.file_name().unwrap_or_default().to_string_lossy();
        if !some.iter().any(|c| c.name == key) {
            some.extend(all.iter().find(|c| c.name == key).cloned());
        }
    }
    // About 24 bytes for each pixel of each of them, and at most half the memory.
    let most = memory() / 2 / (some.len() as u64 * 24);
    let (w, h) = photos[some[0].photo].size_at(level.depth_side);
    let pixels = w as u64 * h as u64;
    if pixels > most {
        let k = (most as f64 / pixels as f64).sqrt();
        level.depth_side = ((level.depth_side as f64 * k) as u32 / 16 * 16).max(400);
        job.log(format!("Depth at {} px, so that it fits in memory", level.depth_side));
    }
    let flats = job.step("flatten", || views::load_flat(&photos, &some, level.depth_side, job))?;
    let plan = Plan { sources: level.sources, sweeps: level.sweeps, radius: level.window, step: 1 + (level.window > 3) as i32, thorough: level.thorough, again: level.again };
    let tasks = depth::tasks(&model, &some, &focus, &plan);
    if tasks.is_empty() {
        return Err(trouble("no-depth", "no two photos look at the same part"));
    }
    let (mut maps, flats) = job.step("depth", || depth::measure(flats, &tasks, plan, 1.0 - level.alike, gpu, job))?;
    let cloud = job.step("points", || {
        let agree = Agree { least: level.agree, thin: level.thin };
        let c = fuse(&mut maps, &flats, &tasks, &focus, agree, job)?;
        // Sure points beat many points, but none at all help nobody.
        if c.len() < 3000 && level.agree > 1 {
            job.log(format!("Only {} points, so one other photo is enough", c.len()));
            return fuse(&mut maps, &flats, &tasks, &focus, Agree { least: 1, thin: 1 }, job);
        }
        Ok(c)
    })?;
    let through = seen_through(&maps, &flats, &cloud, &focus);
    job.log(format!("{:.1}% of the points are seen through by other photos", through * 100.0));
    drop(maps);
    drop(flats);
    job.log(format!("{} points", cloud.len()));
    if cloud.len() < 200 {
        return Err(trouble("no-depth", format!("{} points", cloud.len())));
    }
    show(job, &cloud, &focus, &all);

    let shape = object::Shape { remove_table: settings.remove_table, flat_base: settings.flat_base, fill: level.fill };
    // A cut-out that fails costs the cut-out, not the model.
    let mut missed = None;
    let cut = match (ready_masks, &hint) {
        (Some(m), _) => Some(m),
        (_, None) => None,
        (_, Some(h)) => match job.step("cutout", || segment::cut_out(&segment::Scene { cams: &some, photos: &photos, focus: &focus, cloud: &cloud, shape }, h, gpu.is_some(), job)) {
            Ok(c) if !c.is_empty() => Some(c),
            Err(e) if job.cancelled() => return Err(e),
            other => {
                let why = other.err().map_or("No photo gave an outline.".to_string(), |e| e.to_string());
                job.log(format!("Built without the cut-out: {why}"));
                missed = Some(why);
                None
            }
        },
    };
    let ready = job.step("object", || Ok(object::prepare(&cloud, &some, &focus, shape, cut.as_ref(), cut.as_ref().is_some_and(|c| c.len() == 1))))?;
    drop(cloud);
    job.log(format!("{:?}", ready.report));
    let (mut mesh, shell, guessed) = job.step("surface", || {
        // Fine cells can break where coarse ones hold, so less detail is the next try.
        let mut detail = level.mesh;
        loop {
            match object::surface(&ready, detail, level.follow, level.crumbs, job) {
                Ok(s) => {
                    job.progress("surface", 0.8, "");
                    let (m, shell) = object::close(s.mesh, ready.report.base, s.open);
                    if !m.tri.is_empty() {
                        return Ok((m, shell, s.guessed));
                    }
                }
                Err(e) if detail <= 6 || job.cancelled() => return Err(e),
                Err(e) => job.log(format!("{e:#}")),
            }
            if detail <= 5 {
                return Err(trouble("no-surface", ""));
            }
            detail -= 1;
            job.log(format!("Once more at mesh detail {detail}"));
        }
    })?;
    let looks: Vec<carve::View> = some.iter().map(|c| carve::View::of(c, &ready.frame)).collect();
    let side = match level.paint {
        Paint::Corners => None,
        Paint::Picture(s) => Some(s),
    };
    let wrapped = job.step("color", || paint::paint(&mut mesh, &looks, &photos, side, job))?;
    let check = solid::inspect(&mesh);
    let spent = job.spent.lock().unwrap().iter().map(|(k, v)| (k.to_string(), *v)).collect();
    let eyes = all.iter().map(|c| Eye { name: c.name.clone(), at: carve::View::of(c, &ready.frame).eye().map(|v| v as f32) }).collect();
    let facts = Facts {
        quality: settings.quality.clone(),
        given,
        used: photos.len(),
        placed: model.placed(),
        measured: tasks.len(),
        points: ready.measured,
        triangles: check.triangles,
        seconds: begun.elapsed().as_secs_f64(),
        spent,
        report: ready.report.clone(),
        shell,
        closed: check.closed,
        device,
        cut_missed: missed,
        placed_by,
        moved: through > MOVED,
        guessed,
    };
    let points = ready.measured_points();
    job.log(format!("Done in {:.1} s: {} triangles, closed: {}", facts.seconds, facts.triangles, facts.closed));
    Ok(Built { scan: Scan { solid: mesh, wrapped, cleaned: None, eyes, facts, edits: Edits::default(), points: Some(std::sync::Arc::new(points)) }, sorted })
}

/// A quick look at the pictures before a build: how sharp each is, from small copies.
pub fn look(paths: &[PathBuf], strict: f64) -> Vec<(PathBuf, bool)> {
    let sharp: Vec<f64> = paths
        .par_iter()
        .map(|p| {
            let Ok(img) = photos::probe(p).and_then(|p| p.load(512)) else { return 0.0 };
            let g = photos::gray_of(&img);
            sharp::sharpness(&g, img.width() as usize, img.height() as usize)
        })
        .collect();
    paths.iter().cloned().zip(sharp::pick_photos(&sharp, strict)).collect()
}
