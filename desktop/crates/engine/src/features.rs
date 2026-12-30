//! Finding details to follow in each photo: on the graphics card where there is one, on the
//! processor's cores otherwise or whenever the card fails.
use crate::gpu::{self, Gpu};
use crate::job::{trouble, Job};
use crate::photos::{gray_of, shrink, Photo};
use crate::sfm::Shot;
use crate::sharp;
use anyhow::Result;
use image::RgbImage;
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Clone)]
pub struct Found {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub strength: f32,
    pub d: [u8; 128],
}

/// Square roots of the shares, as bytes: distances then compare shapes, not brightness
/// (Arandjelović and Zisserman 2012).
pub fn root(d: &[f32]) -> [u8; 128] {
    let sum: f32 = d.iter().map(|v| v.abs()).sum::<f32>().max(1e-12);
    std::array::from_fn(|i| ((d[i].max(0.0) / sum).sqrt() * 512.0 + 0.5).min(255.0) as u8)
}

/// What the photo set gives the later steps.
pub struct Set {
    pub shots: Vec<Shot>,
    pub descriptors: Vec<Vec<[u8; 128]>>,
    /// Feature numbers from largest to smallest. Large ones survive a change of distance.
    pub by_size: Vec<Vec<u32>>,
    pub sharp: Vec<f64>,
}

impl Set {
    /// Drops the photos marked false.
    pub fn keep(&mut self, stay: &[bool]) {
        fn some<T>(v: &mut Vec<T>, stay: &[bool]) {
            let mut k = 0;
            v.retain(|_| { k += 1; stay[k - 1] });
        }
        some(&mut self.shots, stay);
        some(&mut self.descriptors, stay);
        some(&mut self.by_size, stay);
        some(&mut self.sharp, stay);
    }
}

fn on_processor(img: &RgbImage, contrast: f32, most: usize) -> Vec<Found> {
    let rgba: Vec<u8> = img.as_raw().chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    let flat = sift::detect_sift(&rgba, img.width() as usize, img.height() as usize, contrast, most, 1, true);
    let n = flat.len().saturating_sub(2) / 133;
    (0..n)
        .map(|i| {
            let r = &flat[i * 133..i * 133 + 133];
            Found { x: r[0], y: r[1], size: r[2], strength: r[3], d: root(&r[5..]) }
        })
        .collect()
}

pub fn find_all(photos: &[Photo], max_side: u32, most: usize, contrast: f32, gpu: Option<&Gpu>, job: &Job) -> Result<Set> {
    let n = photos.len();
    let done = AtomicUsize::new(0);
    let card = AtomicBool::new(gpu.is_some());
    let mut lenses: Vec<&str> = photos.iter().map(|p| p.camera.as_str()).collect();
    lenses.sort_unstable();
    lenses.dedup();
    let one = |p: &Photo| -> Result<(Shot, Vec<[u8; 128]>, Vec<u32>, f64)> {
        job.check()?;
        let img = p.load(max_side)?;
        let (w, h) = img.dimensions();
        let mut found = None;
        if let Some(g) = gpu.filter(|g| card.load(Ordering::Relaxed) && gpu::sift::fits(g, w, h)) {
            match gpu::sift::detect(g, &img, contrast, most) {
                Ok(f) => found = Some(f),
                Err(e) => {
                    if !g.alive() && card.swap(false, Ordering::Relaxed) {
                        job.log(format!("The processor finds the rest of the details: {e}"));
                    }
                }
            }
        }
        let found = found.unwrap_or_else(|| on_processor(&img, contrast, most));
        let small = shrink(img.clone(), sharp::SIDE as u32, sharp::SIDE as u32);
        let sharp = sharp::sharpness(&gray_of(&small), sharp::SIDE, sharp::SIDE);
        let mut by_size: Vec<u32> = (0..found.len() as u32).collect();
        by_size.sort_by(|a, b| found[*b as usize].size.total_cmp(&found[*a as usize].size));
        let shot = Shot {
            name: p.name.clone(),
            w: w as f64,
            h: h as f64,
            lens: lenses.binary_search(&p.camera.as_str()).unwrap(),
            focal: p.focal,
            focal_known: p.focal_known,
            features: found.iter().map(|f| [f.x, f.y]).collect(),
            colors: found.iter().map(|f| img.get_pixel((f.x as u32).min(w - 1), (f.y as u32).min(h - 1)).0).collect(),
        };
        let k = done.fetch_add(1, Ordering::Relaxed) + 1;
        job.progress("features", k as f64 / n as f64, format!("{k} of {n} photos"));
        Ok((shot, found.iter().map(|f| f.d).collect(), by_size, sharp))
    };
    let all: Vec<_> = photos.par_iter().with_max_len(1).map(one).collect::<Result<_>>()?;
    let mut set = Set { shots: vec![], descriptors: vec![], by_size: vec![], sharp: vec![] };
    for (s, d, b, q) in all {
        set.shots.push(s);
        set.descriptors.push(d);
        set.by_size.push(b);
        set.sharp.push(q);
    }
    if set.shots.iter().filter(|s| s.features.len() >= 50).count() < 3 {
        return Err(trouble("no-features", ""));
    }
    Ok(set)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn busy_picture(w: u32, h: u32, dx: f32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            let (x, y) = (x as f32 + dx, y as f32);
            let mut v = 0.0;
            for k in 1..9 {
                let k = k as f32;
                v += ((x * 0.021 * k + (y * 0.013 * k).sin() * 3.0).sin() * (y * 0.027 * k + (x * 0.011 * k).cos() * 2.0).cos()) / k.sqrt();
            }
            let v = (128.0 + 45.0 * v).clamp(0.0, 255.0) as u8;
            image::Rgb([v, v, v])
        })
    }

    #[test]
    fn card_and_processor_find_the_same() {
        let img = busy_picture(500, 400, 0.0);
        let own = on_processor(&img, 0.01, 4000);
        assert!(own.len() > 150, "{} found", own.len());
        let Some(g) = Gpu::open(true) else { return };
        let card = gpu::sift::detect(&g, &img, 0.01, 4000).unwrap();
        let same = own
            .iter()
            .filter(|a| card.iter().any(|b| (a.x - b.x).hypot(a.y - b.y) < 0.3 && a.d.iter().zip(&b.d).map(|(x, y)| (*x as i32 - *y as i32).pow(2)).sum::<i32>() < 4000))
            .count();
        assert!(same * 100 >= own.len() * 93, "{same} of {} the same, {} on the card", own.len(), card.len());
    }
}
