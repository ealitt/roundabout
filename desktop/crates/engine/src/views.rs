//! What the camera positions say about the scene, and the photos as the depth step needs
//! them: small, with the lens's bend taken out.
use crate::job::Job;
use crate::math::*;
use crate::photos::{gray_of, Photo};
use crate::sfm::{Lens, Model, Pose};
use anyhow::Result;
use image::RgbImage;
use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Where the object is, and how much belongs to it.
#[derive(Clone, Copy, Debug)]
pub struct Focus {
    pub center: V3,
    pub radius: f64,
    pub distance: f64,
}

/// One placed photo: `photo` is its number in the whole set.
#[derive(Clone, Debug)]
pub struct Cam {
    pub photo: usize,
    pub name: String,
    pub pose: Pose,
    pub lens: Lens,
    pub w: f64,
    pub h: f64,
    pub center: V3,
}
pub fn cams(m: &Model, shots: &[crate::sfm::Shot]) -> Vec<Cam> {
    m.poses
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let pose = (*p)?;
            Some(Cam { photo: i, name: shots[i].name.clone(), pose, lens: m.lenses[i], w: shots[i].w, h: shots[i].h, center: pose.center() })
        })
        .collect()
}

/// Where the cameras look: the point nearest to every viewing axis, and how much of the
/// scene a photo spans there. That is the object, for photos taken around it.
pub fn focus(cams: &[Cam]) -> Option<Focus> {
    if cams.len() < 3 {
        return None;
    }
    let mut weight = vec![1.0; cams.len()];
    let mut center = [0.0; 3];
    // Weighed again, so a few photos pointing elsewhere don't pull the point away.
    for _ in 0..6 {
        let (mut a, mut b) = ([[0.0; 3]; 3], [0.0; 3]);
        for (c, w) in cams.iter().zip(&weight) {
            let d = c.pose.r[2];
            for i in 0..3 {
                for j in 0..3 {
                    let m = (i == j) as u8 as f64 - d[i] * d[j];
                    a[i][j] += w * m;
                    b[i] += w * m * c.center[j];
                }
            }
        }
        center = solve3(&a, &b)?;
        let off: Vec<f64> = cams
            .iter()
            .map(|c| {
                let d = sub(&center, &c.center);
                norm(&sub(&d, &scale(&c.pose.r[2], dot(&d, &c.pose.r[2]))))
            })
            .collect();
        let usual = median(off.clone()).max(1e-9);
        weight = off.iter().map(|o| 1.0 / (1.0 + (o / (2.0 * usual)).powi(2))).collect();
    }
    let far: Vec<f64> = cams.iter().map(|c| norm(&sub(&center, &c.center))).collect();
    let distance = median(far.clone());
    let half = |c: &Cam| c.w.min(c.h) / 2.0 / c.lens.f;
    // The photos that show the most decide how much belongs to it, not the ones up close.
    let mut spans: Vec<f64> = cams.iter().zip(&far).map(|(c, f)| f * half(c)).collect();
    spans.sort_by(f64::total_cmp);
    let radius = (distance * median(cams.iter().map(half).collect())).max(spans[(spans.len() as f64 * 0.9) as usize]);
    Some(Focus { center, radius, distance })
}

/// The `count` cameras that together see the object from the most sides: each next one is
/// the farthest from all chosen before it. → places in `cams`, in order
pub fn spread_views(cams: &[Cam], count: usize) -> Vec<usize> {
    if cams.len() <= count {
        return (0..cams.len()).collect();
    }
    let mut gap = vec![f64::INFINITY; cams.len()];
    let mut out = vec![];
    let mut next = 0;
    while out.len() < count {
        out.push(next);
        gap[next] = -1.0;
        for (i, c) in cams.iter().enumerate() {
            if gap[i] >= 0.0 {
                gap[i] = gap[i].min(norm(&sub(&c.center, &cams[next].center)));
            }
        }
        next = (0..cams.len()).max_by(|a, b| gap[*a].total_cmp(&gap[*b]).then(b.cmp(a))).unwrap();
    }
    out.sort_unstable();
    out
}

