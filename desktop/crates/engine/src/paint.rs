//! Color from the photos. Each corner of the mesh gets the color most photos agree on. For a
//! picture wrapped around the model, each patch of surface then takes its fine detail from
//! the one photo that saw it best and its broad tone from that agreement, so patches meet
//! without seams (the idea of two-band blending: Burt and Adelson 1983; choosing a photo per
//! patch: Lempitsky and Ivanov 2007, Waechter et al. 2014).
use crate::carve::View;
use crate::job::Job;
use crate::photos::{shrink, Photo};
use crate::solid::{normals, Map, Mesh};
use anyhow::Result;
use image::RgbImage;
use rayon::prelude::*;

/// The surface with a picture wrapped around it. Corners on a seam appear once per patch.
#[derive(Clone)]
pub struct Wrapped {
    pub pos: Vec<[f32; 3]>,
    /// Across and down the picture, 0..1.
    pub uv: Vec<[f32; 2]>,
    pub tri: Vec<[u32; 3]>,
    pub picture: std::sync::Arc<RgbImage>,
}

// ── What each photo sees ────────────────────────────────────────────────────────
struct Seen {
    /// Where each corner lands, 0..1, and how far away; far = 0: not in the photo.
    at: Vec<[f32; 3]>,
    /// Corners in plain sight.
    clear: Vec<bool>,
}
const RASTER: f64 = 1024.0;

fn see(m: &Mesh, nrm: &[[f32; 3]], v: &View) -> Seen {
    let (w, h) = if v.aspect() >= 1.0 { (RASTER, RASTER / v.aspect()) } else { (RASTER * v.aspect(), RASTER) };
    let (w, h) = (w.round() as usize, h.round() as usize);
    let at: Vec<[f32; 3]> = m.pos.iter().map(|p| v.look(p).filter(|q| q[0] >= 0.0 && q[1] >= 0.0 && q[0] < 1.0 && q[1] < 1.0).map_or([0.0; 3], |q| q.map(|x| x as f32))).collect();
    let mut near = vec![f32::INFINITY; w * h];
    for t in &m.tri {
        let q = t.map(|i| at[i as usize]);
        if q.iter().any(|q| q[2] == 0.0) {
            continue;
        }
        let p = q.map(|q| [q[0] * w as f32 - 0.5, q[1] * h as f32 - 0.5, 1.0 / q[2]]);
        raster(&p, w, h, |i, b| {
            let d = 1.0 / (b[0] * p[0][2] + b[1] * p[1][2] + b[2] * p[2][2]);
            if d < near[i] {
                near[i] = d;
            }
        });
    }
    let eye = v.eye().map(|x| x as f32);
    let pixel = 1.0 / v.focal() as f32 / RASTER as f32;
    let clear = at
        .iter()
        .zip(nrm)
        .zip(&m.pos)
        .map(|((q, n), p)| {
            if q[2] == 0.0 {
                return false;
            }
            let to: [f32; 3] = std::array::from_fn(|a| eye[a] - p[a]);
            let l = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
            let cos = (n[0] * to[0] + n[1] * to[1] + n[2] * to[2]) / l;
            // A slanted surface changes depth within one pixel.
            let slack = q[2] * (0.002 + pixel * (2.0 + 2.0 / cos.max(0.1)));
            // Just inside the edge can round up to the edge itself.
            let i = ((q[1] * h as f32) as usize).min(h - 1) * w + ((q[0] * w as f32) as usize).min(w - 1);
            cos > 0.08 && q[2] <= near[i] + slack
        })
        .collect();
    Seen { at, clear }
}

