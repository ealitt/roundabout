//! cargo run --release --example cloud -- SPLATS OUT [count] [all]
use roundabout_engine::{job, points, splat};
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let t = std::time::Instant::now();
    let s = splat::read(a[0].as_ref())?;
    println!("{} splats, read in {:.1} s", s.len(), t.elapsed().as_secs_f64());
    let how = splat::How { count: a.get(2).and_then(|v| v.parse().ok()).unwrap_or(1_000_000), surface: a.get(3).is_none_or(|v| v != "all"), ..Default::default() };
    let t = std::time::Instant::now();
    let c = splat::to_points(&s, &how, &job::Job::new(|e| if let job::Event::Log(t) = e { println!("{t}") }))?;
    println!("{} points in {:.1} s", c.len(), t.elapsed().as_secs_f64());
    points::save(&c, a[1].as_ref(), points::Color::Own, false)?;
    Ok(())
}
