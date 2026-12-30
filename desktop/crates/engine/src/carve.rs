//! What the photos say about empty space. A surface fitted through points alone has nothing
//! to go by where no photo found points: it swells into a balloon or leaves a hole. But every
//! photo also shows where the object is not: in front of whatever it saw, and outside the
//! object's outline. What is left over is the object, give or take, and its outside gives
//! points for the missing parts (silhouette and stereo fusion: Esteban and Schmitt 2004;
//! Shan et al., "Occluding contours", CVPR 2014).
use crate::math::*;
use crate::views::Cam;
use rayon::prelude::*;

/// A camera in units of its own picture, 0..1 across and down, so that outlines and depth
/// pictures of any size fit.
#[derive(Clone, Debug)]
pub struct View {
    pub name: String,
    pub photo: usize,
    r: M3,
    t: V3,
    fx: f64,
    fy: f64,
    cx: f64,
    cy: f64,
    k: [f64; 3],
    aspect: f64,
    /// The photo itself, in pixels.
    w: f64,
    h: f64,
}
/// The frame the object stands upright in: q = r · (p − center).
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub r: M3,
    pub center: V3,
}

impl View {
    pub fn of(c: &Cam, f: &Frame) -> View {
        View {
            name: c.name.clone(),
            photo: c.photo,
            r: matmul(&c.pose.r, &transpose(&f.r)),
            t: add(&mul(&c.pose.r, &f.center), &c.pose.t),
            fx: c.lens.f / c.w,
            fy: c.lens.f / c.h,
            cx: (c.lens.cx + 0.5) / c.w,
            cy: (c.lens.cy + 0.5) / c.h,
            k: c.lens.k,
            aspect: c.w / c.h,
            w: c.w,
            h: c.h,
        }
    }
    /// Where a point lands: [across, down, distance ahead].
    #[inline(always)]
    pub fn look(&self, p: &[f32; 3]) -> Option<[f64; 3]> {
        let q = add(&mul(&self.r, &p.map(|v| v as f64)), &self.t);
        if q[2] <= 1e-9 {
            return None;
        }
        let (a, b) = (q[0] / q[2], q[1] / q[2]);
        let r2 = a * a + b * b;
        // Past the edge of the picture a lens formula can fold back in, so it stops there.
        let k = if r2 < 1.5 { 1.0 + r2 * (self.k[0] + r2 * (self.k[1] + r2 * self.k[2])) } else { 1.0 };
        Some([self.fx * a * k + self.cx, self.fy * b * k + self.cy, q[2]])
    }
    pub fn aspect(&self) -> f64 {
        self.aspect
    }
    /// Its focal length as a share of its width.
    pub fn focal(&self) -> f64 {
        self.fx
    }
    pub fn pixels(&self) -> f64 {
        self.w * self.h
    }
    pub fn size(&self) -> (f64, f64) {
        (self.w, self.h)
    }
    pub fn eye(&self) -> V3 {
        scale(&tmul(&self.r, &self.t), -1.0)
    }
}

/// The nearest thing a view saw, small.
pub struct Seen {
    pub w: usize,
    pub h: usize,
    near: Vec<f32>,
}
impl Seen {
    #[inline(always)]
    pub fn at(&self, u: f64, v: f64) -> f32 {
        self.near[(v * self.h as f64) as usize * self.w + (u * self.w as f64) as usize]
    }
}
#[inline(always)]
fn within(p: &[f64; 3]) -> bool {
    p[0] >= 0.0 && p[1] >= 0.0 && p[0] < 1.0 && p[1] < 1.0
}

/// An object's outline in one photo: 1 = on it.
#[derive(Clone, Debug)]
pub struct Outline {
    pub w: usize,
    pub h: usize,
    pub on: Vec<u8>,
}
impl Outline {
    #[inline(always)]
    pub fn at(&self, u: f64, v: f64) -> bool {
        self.on[(v * self.h as f64) as usize * self.w + (u * self.w as f64) as usize] != 0
    }
    /// Drops specks beside the outline and closes pinholes in it: anything under 1% of it.
    pub fn tidy(&mut self) {
        let size: usize = self.on.iter().map(|v| *v as usize).sum();
        for kind in [1u8, 0] {
            let mut seen = vec![false; self.on.len()];
            for s in 0..self.on.len() {
                if seen[s] || self.on[s] != kind {
                    continue;
                }
                let mut patch = vec![s];
                seen[s] = true;
                let mut k = 0;
                while k < patch.len() {
                    let i = patch[k];
                    k += 1;
                    let x = i % self.w;
                    for j in [(x > 0).then(|| i - 1), (x + 1 < self.w).then_some(i + 1), i.checked_sub(self.w), (i + self.w < self.on.len()).then_some(i + self.w)].into_iter().flatten() {
                        if !seen[j] && self.on[j] == kind {
                            seen[j] = true;
                            patch.push(j);
                        }
                    }
                }
                if patch.len() * 100 < size {
                    patch.iter().for_each(|i| self.on[*i] = 1 - kind);
                }
            }
        }
    }
}