/// Calls `f` with every pixel whose middle lies in the triangle, and its weights.
#[inline(always)]
fn raster(p: &[[f32; 3]; 3], w: usize, h: usize, mut f: impl FnMut(usize, [f32; 3])) {
    let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
    if area.abs() < 1e-9 {
        return;
    }
    let lo = |a: usize| p[0][a].min(p[1][a]).min(p[2][a]).ceil().max(0.0) as usize;
    let hi = |a: usize, n: usize| (p[0][a].max(p[1][a]).max(p[2][a]).floor()).min(n as f32 - 1.0);
    let (x1, y1) = (hi(0, w), hi(1, h));
    if x1 < 0.0 || y1 < 0.0 {
        return;
    }
    for y in lo(1)..=y1 as usize {
        for x in lo(0)..=x1 as usize {
            let (fx, fy) = (x as f32, y as f32);
            let a = ((p[1][0] - fx) * (p[2][1] - fy) - (p[1][1] - fy) * (p[2][0] - fx)) / area;
            let b = ((p[2][0] - fx) * (p[0][1] - fy) - (p[2][1] - fy) * (p[0][0] - fx)) / area;
            let c = 1.0 - a - b;
            if a >= -1e-4 && b >= -1e-4 && c >= -1e-4 {
                f(y * w + x, [a, b, c]);
            }
        }
    }
}

/// A photo in halving sizes, to read it blurred to any width.
struct Soft(Vec<RgbImage>);
impl Soft {
    fn new(img: RgbImage) -> Soft {
        let mut all = vec![img];
        while all.last().unwrap().width().min(all.last().unwrap().height()) > 8 {
            let l = all.last().unwrap();
            let (w, h) = (l.width() / 2, l.height() / 2);
            let src = l.as_raw();
            let row = l.width() as usize * 3;
            let mut out = vec![0u8; (w * h * 3) as usize];
            out.par_chunks_mut(w as usize * 3).enumerate().for_each(|(y, o)| {
                for x in 0..w as usize {
                    for c in 0..3 {
                        let i = y * 2 * row + x * 6 + c;
                        o[x * 3 + c] = ((src[i] as u32 + src[i + 3] as u32 + src[i + row] as u32 + src[i + row + 3] as u32 + 2) / 4) as u8;
                    }
                }
            });
            all.push(RgbImage::from_raw(w, h, out).unwrap());
        }
        Soft(all)
    }
    fn at(&self, level: usize, u: f32, v: f32) -> [f32; 3] {
        read(&self.0[level.min(self.0.len() - 1)], u, v)
    }
    /// The size in which `width` (a share of the photo's width) spans about two pixels.
    fn level(&self, width: f32) -> usize {
        ((width * self.0[0].width() as f32 / 2.0).max(1.0).log2().round() as usize).min(self.0.len() - 1)
    }
}
#[inline(always)]
fn read(img: &RgbImage, u: f32, v: f32) -> [f32; 3] {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let x = (u * w as f32 - 0.5).clamp(0.0, w as f32 - 1.001);
    let y = (v * h as f32 - 0.5).clamp(0.0, h as f32 - 1.001);
    let (i, j) = (x as usize, y as usize);
    let (a, b) = (x - i as f32, y - j as f32);
    let s = img.as_raw();
    let k = (j * w + i) * 3;
    std::array::from_fn(|c| {
        let g = |o: usize| s[k + o + c] as f32;
        (g(0) * (1.0 - a) + g(3) * a) * (1.0 - b) + (g(w * 3) * (1.0 - a) + g(w * 3 + 3) * a) * b
    })
}

/// Length of the edges around a corner, on average.
fn reach(m: &Mesh) -> Vec<f32> {
    let mut sum = vec![(0f32, 0f32); m.pos.len()];
    for t in &m.tri {
        for k in 0..3 {
            let (a, b) = (t[k] as usize, t[(k + 1) % 3] as usize);
            let l = (0..3).map(|c| (m.pos[a][c] - m.pos[b][c]).powi(2)).sum::<f32>().sqrt();
            for i in [a, b] {
                sum[i].0 += l;
                sum[i].1 += 1.0;
            }
        }
    }
    sum.iter().map(|s| s.0 / s.1.max(1.0)).collect()
}

fn luma(c: &[f32]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

pub struct Painter<'a> {
    pub mesh: &'a Mesh,
    pub views: &'a [View],
    pub photos: &'a [Photo],
    nrm: Vec<[f32; 3]>,
    reach: Vec<f32>,
    seen: Vec<Seen>,
    gain: Vec<[f32; 3]>,
    /// Color of each corner, and whether any photo saw it.
    pub color: Vec<[f32; 3]>,
    pub known: Vec<bool>,
}

