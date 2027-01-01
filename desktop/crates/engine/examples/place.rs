//! Places a folder of photos and says how long each step took.
//! cargo run --release --example place -- FOLDER [side] [points] [gpu]
use roundabout_engine::{features, gpu, job, matches, photos, sfm};
use std::time::Instant;
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let num = |i: usize, d: usize| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(d);
    let job = job::Job::new(|e| if let job::Event::Log(t) = e { println!("{t}") });
    let paths = photos::gather(&[a[0].clone().into()]);
    let (mut list, bad) = photos::probe_all(&paths);
    let keep = num(3, 999);
    if list.len() > keep {
        let n = list.len();
        list = (0..keep).map(|i| list[i * n / keep].clone()).collect();
    }
    println!("{} photos, {} unreadable, focal {:?} known {}", list.len(), bad.len(), list[0].focal, list[0].focal_known);
    let g = if a.iter().any(|v| v == "gpu") { gpu::Gpu::open(true) } else { None };
    let t = Instant::now();
    let set = features::find_all(&list, num(1, 1200) as u32, num(2, 3500), 0.01, g.as_deref(), &job)?;
    println!("features {:.1} s, {} a photo", t.elapsed().as_secs_f64(), set.descriptors.iter().map(Vec::len).sum::<usize>() / list.len());
    let t = Instant::now();
    let pairs = matches::match_all(&set, matches::Compare::Auto, None, g.as_deref(), &job)?;
    println!("matching {:.1} s", t.elapsed().as_secs_f64());
    let t = Instant::now();
    let m = sfm::place(&set.shots, &pairs, &job)?;
    println!("placing {:.1} s: {} of {}, {} points, {:.2} px, {:?}", t.elapsed().as_secs_f64(), m.placed(), list.len(), m.points.len(), m.error, m.lenses[0]);
    Ok(())
}