/// The nearest thing each view saw, drawn from the points.
pub fn pictures(pos: &[[f32; 3]], nrm: &[[f32; 3]], views: &[View]) -> Vec<Seen> {
    const SIDE: f64 = 160.0;
    let step = (pos.len() / 400_000).max(1);
    views
        .par_iter()
        .map(|view| {
            let w = if view.aspect >= 1.0 { SIDE } else { (SIDE * view.aspect).round().max(8.0) } as usize;
            let h = if view.aspect >= 1.0 { (SIDE / view.aspect).round().max(8.0) } else { SIDE } as usize;
            let mut depth = vec![0f32; w * h];
            let eye = view.eye().map(|v| v as f32);
            for (p, n) in pos.iter().zip(nrm).step_by(step) {
                if (0..3).map(|a| n[a] * (eye[a] - p[a])).sum::<f32>() < 0.0 {
                    continue; // its back
                }
                let Some(q) = view.look(p).filter(within) else { continue };
                let k = &mut depth[(q[1] * h as f64) as usize * w + (q[0] * w as f64) as usize];
                if *k == 0.0 || (q[2] as f32) < *k {
                    *k = q[2] as f32;
                }
            }
            // The nearest of each pixel's surroundings, where enough was seen: space is
            // called empty only where all of them agree.
            let mut near = vec![0f32; w * h];
            for v in 1..h - 1 {
                for u in 1..w - 1 {
                    let (mut lo, mut n) = (f32::INFINITY, 0);
                    for dv in 0..3 {
                        for du in 0..3 {
                            let d = depth[(v + dv - 1) * w + u + du - 1];
                            if d > 0.0 {
                                n += 1;
                                lo = lo.min(d);
                            }
                        }
                    }
                    if n >= 4 {
                        near[v * w + u] = lo;
                    }
                }
            }
            Seen { w, h, near }
        })
        .collect()
}

// A point is off the object when more than this share of the outlines leave it out.
const OUTSIDE: f64 = 0.15;
const SHOWN: f64 = 0.3;

/// Which points lie inside the outlines, by the same vote as the cells. With `pictures`, a
/// point also has to be one that an outlined photo sees, not something hidden behind it.
pub fn inside(pos: &[[f32; 3]], views: &[View], masks: &[Option<Outline>], pictures: Option<&[Seen]>) -> Vec<bool> {
    let pairs: Vec<(&View, &Outline, Option<&Seen>)> = views.iter().zip(masks).enumerate().filter_map(|(i, (v, m))| Some((v, m.as_ref()?, pictures.map(|p| &p[i])))).collect();
    if pairs.is_empty() {
        return vec![true; pos.len()];
    }
    pos.par_iter()
        .map(|p| {
            let (mut yes, mut no, mut shown) = (0, 0, pictures.is_none());
            for (view, mask, pic) in &pairs {
                let Some(q) = view.look(p).filter(within) else { continue };
                if mask.at(q[0], q[1]) { yes += 1 } else { no += 1 }
                if let Some(near) = pic.filter(|_| !shown).map(|s| s.at(q[0], q[1])) {
                    shown = near > 0.0 && (q[2] as f32) < near * 1.05;
                }
            }
            shown && no as f64 <= ((yes + no) as f64 * OUTSIDE).max(if pairs.len() > 3 { 1.0 } else { 0.0 })
        })
        .collect()
}

pub struct Grid {
    pub size: f32,
    pub n: [usize; 3],
    pub lo: [f32; 3],
    pub solid: Vec<u8>,
    inside: Vec<u8>,
    outlines: usize,
}
impl Grid {
    fn cell(&self, p: &[f32; 3]) -> Option<usize> {
        let c: [i64; 3] = std::array::from_fn(|a| ((p[a] - self.lo[a]) / self.size).floor() as i64);
        (0..3).all(|a| c[a] >= 0 && c[a] < self.n[a] as i64).then(|| (c[2] as usize * self.n[1] + c[1] as usize) * self.n[0] + c[0] as usize)
    }
    fn middle(&self, i: usize) -> [f32; 3] {
        let c = [i % self.n[0], i / self.n[0] % self.n[1], i / (self.n[0] * self.n[1])];
        std::array::from_fn(|a| self.lo[a] + (c[a] as f32 + 0.5) * self.size)
    }
}