/// A photo as a straight lens would have taken it.
#[derive(Clone)]
pub struct Flat {
    pub w: usize,
    pub h: usize,
    /// Focal length and middle, in this picture's pixels.
    pub f: f32,
    pub cx: f32,
    pub cy: f32,
    pub gray: Vec<u8>,
    pub rgb: Vec<u8>,
    pub pose: Pose,
    pub center: V3,
}

pub fn flatten(img: &RgbImage, cam: &Cam, rgb: bool) -> Flat {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let lens = cam.lens.scaled(w as f64 / cam.w);
    let src = img.as_raw();
    let straight = lens.k == [0.0; 3];
    let mut out = vec![0u8; w * h * 3];
    if straight {
        out.copy_from_slice(src);
    } else {
        out.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
            let b = (y as f64 - lens.cy) / lens.f;
            for x in 0..w {
                let a = (x as f64 - lens.cx) / lens.f;
                let k = lens.bend(a * a + b * b);
                let u = ((lens.f * a * k + lens.cx) as f32).clamp(0.0, (w - 1) as f32 - 0.001);
                let v = ((lens.f * b * k + lens.cy) as f32).clamp(0.0, (h - 1) as f32 - 0.001);
                let (u0, v0) = (u as usize, v as usize);
                let (fu, fv) = (u - u0 as f32, v - v0 as f32);
                let i = (v0 * w + u0) * 3;
                for c in 0..3 {
                    let p = |o: usize| src[i + o + c] as f32;
                    let t = p(0) + (p(3) - p(0)) * fu;
                    let l = p(w * 3) + (p(w * 3 + 3) - p(w * 3)) * fu;
                    row[x * 3 + c] = (t + (l - t) * fv + 0.5) as u8;
                }
            }
        });
    }
    let flat = RgbImage::from_raw(w as u32, h as u32, out).unwrap();
    let gray = gray_of(&flat);
    Flat { w, h, f: lens.f as f32, cx: lens.cx as f32, cy: lens.cy as f32, gray, rgb: if rgb { flat.into_raw() } else { vec![] }, pose: cam.pose, center: cam.center }
}

pub fn load_flat(photos: &[Photo], cams: &[Cam], side: u32, job: &Job) -> Result<Vec<Flat>> {
    let n = cams.len();
    let done = AtomicUsize::new(0);
    cams.par_iter()
        .map(|c| {
            job.check()?;
            let f = flatten(&photos[c.photo].load(side)?, c, true);
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            job.progress("flatten", k as f64 / n as f64, "");
            Ok(f)
        })
        .collect()
}

impl Flat {
    /// The same picture at half the size.
    pub fn half(&self) -> Flat {
        let (w, h) = ((self.w / 2).max(1), (self.h / 2).max(1));
        let mut gray = vec![0u8; w * h];
        for y in 0..h {
            let (a, b) = (&self.gray[2 * y * self.w..], &self.gray[(2 * y + 1) * self.w..]);
            for x in 0..w {
                gray[y * w + x] = ((a[2 * x] as u32 + a[2 * x + 1] as u32 + b[2 * x] as u32 + b[2 * x + 1] as u32 + 2) >> 2) as u8;
            }
        }
        Flat { w, h, f: self.f / 2.0, cx: (self.cx + 0.5) / 2.0 - 0.5, cy: (self.cy + 0.5) / 2.0 - 0.5, gray, rgb: vec![], pose: self.pose, center: self.center }
    }
    /// The line of sight of a pixel, one unit ahead, in the camera's frame.
    #[inline(always)]
    pub fn ray(&self, x: f32, y: f32) -> [f32; 3] {
        [(x - self.cx) / self.f, (y - self.cy) / self.f, 1.0]
    }
    pub fn point(&self, x: f32, y: f32, depth: f32) -> V3 {
        let r = self.ray(x, y);
        let c = [r[0] as f64 * depth as f64, r[1] as f64 * depth as f64, depth as f64];
        tmul(&self.pose.r, &sub(&c, &self.pose.t))
    }
}