impl<'a> Painter<'a> {
    pub fn new(mesh: &'a Mesh, views: &'a [View], photos: &'a [Photo], job: &Job) -> Result<Painter<'a>> {
        let nrm = normals(mesh);
        let reach = reach(mesh);
        // One photo at a time per core: decoded photos are large.
        let done = std::sync::atomic::AtomicUsize::new(0);
        let made: Vec<(Seen, Vec<[u8; 4]>)> = views
            .par_iter()
            .with_max_len(1)
            .map(|v| -> Result<_> {
                job.check()?;
                let seen = see(mesh, &nrm, v);
                let soft = Soft::new(photos[v.photo].load(1600)?);
                let eye = v.eye().map(|x| x as f32);
                let focal = v.focal() as f32;
                let col = (0..mesh.pos.len())
                    .map(|i| {
                        if !seen.clear[i] {
                            return [0; 4];
                        }
                        let q = seen.at[i];
                        let to: [f32; 3] = std::array::from_fn(|a| eye[a] - mesh.pos[i][a]);
                        let cos = ((0..3).map(|a| nrm[i][a] * to[a]).sum::<f32>() / to.iter().map(|v| v * v).sum::<f32>().sqrt()).clamp(0.0, 1.0);
                        let c = soft.at(soft.level(reach[i] / q[2] * focal), q[0], q[1]);
                        [c[0] as u8, c[1] as u8, c[2] as u8, (cos * cos * 254.0) as u8 + 1]
                    })
                    .collect();
                let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                job.progress("color", 0.5 * n as f64 / views.len() as f64, format!("Photo {n} of {}", views.len()));
                Ok((seen, col))
            })
            .collect::<Result<_>>()?;
        let (seen, col): (Vec<Seen>, Vec<Vec<[u8; 4]>>) = made.into_iter().unzip();
        // The color most photos agree on, then each photo's own brightness taken out, twice.
        let mut gain = vec![[1f32; 3]; views.len()];
        let mut color: Vec<([f32; 3], bool)> = vec![];
        for round in 0..2 {
            color = (0..mesh.pos.len())
                .into_par_iter()
                .map_init(Vec::new, |own: &mut Vec<([f32; 3], f32, f32)>, i| {
                    own.clear();
                    for (c, g) in col.iter().zip(&gain) {
                        if c[i][3] > 0 {
                            let v: [f32; 3] = std::array::from_fn(|a| c[i][a] as f32 * g[a]);
                            own.push((v, c[i][3] as f32, luma(&v)));
                        }
                    }
                    if own.is_empty() {
                        return ([0.0; 3], false);
                    }
                    own.sort_unstable_by(|a, b| a.2.total_cmp(&b.2));
                    let half = own.iter().map(|o| o.1).sum::<f32>() / 2.0;
                    let mut sum = 0.0;
                    let mid = own.iter().find(|o| { sum += o.1; sum >= half }).unwrap().0;
                    let (mut s, mut w) = ([0f32; 3], 0f32);
                    for (v, k, _) in own.iter() {
                        let d = (0..3).map(|a| (v[a] - mid[a]).powi(2)).sum::<f32>();
                        let k = k * (-d / (2.0 * 18.0 * 18.0)).exp();
                        (0..3).for_each(|a| s[a] += v[a] * k);
                        w += k;
                    }
                    (s.map(|v| v / w), true)
                })
                .collect();
            if round == 0 {
                gain = col
                    .par_iter()
                    .map(|c| {
                        let (mut a, mut b) = ([0f64; 3], [0f64; 3]);
                        for (own, (all, ok)) in c.iter().zip(&color) {
                            let l = luma(all);
                            if own[3] > 0 && *ok && l > 15.0 && l < 235.0 {
                                (0..3).for_each(|k| { a[k] += all[k] as f64; b[k] += own[k] as f64; });
                            }
                        }
                        std::array::from_fn(|k| if b[k] > 1000.0 { (a[k] / b[k]).clamp(0.6, 1.6) as f32 } else { 1.0 })
                    })
                    .collect();
            }
        }
        let (color, known) = color.into_iter().unzip();
        Ok(Painter { mesh, views, photos, nrm, reach, seen, gain, color, known })
    }

    /// Which photo each triangle takes its detail from: large in the photo, seen square on,
    /// like the agreed color, and the same as its neighbors where that costs little.
    fn choose(&self) -> Vec<i32> {
        let m = self.mesh;
        const MOST: usize = 10;
        let eyes: Vec<[f32; 3]> = self.views.iter().map(|v| v.eye().map(|x| x as f32)).collect();
        let options: Vec<Vec<(u16, f32)>> = m
            .tri
            .par_iter()
            .map(|t| {
                let c = t.map(|i| i as usize);
                let mut own: Vec<(u16, f32)> = self
                    .seen
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| c.iter().all(|i| s.clear[*i]))
                    .filter_map(|(k, s)| {
                        let q = c.map(|i| s.at[i]);
                        let turn = (q[1][0] - q[0][0]) * (q[2][1] - q[0][1]) - (q[1][1] - q[0][1]) * (q[2][0] - q[0][0]);
                        // Facing away as a flat triangle: mirrored in the photo.
                        let to: f32 = (0..3).map(|x| self.nrm[c[0]][x] * (eyes[k][x] - m.pos[c[0]][x])).sum();
                        (to > 0.0 && turn != 0.0).then(|| (k as u16, (turn.abs() * self.views[k].pixels() as f32).sqrt()))
                    })
                    .collect();
                own.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
                own.truncate(MOST);
                let best = own.first().map_or(1.0, |o| o.1);
                own.iter_mut().for_each(|o| o.1 = 1.0 - o.1 / best);
                own
            })
            .collect();
        let near = neighbors(&m.tri);
        let mut label: Vec<i32> = options.iter().map(|o| o.first().map_or(-1, |o| o.0 as i32)).collect();
        // Settled in sweeps, in steps from "whatever the neighbors have" to the final balance:
        // starting from the best photo of each triangle alone would freeze thousands of specks.
        for pull in [3.0f32, 2.0, 1.2, 0.8, 0.5, 0.35, 0.35] {
            for back in [false, true] {
                for k in 0..label.len() {
                    let f = if back { label.len() - 1 - k } else { k };
                    let mut best = (f32::INFINITY, label[f]);
                    for (v, cost) in &options[f] {
                        let apart = near[f].iter().filter(|n| **n != u32::MAX && label[**n as usize] != *v as i32).count() as f32;
                        let e = cost + pull * apart;
                        if e < best.0 {
                            best = (e, *v as i32);
                        }
                    }
                    label[f] = best.1;
                }
            }
        }
        label
    }