/// Which part of a box can hold the object.
pub fn carve(lo: [f32; 3], hi: [f32; 3], views: &[View], pictures: &[Seen], masks: &[Option<Outline>], agree: u8) -> Grid {
    const CELLS: f32 = 128.0;
    let size = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f32::max) / CELLS;
    let n: [usize; 3] = std::array::from_fn(|a| (((hi[a] - lo[a]) / size).ceil() as usize + 2).max(3));
    let mut g = Grid { size, n, lo: lo.map(|v| v - size), solid: vec![], inside: vec![], outlines: masks.iter().flatten().count() };
    // One outline can be wrong, so a few must agree. A place that few of them show at all is
    // not the object either: nobody can tell.
    let enough = (g.outlines as f64 * SHOWN).max(1.0);
    let made: Vec<(u8, u8)> = (0..n[0] * n[1] * n[2])
        .into_par_iter()
        .with_min_len(4096)
        .map(|i| {
            let p = g.middle(i);
            let (mut free, mut yes, mut no) = (0u8, 0u32, 0u32);
            for ((view, pic), mask) in views.iter().zip(pictures).zip(masks) {
                let Some(q) = view.look(&p).filter(within) else { continue };
                if let Some(m) = mask {
                    if m.at(q[0], q[1]) { yes += 1 } else { no += 1 }
                }
                let near = pic.at(q[0], q[1]);
                if near > 0.0 && (q[2] as f32) < near * 0.985 - size * 1.5 {
                    free += 1;
                    if free >= agree {
                        return (0, 0);
                    }
                }
            }
            let out = no as f64 > ((yes + no) as f64 * OUTSIDE).max(1.0) || (yes as f64) < enough;
            (!out as u8, yes.min(255) as u8)
        })
        .collect();
    (g.solid, g.inside) = made.into_iter().unzip();
    g
}

/// Empties every cell outside the shape that points would have if they were shrink-wrapped.
/// Past it only a place that most outlines agree on stays, like a top without any point.
pub fn wrap(g: &mut Grid, pos: &[[f32; 3]]) {
    let dirs: Vec<[f32; 3]> = (0..128)
        .map(|i| {
            let z = 1.0 - (2 * i + 1) as f32 / 128.0;
            let r = (1.0 - z * z).sqrt();
            let a = i as f32 * std::f32::consts::PI * (3.0 - 5f32.sqrt());
            [r * a.cos(), r * a.sin(), z]
        })
        .collect();
    let along = |d: &[f32; 3], p: &[f32; 3]| d[0] * p[0] + d[1] * p[1] + d[2] * p[2];
    let far: Vec<f32> = dirs.par_iter().map(|d| pos.iter().map(|p| along(d, p)).fold(f32::NEG_INFINITY, f32::max)).collect();
    let sure = g.outlines as f32 * 0.7;
    let out: Vec<usize> = (0..g.solid.len())
        .into_par_iter()
        .filter(|i| {
            g.solid[*i] != 0 && (g.inside[*i] as f32) < sure && {
                let q = g.middle(*i);
                dirs.iter().zip(&far).any(|(d, f)| along(d, &q) > *f)
            }
        })
        .collect();
    out.into_iter().for_each(|i| g.solid[i] = 0);
}

pub struct Filled {
    pub pos: Vec<[f32; 3]>,
    pub nrm: Vec<[f32; 3]>,
    /// Given points too thin on the ground to trust once the filling is there.
    pub weak: Vec<bool>,
}

