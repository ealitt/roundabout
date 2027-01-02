//! What every door shares: which processor or card to use, and one build from start to a
//! saved scan.
use anyhow::Result;
use roundabout_engine::clean::Clean;
use roundabout_engine::fuse::Cloud;
use roundabout_engine::gpu::{cards, Gpu};
use roundabout_engine::job::Job;
use roundabout_engine::log;
use roundabout_engine::library::{self, Entry};
use roundabout_engine::model::Scan;
use roundabout_engine::models::data_dir;
use roundabout_engine::pipeline::{self, Input, Settings};
use roundabout_engine::points::{self, From};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// "auto" picks the best card, "off" uses the processor, anything else is a card's name.
pub fn card(choice: &str) -> Option<Arc<Gpu>> {
    static OPEN: Mutex<Option<(String, Arc<Gpu>)>> = Mutex::new(None);
    if choice == "off" {
        return None;
    }
    let mut open = OPEN.lock().unwrap();
    if let Some((_, g)) = open.as_ref().filter(|(c, g)| c == choice && g.alive()) {
        return Some(g.clone());
    }
    let g = if choice == "auto" { Gpu::open(false) } else { Gpu::named(choice) }?;
    *open = Some((choice.to_string(), g.clone()));
    Some(g)
}
/// Every value `card` takes, with what to call it.
pub fn choices() -> Vec<(String, String)> {
    let mut out = vec![("auto".to_string(), "Best for this computer".to_string()), ("off".to_string(), "Processor only".to_string())];
    for c in cards().into_iter().filter(|c| !c.software) {
        if !out.iter().any(|o| o.0 == c.name) {
            out.push((c.name.clone(), c.name));
        }
    }
    out
}

/// A name for a new scan: the folder the photos lie in, the video's own name, or the example's.
pub fn name_for(inputs: &[Input]) -> String {
    let Some(first) = inputs.first() else { return "Scan".into() };
    if let Some(e) = crate::examples::of(&first.path) {
        return e.name.clone();
    }
    let from = if first.is_video() { first.path.file_stem() } else { first.path.parent().and_then(|p| p.file_name()) };
    from.map(|n| n.to_string_lossy().replace(['_', '-'], " ").trim().to_string()).filter(|n| !n.is_empty()).unwrap_or("Scan".into())
}

/// Points of a saved scan, and whether they are in millimeters.
pub fn scan_points(id: &str, from: From, count: usize) -> Result<(Cloud, bool)> {
    let (_, mut s) = library::open(id)?;
    if from == From::Measured {
        s.points = library::points(id)?;
    }
    Ok((points::of_scan(&s, from, count)?, s.edits.mm_per_unit.is_some()))
}

pub struct Request {
    pub inputs: Vec<Input>,
    pub settings: Settings,
    pub card: String,
    pub name: String,
}
/// Builds and saves. Frames taken from videos are only kept while it runs.
pub fn run(r: &Request, job: &Job) -> Result<(Entry, Scan)> {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let work = scratch().join(format!("{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    let gpu = card(&r.card);
    log::note(format!("Build {:?}: {} files, {:?} quality, on {}, settings {}", r.name, r.inputs.len(), r.settings.quality, r.card, serde_json::to_string(&r.settings).unwrap_or_default()));
    let built = pipeline::build(&r.inputs, &r.settings, gpu.as_deref(), &work, job);
    let _ = std::fs::remove_dir_all(&work);
    if let Err(e) = &built {
        log::note(format!("FAILED: {e:#}"));
    }
    let b = built?;
    let e = library::save(&b.scan, &r.name, &r.inputs, &r.settings, &b.sorted)?;
    Ok((e, b.scan))
}
/// Cleans a saved scan and keeps the result beside it.
pub fn clean(id: &str, how: &Clean, job: &Job) -> Result<(Entry, Scan)> {
    let (_, mut scan) = library::open(id)?;
    log::note(format!("Clean-up of {id}: {}", serde_json::to_string(how).unwrap_or_default()));
    let c = roundabout_engine::clean::clean(&scan, how, job).inspect_err(|e| log::note(format!("FAILED: {e:#}")))?;
    let e = library::keep_clean(id, &mut scan, Some(c))?;
    Ok((e, scan))
}
fn scratch() -> PathBuf {
    data_dir().join("work")
}
/// Frames left behind by a run that was cut off, once they are a day old.
pub fn sweep() {
    for d in std::fs::read_dir(scratch()).into_iter().flatten().flatten() {
        let old = d.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t.as_secs() > 86_400);
        if old {
            let _ = std::fs::remove_dir_all(d.path());
        }
    }
}