    /// The model with a picture `side` pixels wide around it.
    pub fn wrap(&self, side: u32, job: &Job) -> Result<Wrapped> {
        let m = self.mesh;
        let label = self.choose();
        job.check()?;
        job.progress("color", 0.6, "");
        // Patches: neighbors with the same photo. What no photo saw is laid flat by the way
        // it faces and painted with the color around it.
        let near = neighbors(&m.tri);
        let kind = |f: usize| -> i32 {
            if label[f] >= 0 {
                return label[f];
            }
            let n: [f32; 3] = std::array::from_fn(|a| m.tri[f].iter().map(|i| self.nrm[*i as usize][a]).sum());
            let a = (0..3).max_by(|a, b| n[*a].abs().total_cmp(&n[*b].abs())).unwrap();
            -1 - (a as i32 * 2 + (n[a] < 0.0) as i32)
        };
        let kinds: Vec<i32> = (0..m.tri.len()).into_par_iter().map(kind).collect();
        struct Patch {
            kind: i32,
            faces: Vec<u32>,
            lo: [f32; 2],
            size: [f32; 2],
            at: [u32; 2],
        }
        let mut of = vec![u32::MAX; m.tri.len()];
        let mut patches: Vec<Patch> = vec![];
        for s in 0..m.tri.len() {
            if of[s] != u32::MAX {
                continue;
            }
            let id = patches.len() as u32;
            of[s] = id;
            let mut faces = vec![s as u32];
            let mut k = 0;
            while k < faces.len() {
                for n in near[faces[k] as usize] {
                    if n != u32::MAX && of[n as usize] == u32::MAX && kinds[n as usize] == kinds[s] {
                        of[n as usize] = id;
                        faces.push(n);
                    }
                }
                k += 1;
            }
            patches.push(Patch { kind: kinds[s], faces, lo: [0.0; 2], size: [0.0; 2], at: [0; 2] });
        }
        // Where a corner lies on its patch, in photo pixels, or in the object's own units at
        // a coarse scale for the unseen parts.
        let whole = { let (a, b) = crate::solid::bounds(&m.pos); (0..3).map(|k| b[k] - a[k]).fold(0.0, f32::max) };
        let flat = |kind: i32, i: u32| -> [f32; 2] {
            if kind >= 0 {
                let q = self.seen[kind as usize].at[i as usize];
                let (w, h) = self.views[kind as usize].size();
                return [q[0] * w as f32, q[1] * h as f32];
            }
            let a = (-1 - kind) as usize / 2;
            let p = m.pos[i as usize];
            [p[(a + 1) % 3] / whole * 400.0, p[(a + 2) % 3] / whole * 400.0]
        };
        patches.par_iter_mut().for_each(|p| {
            let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
            for f in &p.faces {
                for i in m.tri[*f as usize] {
                    let q = flat(p.kind, i);
                    (0..2).for_each(|a| { lo[a] = lo[a].min(q[a]); hi[a] = hi[a].max(q[a]); });
                }
            }
            p.lo = lo;
            p.size = [hi[0] - lo[0], hi[1] - lo[1]];
        });
        // Laid out in rows, tallest first, at the largest size that fits, never above the
        // photos' own.
        patches.sort_by(|a, b| b.size[1].total_cmp(&a.size[1]));
        const PAD: u32 = 2;
        let lay = |patches: &mut [Patch], s: f32| -> Option<u32> {
            let (mut x, mut y, mut row) = (0u32, 0u32, 0u32);
            for p in patches {
                let w = (p.size[0] * s).ceil() as u32 + 1 + 2 * PAD;
                let h = (p.size[1] * s).ceil() as u32 + 1 + 2 * PAD;
                if x + w > side {
                    (x, y, row) = (0, y + row, 0);
                }
                if w > side || y + h > side {
                    return None;
                }
                p.at = [x, y];
                x += w;
                row = row.max(h);
            }
            Some(y + row)
        };
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        if lay(&mut patches, 1.0).is_none() {
            for _ in 0..14 {
                let s = (lo + hi) / 2.0;
                if lay(&mut patches, s).is_some() { lo = s } else { hi = s }
            }
        } else {
            lo = 1.0;
        }
        let used = lay(&mut patches, lo).ok_or_else(|| anyhow::anyhow!("{} patches don't fit a picture of {side} pixels", patches.len()))?;
        let high = used.next_multiple_of(64).min(side).max(64);
        job.log(format!("{} patches from {} photos at {:.0}% of their size", patches.len(), self.views.len(), lo * 100.0));

        // The model's corners, one for each patch they lie on.
        let mut out = Wrapped { pos: vec![], uv: vec![], tri: vec![[0; 3]; m.tri.len()], picture: Default::default() };
        let mut first = vec![];
        {
            let mut have: Map<u32, u32> = Map::default();
            for p in &patches {
                have.clear();
                first.push(out.pos.len());
                for f in &p.faces {
                    out.tri[*f as usize] = m.tri[*f as usize].map(|i| {
                        *have.entry(i).or_insert_with(|| {
                            let q = flat(p.kind, i);
                            out.pos.push(m.pos[i as usize]);
                            out.uv.push(std::array::from_fn(|a| (p.at[a] + PAD) as f32 + (q[a] - p.lo[a]) * lo + 0.5));
                            out.pos.len() as u32 - 1
                        })
                    });
                }
            }
        }
        // Painted photo by photo. Patches never share a pixel, so photos can work side by
        // side on one picture.
        struct Canvas(*mut u8, *mut u8);
        unsafe impl Sync for Canvas {}
        let (w, h) = (side as usize, high as usize);
        let mut picture = vec![0u8; w * h * 3];
        let mut painted = vec![0u8; w * h];
        let canvas = Canvas(picture.as_mut_ptr(), painted.as_mut_ptr());
        let canvas = &canvas;
        let mut by: Vec<(i32, Vec<&Patch>)> = vec![];
        {
            let mut at: Map<u32, usize> = Map::default();
            for p in &patches {
                let k = *at.entry(p.kind.max(-1) as u32).or_insert_with(|| { by.push((p.kind.max(-1), vec![])); by.len() - 1 });
                by[k].1.push(p);
            }
        }
        let done = std::sync::atomic::AtomicUsize::new(0);
        let total = by.len();
        by.par_iter().with_max_len(1).try_for_each(|(v, list)| -> Result<()> {
            job.check()?;
            let photo = if *v >= 0 {
                let view = &self.views[*v as usize];
                let img = self.photos[view.photo].load(6000)?;
                // Read at the size it is painted at, or fine detail turns into noise.
                let small = shrink(img.clone(), ((img.width() as f32 * lo).ceil() as u32).max(16), ((img.height() as f32 * lo).ceil() as u32).max(16));
                let (sw, sh) = crate::photos::fit(img.width(), img.height(), 1600);
                Some((small, Soft::new(shrink(img, sw, sh)), view.focal() as f32, self.gain[*v as usize]))
            } else {
                None
            };
            let one = |p: &&Patch| {
                for f in &p.faces {
                    let t = m.tri[*f as usize].map(|i| i as usize);
                    let o = out.tri[*f as usize].map(|i| out.uv[i as usize]);
                    // What the corner's color is short of in this photo.
                    let short: [[f32; 3]; 3] = t.map(|i| match &photo {
                        None => self.color[i],
                        Some((_, soft, focal, gain)) => {
                            let q = self.seen[*v as usize].at[i];
                            let c = soft.at(soft.level(self.reach[i] / q[2] * focal), q[0], q[1]);
                            std::array::from_fn(|a| (self.color[i][a] - c[a] * gain[a]).clamp(-70.0, 70.0))
                        }
                    });
                    let q = o.map(|o| [o[0] - 0.5, o[1] - 0.5, 0.0]);
                    // A touch larger than the triangle, so no gap shows between two of them.
                    raster_wide(&q, w, h, |i, b| {
                        let mut c: [f32; 3] = std::array::from_fn(|a| b[0] * short[0][a] + b[1] * short[1][a] + b[2] * short[2][a]);
                        if let Some((img, _, _, gain)) = &photo {
                            let at = t.map(|i| self.seen[*v as usize].at[i]);
                            let (x, y) = (b[0] * at[0][0] + b[1] * at[1][0] + b[2] * at[2][0], b[0] * at[0][1] + b[1] * at[1][1] + b[2] * at[2][1]);
                            let s = read(img, x, y);
                            (0..3).for_each(|a| c[a] += s[a] * gain[a]);
                        }
                        // SAFETY: a pixel belongs to one patch, and a patch to one photo's
                        // task, which paints its patches one after the other.
                        unsafe {
                            (0..3).for_each(|a| *canvas.0.add(i * 3 + a) = c[a].clamp(0.0, 255.0).round() as u8);
                            *canvas.1.add(i) = 1;
                        }
                    });
                }
            };
            list.iter().for_each(one);
            let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            job.progress("color", 0.6 + 0.35 * n as f64 / total as f64, "");
            Ok(())
        })?;
        spread_out(&mut picture, &mut painted, w, h, 6);
        out.uv.iter_mut().for_each(|u| *u = [u[0] / w as f32, u[1] / h as f32]);
        out.picture = std::sync::Arc::new(RgbImage::from_raw(side, high, picture).unwrap());
        Ok(out)
    }
}

