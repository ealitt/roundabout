//! A plain picture of a finished model: for the list of scans, and for agents, who can't
//! turn a 3D view.
use crate::math::*;
use crate::model::Finished;
use crate::solid::{bounds, normals};
use image::{Rgb, RgbImage};
use rayon::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    Color,
    /// Bare gray shape, to judge the surface.
    Shape,
}

/// The model from `around` degrees about its upright axis and `above` degrees over the
/// horizon, on a light ground.
pub fn render(f: &Finished, around: f64, above: f64, side: u32, look: Look) -> RgbImage {
    let (a, b) = (around.to_radians(), above.to_radians());
    let back = [b.cos() * a.sin(), -b.cos() * a.cos(), b.sin()]; // from the model to the eye
    let right = [a.cos(), a.sin(), 0.0];
    let up = cross(&back, &right);
    let (lo, hi) = bounds(&f.solid.pos);
    let mid: V3 = std::array::from_fn(|k| (lo[k] + hi[k]) as f64 / 2.0);
    let big = 2u32; // drawn at twice the size, then halved
    let s = (side * big) as usize;
    let reach = f.solid.pos.par_iter().map(|p| { let q = sub(&p.map(|v| v as f64), &mid); dot(&q, &right).abs().max(dot(&q, &up).abs()) }).reduce(|| 1e-9, f64::max);
    let k = s as f64 / 2.0 / (reach * 1.08);
    let flat = |p: &[f32; 3]| { let q = sub(&p.map(|v| v as f64), &mid); [(s as f64 / 2.0 + dot(&q, &right) * k) as f32, (s as f64 / 2.0 - dot(&q, &up) * k) as f32, dot(&q, &back) as f32] };
    let mut near = vec![f32::NEG_INFINITY; s * s];
    let mut img = vec![[238u8, 240, 243]; s * s];
    let light = unit(&add(&add(&scale(&back, 1.0), &scale(&up, 0.7)), &scale(&right, -0.5)));
    let mut draw = |pos: &[[f32; 3]], nrm: &[[f32; 3]], tri: &[[u32; 3]], tint: &dyn Fn(&[u32; 3], [f32; 3]) -> [f32; 3]| {
        let at: Vec<[f32; 3]> = pos.par_iter().map(flat).collect();
        let shine: Vec<f32> = nrm.par_iter().map(|n| (0..3).map(|a| n[a] * light[a] as f32).sum::<f32>().max(0.0)).collect();
        for t in tri {
            let p = t.map(|i| at[i as usize]);
            let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
            if area >= 0.0 {
                continue; // its back
            }
            let lo = |a: usize| p[0][a].min(p[1][a]).min(p[2][a]).ceil().max(0.0) as usize;
            let hi = |a: usize| (p[0][a].max(p[1][a]).max(p[2][a]).floor() as usize).min(s - 1);
            for y in lo(1)..=hi(1) {
                for x in lo(0)..=hi(0) {
                    let (fx, fy) = (x as f32, y as f32);
                    let u = ((p[1][0] - fx) * (p[2][1] - fy) - (p[1][1] - fy) * (p[2][0] - fx)) / area;
                    let v = ((p[2][0] - fx) * (p[0][1] - fy) - (p[2][1] - fy) * (p[0][0] - fx)) / area;
                    let w = 1.0 - u - v;
                    let d = u * p[0][2] + v * p[1][2] + w * p[2][2];
                    if u < 0.0 || v < 0.0 || w < 0.0 || d <= near[y * s + x] {
                        continue;
                    }
                    near[y * s + x] = d;
                    let l = u * shine[t[0] as usize] + v * shine[t[1] as usize] + w * shine[t[2] as usize];
                    let c = tint(t, [u, v, w]);
                    let l = if look == Look::Color { 0.62 + 0.45 * l } else { 0.3 + 0.75 * l };
                    img[y * s + x] = c.map(|v| (v * l).clamp(0.0, 255.0) as u8);
                }
            }
        }
    };
    let mixed = |col: &[[u8; 3]], t: &[u32; 3], b: [f32; 3]| -> [f32; 3] { std::array::from_fn(|c| (0..3).map(|k| b[k] * col[t[k] as usize][c] as f32).sum()) };
    let gray = |_: &[u32; 3], _: [f32; 3]| [205.0f32, 205.0, 200.0];
    match (&f.wrapped, look) {
        (Some(w), Look::Color) => {
            let n = normals(&crate::solid::Mesh { pos: w.pos.clone(), col: vec![], tri: w.tri.clone() });
            let (pw, ph) = (w.picture.width(), w.picture.height());
            draw(&w.pos, &n, &w.tri, &|t, b| {
                let g = |a: usize| (0..3).map(|k| b[k] * w.uv[t[k] as usize][a]).sum::<f32>();
                w.picture.get_pixel(((g(0) * pw as f32) as u32).min(pw - 1), ((g(1) * ph as f32) as u32).min(ph - 1)).0.map(|v| v as f32)
            });
            draw(&f.caps.pos, &normals(&f.caps), &f.caps.tri, &|t, b| mixed(&f.caps.col, t, b));
        }
        (_, Look::Color) => draw(&f.solid.pos, &normals(&f.solid), &f.solid.tri, &|t, b| mixed(&f.solid.col, t, b)),
        _ => draw(&f.solid.pos, &normals(&f.solid), &f.solid.tri, &gray),
    }
    let full = RgbImage::from_fn(s as u32, s as u32, |x, y| Rgb(img[y as usize * s + x as usize]));
    crate::photos::shrink(full, side, side)
}

/// Several views side by side in one picture: front, right, back, left, or as many as asked.
pub fn sheet(f: &Finished, views: &[(f64, f64)], side: u32, look: Look) -> RgbImage {
    let all: Vec<RgbImage> = views.iter().map(|(a, b)| render(f, *a, *b, side, look)).collect();
    let mut out = RgbImage::new(side * all.len() as u32, side);
    for (i, img) in all.iter().enumerate() {
        image::imageops::replace(&mut out, img, (i as u32 * side) as i64, 0);
    }
    out
}
