//! Places a folder of photos one at a time and all at once (FlashSfM), and says how long
//! each step took and how far the two answers are apart.
//! cargo run --release --example place -- FOLDER [side] [points] [most photos] [gpu] [flash]
use roundabout_engine::{features, flash, gpu, job, matches, math::*, photos, sfm};
use std::time::Instant;
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let num = |i: usize, d: usize| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(d);
    let has = |w: &str| a.iter().any(|v| v == w);
    let job = job::Job::new(|e| if let job::Event::Log(t) = e { println!("{t}") });
    let paths = photos::gather(&[a[0].clone().into()]);
    let (mut list, bad) = photos::probe_all(&paths);
    let keep = num(3, 999);
    if list.len() > keep {
        let n = list.len();
        list = (0..keep).map(|i| list[i * n / keep].clone()).collect();
    }
    println!("{} photos, {} unreadable, focal {:?} known {}", list.len(), bad.len(), list[0].focal, list[0].focal_known);
    let g = if has("gpu") { gpu::Gpu::open(true) } else { None };
    let t = Instant::now();
    let set = std::thread::scope(|s| {
        if let Some(g) = g.as_deref() {
            s.spawn(|| flash::warm(g, list.len()));
        }
        features::find_all(&list, num(1, 1200) as u32, num(2, 3500), 0.01, g.as_deref(), &job)
    })?;
    println!("features {:.1} s, {} a photo", t.elapsed().as_secs_f64(), set.descriptors.iter().map(Vec::len).sum::<usize>() / list.len());
    let say = |t: f64, m: &sfm::Model| println!("placing {t:.1} s: {} of {}, {} points, {:.2} px, {:?}", m.placed(), list.len(), m.points.len(), m.error, m.lenses[0]);
    let t = Instant::now();
    let m = flash::Matcher::new(&set, g.as_deref(), &job);
    let raws = m.first()?;
    println!("FLASH matching {:.1} s, {} pairs", t.elapsed().as_secs_f64(), raws.len());
    let t = Instant::now();
    let one = flash::place(&set, raws, &m, &job)?;
    say(t.elapsed().as_secs_f64(), &one);
    if has("flash") {
        return Ok(());
    }
    let t = Instant::now();
    let pairs = matches::match_all(&set, matches::Compare::Auto, None, g.as_deref(), &job)?;
    println!("matching {:.1} s, {} pairs", t.elapsed().as_secs_f64(), pairs.len());
    let t = Instant::now();
    let two = sfm::place(&set.shots, &pairs, &job)?;
    say(t.elapsed().as_secs_f64(), &two);
    // Angles between the photos' turns and between the lines that join their places.
    let both: Vec<(sfm::Pose, sfm::Pose)> = one.poses.iter().zip(&two.poses).filter_map(|(a, b)| Some(((*a)?, (*b)?))).collect();
    let angle = |t: f64| ((t - 1.0) / 2.0).clamp(-1.0, 1.0).acos().to_degrees();
    let (mut turn, mut way) = (vec![], vec![]);
    for (i, (a, b)) in both.iter().enumerate() {
        for (c, d) in &both[..i] {
            let (p, q) = (matmul(&a.r, &transpose(&c.r)), matmul(&b.r, &transpose(&d.r)));
            turn.push(angle((0..3).map(|k| dot(&p[k], &q[k])).sum()));
            let (u, v) = (unit(&mul(&a.r, &sub(&c.center(), &a.center()))), unit(&mul(&b.r, &sub(&d.center(), &b.center()))));
            way.push(dot(&u, &v).clamp(-1.0, 1.0).acos().to_degrees());
        }
    }
    let at = |v: &mut Vec<f64>, s: f64| { v.sort_by(f64::total_cmp); v[((v.len() - 1) as f64 * s) as usize] };
    println!("APART on {} photos: turns {:.3}° and {:.3}° for 95%, places {:.3}° and {:.3}°", both.len(), at(&mut turn, 0.5), at(&mut turn, 0.95), at(&mut way, 0.5), at(&mut way, 0.95));
    Ok(())
}