#[inline(always)]
fn raster_wide(p: &[[f32; 3]; 3], w: usize, h: usize, mut f: impl FnMut(usize, [f32; 3])) {
    let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
    let edge = (0..3).map(|k| (p[k][0] - p[(k + 1) % 3][0]).hypot(p[k][1] - p[(k + 1) % 3][1])).fold(0.0, f32::max);
    if area.abs() < 1e-6 {
        return;
    }
    // 0.75 pixels past each edge, in the weights' own measure.
    let more = (0.75 * edge / area.abs()).min(4.0);
    let x0 = (p[0][0].min(p[1][0]).min(p[2][0]) - 0.75).ceil().max(0.0) as usize;
    let y0 = (p[0][1].min(p[1][1]).min(p[2][1]) - 0.75).ceil().max(0.0) as usize;
    let x1 = ((p[0][0].max(p[1][0]).max(p[2][0]) + 0.75).floor() as usize).min(w - 1);
    let y1 = ((p[0][1].max(p[1][1]).max(p[2][1]) + 0.75).floor() as usize).min(h - 1);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (fx, fy) = (x as f32, y as f32);
            let a = ((p[1][0] - fx) * (p[2][1] - fy) - (p[1][1] - fy) * (p[2][0] - fx)) / area;
            let b = ((p[2][0] - fx) * (p[0][1] - fy) - (p[2][1] - fy) * (p[0][0] - fx)) / area;
            let c = 1.0 - a - b;
            if a >= -more && b >= -more && c >= -more {
                f(y * w + x, [a, b, c]);
            }
        }
    }
}

