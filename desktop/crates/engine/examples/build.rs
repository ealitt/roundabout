//! cargo run --release --example build -- OUT.ply QUALITY [gpu] FILES...
use roundabout_engine::{export, gpu, job, photos, picture, pipeline};
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let gpu = if a[2] == "gpu" { gpu::Gpu::open(true) } else { None };
    let job = job::Job::new(|e| if let job::Event::Log(t) = e { println!("{t}") });
    let paths = photos::gather(&a[if a[2] == "gpu" { 3 } else { 2 }..].iter().map(Into::into).collect::<Vec<_>>());
    let inputs: Vec<_> = paths.into_iter().map(pipeline::Input::new).collect();
    let work = std::env::temp_dir().join(format!("roundabout-{}", std::process::id()));
    let b = pipeline::build(&inputs, &pipeline::Settings { quality: a[1].clone(), cut: std::env::var("CUT").ok().map(|v| serde_json::from_str(&v).unwrap()), ..Default::default() }, gpu.as_deref(), &work, &job)?;
    println!("{:?}\n{:?}", b.sorted, b.scan.facts);
    export::save(&b.scan, a[0].as_ref())?;
    export::save(&b.scan, &std::path::Path::new(&a[0]).with_extension("stl"))?;
    let f = b.scan.finished(true);
    let v = [(0.0, 20.0), (120.0, 20.0), (240.0, 20.0)];
    let (c, g) = (picture::sheet(&f, &v, 460, picture::Look::Color), picture::sheet(&f, &v, 460, picture::Look::Shape));
    let mut both = image::RgbImage::new(c.width(), c.height() * 2);
    image::imageops::replace(&mut both, &c, 0, 0);
    image::imageops::replace(&mut both, &g, 0, c.height() as i64);
    both.save(std::path::Path::new(&a[0]).with_extension("png"))?;
    let _ = std::fs::remove_dir_all(work);
    Ok(())
}