/// Points for the parts no photo measured: the outside of the solid cells, away from the
/// points there are. Nothing below `floor`, where the flat underside takes over.
pub fn fill(g: &Grid, pos: &[[f32; 3]], floor: f32) -> Filled {
    const REACH: usize = 3; // cells from a point that still count as measured
    const GAP: usize = 8; // cells a gap has to reach before it is filled
    const STRAY: f32 = 0.25;
    let [nx, ny, _] = g.n;
    let steps = [1, nx, nx * ny];
    let cells: Vec<Option<usize>> = pos.iter().map(|p| g.cell(p)).collect();
    let mut mark = vec![0u8; g.solid.len()];
    let mut crowd = vec![0f32; g.solid.len()];
    let mut queue = vec![];
    for k in cells.iter().flatten() {
        crowd[*k] += 1.0;
        if mark[*k] == 0 {
            mark[*k] = 1;
            queue.push(*k);
        }
    }
    // A few stray points are no measured surface. Left as one, they would keep the filling
    // out and the model would get pits there.
    let crowd = blur(&crowd, &steps);
    let usual = median(queue.iter().map(|k| crowd[*k] as f64).collect()) as f32;
    let measured: Vec<u8> = mark.iter().zip(&crowd).map(|(m, c)| (*m != 0 && *c > usual * STRAY) as u8).collect();
    // Only what hangs together with the measured points is the object.
    let mut head = 0;
    while head < queue.len() {
        let k = queue[head];
        head += 1;
        let c = [k % nx, k / nx % ny, k / (nx * ny)];
        for a in 0..3 {
            for j in [(c[a] > 0).then(|| k - steps[a]), (c[a] + 1 < g.n[a]).then(|| k + steps[a])].into_iter().flatten() {
                if mark[j] == 0 && g.solid[j] != 0 {
                    mark[j] = 1;
                    queue.push(j);
                }
            }
        }
    }
    let mut soft: Vec<f32> = mark.iter().map(|v| *v as f32).collect();
    for _ in 0..3 {
        soft = blur(&soft, &steps);
    }
    let mut near = measured.clone();
    for _ in 0..REACH {
        near = grow(&near, &steps);
    }
    // A small gap closes better by itself, so only patches with a place far from every
    // measured point are filled.
    let mut far = near.clone();
    for _ in REACH..GAP {
        far = grow(&far, &steps);
    }
    let edge = nx * ny;
    let rim: Vec<bool> = (0..mark.len()).map(|k| k >= edge && k + edge < mark.len() && mark[k] != 0 && near[k] == 0 && steps.iter().any(|s| mark[k - s] == 0 || mark[k + s] == 0)).collect();
    let mut large = vec![false; mark.len()];
    let mut todo: Vec<usize> = (0..rim.len()).filter(|k| rim[*k] && far[*k] == 0).collect();
    todo.iter().for_each(|k| large[*k] = true);
    while let Some(k) = todo.pop() {
        for c in [-1i64, 0, 1] {
            for b in [-1i64, 0, 1] {
                for a in [-1i64, 0, 1] {
                    let j = k as i64 + a + b * nx as i64 + c * edge as i64;
                    if j >= 0 && (j as usize) < rim.len() && rim[j as usize] && !large[j as usize] {
                        large[j as usize] = true;
                        todo.push(j as usize);
                    }
                }
            }
        }
    }
    let mut out = Filled { pos: vec![], nrm: vec![], weak: vec![] };
    let mut filled = vec![0u8; mark.len()];
    for k in (0..large.len()).filter(|k| large[*k]) {
        let c = [k % nx, k / nx % ny, k / edge];
        let mid = g.middle(k);
        if (0..3).any(|a| c[a] == 0 || c[a] + 1 == g.n[a]) || mid[2] < floor {
            continue;
        }
        let s: [f32; 3] = std::array::from_fn(|a| soft[k - steps[a]] - soft[k + steps[a]]);
        let l = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
        if l < 1e-6 {
            continue;
        }
        // From the middle of the cell to where the soft shape crosses one half.
        filled[k] = 1;
        let push = ((soft[k] - 0.5) * 2.0 / l).clamp(-1.0, 1.0);
        out.pos.push(std::array::from_fn(|a| mid[a] + s[a] / l * push * g.size));
        out.nrm.push(s.map(|v| v / l));
    }
    for _ in 0..REACH {
        filled = grow(&filled, &steps);
    }
    out.weak = cells.iter().map(|c| c.is_some_and(|k| measured[k] == 0 && filled[k] != 0)).collect();
    out
}

fn blur(f: &[f32], steps: &[usize; 3]) -> Vec<f32> {
    let mut f = f.to_vec();
    for s in steps {
        f = (0..f.len()).into_par_iter().with_min_len(1 << 14).map(|k| (if k >= *s { f[k - s] } else { 0.0 } + 2.0 * f[k] + f.get(k + s).copied().unwrap_or(0.0)) / 4.0).collect();
    }
    f
}
fn grow(f: &[u8], steps: &[usize; 3]) -> Vec<u8> {
    let mut g = f.to_vec();
    for k in (0..f.len()).filter(|k| f[*k] != 0) {
        for s in steps {
            if k + s < f.len() {
                g[k + s] = 1;
            }
            if k >= *s {
                g[k - s] = 1;
            }
        }
    }
    g
}