/// Paints the rim around each patch in its own color, so smoothing never reads bare canvas.
fn spread_out(picture: &mut [u8], painted: &mut [u8], w: usize, h: usize, times: usize) {
    for _ in 0..times {
        let was = painted.to_vec();
        let from = picture.to_vec();
        picture.par_chunks_mut(w * 3).zip(painted.par_chunks_mut(w)).enumerate().for_each(|(y, (row, done))| {
            for x in 0..w {
                if was[y * w + x] != 0 {
                    continue;
                }
                let (mut s, mut n) = ([0u32; 3], 0);
                for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                    let (a, b) = (x as i32 + dx, y as i32 + dy);
                    if a >= 0 && b >= 0 && a < w as i32 && b < h as i32 && was[b as usize * w + a as usize] != 0 {
                        let i = (b as usize * w + a as usize) * 3;
                        (0..3).for_each(|c| s[c] += from[i + c] as u32);
                        n += 1;
                    }
                }
                if n > 0 {
                    (0..3).for_each(|c| row[x * 3 + c] = (s[c] / n) as u8);
                    done[x] = 1;
                }
            }
        });
    }
}

/// The triangle across each edge, or u32::MAX.
fn neighbors(tri: &[[u32; 3]]) -> Vec<[u32; 3]> {
    let mut edges: Vec<(u64, u32)> = tri
        .par_iter()
        .enumerate()
        .flat_map_iter(|(f, t)| (0..3).map(move |k| {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            ((a.min(b) as u64) << 32 | a.max(b) as u64, (f * 3 + k) as u32)
        }))
        .collect();
    edges.par_sort_unstable();
    let mut out = vec![[u32::MAX; 3]; tri.len()];
    for g in edges.chunk_by(|a, b| a.0 == b.0) {
        if g.len() == 2 {
            let (a, b) = (g[0].1 as usize, g[1].1 as usize);
            out[a / 3][a % 3] = (b / 3) as u32;
            out[b / 3][b % 3] = (a / 3) as u32;
        }
    }
    out
}

/// Colors every corner of `mesh`, and wraps a picture around it if `side` says how wide.
pub fn paint(mesh: &mut Mesh, views: &[View], photos: &[Photo], side: Option<u32>, job: &Job) -> Result<Option<Wrapped>> {
    let bare = Mesh { pos: mesh.pos.clone(), col: vec![[180; 3]; mesh.pos.len()], tri: mesh.tri.clone() };
    // Memory for a color per corner and photo stays within bounds.
    let most = (600_000_000 / (17 * bare.pos.len().max(1))).clamp(12, views.len().max(12));
    let some: Vec<View> = if views.len() > most { (0..most).map(|i| views[i * views.len() / most].clone()).collect() } else { views.to_vec() };
    let mut p = Painter::new(&bare, &some, photos, job)?;
    mesh.col = p.color.iter().map(|c| c.map(|v| v.round() as u8)).collect();
    crate::object::spread_color(mesh, p.known.clone());
    p.color = mesh.col.iter().map(|c| c.map(|v| v as f32)).collect();
    side.map(|s| p.wrap(s, job)).transpose()
}
