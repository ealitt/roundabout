//! How far away everything in a photo is: PatchMatch against its neighbors, and then only
//! what several photos agree on.
//!
//! The method is WebSfM's (MIT, Felix Dahle): slanted planes, red-black sweeps, a window
//! weighted by likeness, and the photos that see the pixel best. On the graphics card it
//! runs in `shaders/depth.wgsl`; the version here is for the processor, eight samples at a
//! time.
use crate::confirm;
use crate::gpu::{self, Gpu};
use crate::job::{trouble, Job};
use crate::math::*;
use crate::sfm::{Model, Pose};
use crate::views::{Cam, Flat, Focus};
use anyhow::Result;
use multiversion::multiversion;
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug)]
pub struct Plan {
    pub sources: usize,
    pub sweeps: u32,
    /// Half the window, and the step between its samples.
    pub radius: i32,
    pub step: i32,
    /// Weigh every neighbor for every pixel (graphics card only).
    pub thorough: bool,
    /// Second looks: each measures again with what the other photos say about the same place.
    pub again: u32,
}
impl Plan {
    pub fn best_k(&self, sources: usize) -> usize {
        sources.div_ceil(2).clamp(1, 4)
    }
    pub fn samples(&self) -> usize {
        ((self.radius / self.step) as usize * 2 + 1).pow(2)
    }
}

/// One photo to measure.
pub struct Task {
    pub photo: usize,
    pub sources: Vec<usize>,
    pub range: [f32; 2],
    /// Known points this photo sees, in its own frame.
    known: Vec<[f32; 3]>,
    /// The object's surroundings in this photo's frame: middle and radius.
    ball: ([f32; 3], f32),
}
/// As measured, before the other photos have their say.
pub struct Raw {
    pub depth: Vec<f32>,
    pub normal: Vec<[f32; 3]>,
    pub cost: Vec<f32>,
}

/// From photo a's frame to photo b's.
pub fn relative(a: &Pose, b: &Pose) -> ([[f32; 3]; 3], [f32; 3]) {
    let r = matmul(&b.r, &transpose(&a.r));
    let t = sub(&b.t, &mul(&r, &a.t));
    (r.map(|v| v.map(|x| x as f32)), t.map(|x| x as f32))
}

impl Task {
    /// A starting depth per pixel: from the known points, 0 = none, below 0 = the line of
    /// sight misses the object's surroundings.
    pub fn seed(&self, f: &Flat) -> Vec<f32> {
        let (c, r) = self.ball;
        let far = c[0] * c[0] + c[1] * c[1] + c[2] * c[2] - r * r;
        let mut s = vec![0f32; f.w * f.h];
        for y in 0..f.h {
            for x in 0..f.w {
                let d = f.ray(x as f32, y as f32);
                let along = d[0] * c[0] + d[1] * c[1] + d[2] * c[2];
                let l = d[0] * d[0] + d[1] * d[1] + 1.0;
                if far > 0.0 && (along <= 0.0 || along * along < far * l) {
                    s[y * f.w + x] = -1.0;
                }
            }
        }
        for p in &self.known {
            let (x, y) = ((f.f * p[0] / p[2] + f.cx).round(), (f.f * p[1] / p[2] + f.cy).round());
            if x < 0.0 || y < 0.0 || x >= f.w as f32 || y >= f.h as f32 {
                continue;
            }
            let k = &mut s[y as usize * f.w + x as usize];
            if *k == 0.0 || (*k > 0.0 && p[2] < *k) {
                *k = p[2];
            }
        }
        s
    }
}

/// Which photos to compare each one with: those that share the most points with it, seen at
/// an angle that tells depth.
pub fn tasks(model: &Model, cams: &[Cam], focus: &Focus, plan: &Plan) -> Vec<Task> {
    let mut slot = vec![usize::MAX; model.poses.len()];
    cams.iter().enumerate().for_each(|(k, c)| slot[c.photo] = k);
    let mut seen: Vec<Vec<u32>> = vec![vec![]; cams.len()];
    let reach = focus.radius * 1.15 * 1.35;
    for (k, p) in model.points.iter().enumerate() {
        if norm(&sub(&p.at, &focus.center)) > reach {
            continue;
        }
        for (i, _) in &p.views {
            if slot[*i as usize] != usize::MAX {
                seen[slot[*i as usize]].push(k as u32);
            }
        }
    }
    (0..cams.len())
        .into_par_iter()
        .filter_map(|i| {
            let c = &cams[i];
            let mut score: HashMap<usize, f64> = HashMap::new();
            for k in &seen[i] {
                let p = &model.points[*k as usize];
                let a = unit(&sub(&p.at, &c.center));
                for (o, _) in &p.views {
                    let o = slot[*o as usize];
                    if o == usize::MAX || o == i {
                        continue;
                    }
                    let turn = dot(&a, &unit(&sub(&p.at, &cams[o].center))).clamp(-1.0, 1.0).acos().to_degrees();
                    // Too narrow measures nothing, too wide looks different.
                    let w = if turn < 3.0 { (turn / 3.0).powi(2) * 0.5 } else if turn < 10.0 { 0.6 + 0.4 * (turn - 3.0) / 7.0 } else if turn < 30.0 { 1.0 } else if turn < 60.0 { (60.0 - turn) / 30.0 } else { 0.0 };
                    *score.entry(o).or_default() += w;
                }
            }
            let mut list: Vec<(usize, f64)> = score.into_iter().filter(|s| s.1 >= 2.0).collect();
            list.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            // Of two that stand side by side, the second adds little.
            let mut sources: Vec<usize> = vec![];
            for near in [0.035, 0.0] {
                for (o, _) in &list {
                    if sources.len() < plan.sources.min(16) && !sources.contains(o) && sources.iter().all(|s| norm(&sub(&cams[*s].center, &cams[*o].center)) >= near * focus.distance) {
                        sources.push(*o);
                    }
                }
            }
            let known: Vec<[f32; 3]> = seen[i].iter().map(|k| add(&mul(&c.pose.r, &model.points[*k as usize].at), &c.pose.t).map(|v| v as f32)).filter(|p| p[2] > 0.0).collect();
            if sources.is_empty() || known.len() < 4 {
                return None;
            }
            let mut z: Vec<f32> = known.iter().map(|p| p[2]).collect();
            z.sort_by(f32::total_cmp);
            let at = |q: f32| z[((z.len() - 1) as f32 * q) as usize];
            let mid = add(&mul(&c.pose.r, &focus.center), &c.pose.t);
            let r = focus.radius * 1.15;
            // Between the nearest and farthest things known, and never past the surroundings.
            let pad = (at(0.97) - at(0.03)) * 0.3;
            let lo = (at(0.03) - pad).max((mid[2] - 1.7 * r) as f32).max(mid[2] as f32 * 0.05);
            let hi = (at(0.97) + pad).min((mid[2] + 1.7 * r) as f32);
            let range = if hi > lo * 1.01 { [lo, hi] } else { [(mid[2] - r).max(mid[2] * 0.1) as f32, (mid[2] + r) as f32] };
            Some(Task { photo: i, sources, range, known, ball: (mid.map(|v| v as f32), r as f32 * 1.1) })
        })
        .collect()
}

// ── The processor's version ─────────────────────────────────────────────────────
const L: usize = 8;
const MOST: usize = 128; // 11 × 11 samples, rounded up to whole groups
const INVALID: f32 = 1e9;
const VAR_FLOOR: f32 = 1e-4;
type P3 = [f32; 3];
const OUTSIDE: P3 = [0.0; 3];

/// What a second look at a photo starts from.
pub struct Again<'a> {
    /// The depth of this photo's sources as measured before, in the order of the task, and
    /// how wide each is.
    pub there: Vec<(&'a Map, usize)>,
    /// This photo's own planes, and the ones that bridge its sure points (none: `OUTSIDE`).
    pub own: Vec<P3>,
    pub bridge: Vec<P3>,
}
/// Sweeps of a second look, and how far its first ones reach.
pub const AGAIN: (u32, f32) = (2, 0.1);
/// What a pixel of difference between two photos' depths costs, and where it stops counting.
const APART: f32 = 0.2;
const MOST_APART: f32 = 3.0;

struct Src<'a> {
    /// Depth there, and the way there and back, for a second look.
    depth: &'a [f32],
    go: ([f32; 9], P3),
    back: ([f32; 9], P3),
    gray: &'a [u8],
    w: usize,
    a: [f32; 9],
    b: P3,
    max_x: f32,
    max_y: f32,
}
struct Window {
    w: [f32; MOST],
    wr: [f32; MOST],
    var: f32,
    mid: f32,
}
struct Offsets {
    n: usize,
    groups: usize,
    dx: [f32; MOST],
    dy: [f32; MOST],
    spatial: [f32; MOST],
}
struct Dice(u32);
impl Dice {
    #[inline(always)]
    fn new(i: usize, it: u32, parity: u32) -> Self {
        let mut h = (i as u64 + 1).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ ((it as u64) << 32 | parity as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
        h ^= h >> 29;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 32;
        Dice(h as u32 | 1)
    }
    #[inline(always)]
    fn f(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 * (1.0 / 16_777_216.0)
    }
}
#[inline(always)]
fn dp(a: &P3, b: &P3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline(always)]
fn one(a: P3) -> P3 {
    let k = 1.0 / dp(&a, &a).max(1e-30).sqrt();
    [a[0] * k, a[1] * k, a[2] * k]
}
/// A random direction facing the camera.
#[inline(always)]
fn random_normal(r: &mut Dice, ray: &P3) -> P3 {
    let rr = r.f().sqrt();
    let (s, c) = (r.f() * std::f32::consts::TAU).sin_cos();
    let z = (1.0 - rr * rr).max(0.0).sqrt();
    let h: P3 = if ray[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let cr = |a: &P3, b: &P3| -> P3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] };
    let t1 = one(cr(&h, ray));
    let t2 = cr(ray, &t1);
    std::array::from_fn(|k| t1[k] * rr * c + t2[k] * rr * s - ray[k] * z)
}
#[inline(always)]
fn nudge(r: &mut Dice, n: &P3, ray: &P3, scale: f32) -> P3 {
    let (ex, ey, pull) = ((r.f() - 0.5) * scale, (r.f() - 0.5) * scale, r.f() * 0.3 * scale);
    let p = one([n[0] + ex - pull * ray[0], n[1] + ey - pull * ray[1], n[2] - pull * ray[2]]);
    if dp(&p, ray) < -0.1 { p } else { *n }
}
/// The plane through `depth` on the line of sight, as m with 1/Z = m · ray.
#[inline(always)]
fn plane(n: &P3, ray: &P3, depth: f32) -> Option<P3> {
    let d = dp(n, ray) * depth;
    (d.abs() > 1e-9).then(|| [n[0] / d, n[1] / d, n[2] / d])
}

struct Scene<'a> {
    gray: &'a [u8],
    w: usize,
    h: usize,
    k: [f32; 3],
    srcs: Vec<Src<'a>>,
    best_k: usize,
    off: Offsets,
    color: [f32; 256],
    again: bool,
}
impl Scene<'_> {
    #[inline(always)]
    fn window(&self, u: usize, v: usize, out: &mut Window) {
        let o = &self.off;
        let c = self.gray[v * self.w + u];
        let mut vals = [0f32; MOST];
        let mut sum = 0.0;
        for k in 0..o.n {
            let (x, y) = (u as i32 + o.dx[k] as i32, v as i32 + o.dy[k] as i32);
            if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
                out.w[k] = 0.0;
                continue;
            }
            // SAFETY: inside the picture, checked above.
            let g = unsafe { *self.gray.get_unchecked(y as usize * self.w + x as usize) };
            let w = o.spatial[k] * self.color[g.abs_diff(c) as usize];
            vals[k] = g as f32 - c as f32;
            out.w[k] = w;
            sum += w;
        }
        out.w[o.n..o.groups * L].fill(0.0);
        let inv = 1.0 / sum;
        let mut mean = 0.0;
        for k in 0..o.n {
            out.w[k] *= inv;
            mean += out.w[k] * vals[k];
        }
        let mut var = 0.0;
        for k in 0..o.groups * L {
            let d = vals[k] - mean;
            out.wr[k] = out.w[k] * d;
            var += out.wr[k] * d;
        }
        out.var = var;
        out.mid = c as f32;
    }

    /// 1 − correlation of the window with one photo through the plane q.
    #[inline(always)]
    fn photo_cost(&self, s: &Src, win: &Window, u: f32, v: f32, q: &P3) -> f32 {
        let (a, b) = (&s.a, &s.b);
        let iz = q[0] * u + q[1] * v + q[2];
        let h0: P3 = std::array::from_fn(|r| a[r * 3] * u + a[r * 3 + 1] * v + a[r * 3 + 2] + b[r] * iz);
        let hx: P3 = std::array::from_fn(|r| a[r * 3] + b[r] * q[0]);
        let hy: P3 = std::array::from_fn(|r| a[r * 3 + 1] + b[r] * q[1]);
        // The window's corners bound it, so one test replaces one per sample.
        let r = -self.off.dy[0];
        for (cx, cy) in [(-r, -r), (r, -r), (-r, r), (r, r)] {
            let z = h0[2] + hx[2] * cx + hy[2] * cy;
            if z <= 1e-6 {
                return INVALID;
            }
            let (x, y) = (h0[0] + hx[0] * cx + hy[0] * cy, h0[1] + hx[1] * cx + hy[1] * cy);
            if x < 0.0 || y < 0.0 || x >= s.max_x * z || y >= s.max_y * z {
                return INVALID;
            }
        }
        let (mut sm, mut sq, mut cov) = ([0f32; L], [0f32; L], [0f32; L]);
        for g in 0..self.off.groups {
            let at = g * L;
            let dx: &[f32; L] = self.off.dx[at..at + L].try_into().unwrap();
            let dy: &[f32; L] = self.off.dy[at..at + L].try_into().unwrap();
            let w: &[f32; L] = win.w[at..at + L].try_into().unwrap();
            let wr: &[f32; L] = win.wr[at..at + L].try_into().unwrap();
            let (mut fx, mut fy, mut idx) = ([0f32; L], [0f32; L], [0i32; L]);
            for l in 0..L {
                let iz = 1.0 / (h0[2] + hx[2] * dx[l] + hy[2] * dy[l]);
                let x = (iz * (h0[0] + hx[0] * dx[l] + hy[0] * dy[l])).max(0.0).min(s.max_x);
                let y = (iz * (h0[1] + hx[1] * dx[l] + hy[1] * dy[l])).max(0.0).min(s.max_y);
                // SAFETY: both lie within a picture's sides.
                let (xi, yi) = unsafe { (x.to_int_unchecked::<i32>(), y.to_int_unchecked::<i32>()) };
                fx[l] = x - xi as f32;
                fy[l] = y - yi as f32;
                idx[l] = yi * s.w as i32 + xi;
            }
            let (mut p0, mut p1, mut p2, mut p3) = ([0f32; L], [0f32; L], [0f32; L], [0f32; L]);
            for l in 0..L {
                // SAFETY: the texel, its right neighbor and the row below exist: max_x and
                // max_y stop short of the last column and row.
                unsafe {
                    let i = idx[l] as usize;
                    p0[l] = *s.gray.get_unchecked(i) as f32;
                    p1[l] = *s.gray.get_unchecked(i + 1) as f32;
                    p2[l] = *s.gray.get_unchecked(i + s.w) as f32;
                    p3[l] = *s.gray.get_unchecked(i + s.w + 1) as f32;
                }
            }
            for l in 0..L {
                let t = p0[l] + (p1[l] - p0[l]) * fx[l];
                let b = p2[l] + (p3[l] - p2[l]) * fx[l];
                let val = t + (b - t) * fy[l] - win.mid;
                let wv = w[l] * val;
                sm[l] += wv;
                sq[l] += wv * val;
                cov[l] += wr[l] * val;
            }
        }
        let sum = |v: [f32; L]| v.iter().sum::<f32>();
        let mean = sum(sm);
        let var = sum(sq) - mean * mean;
        if var < VAR_FLOOR {
            return 2.0;
        }
        1.0 - (sum(cov) / (win.var * var).sqrt()).clamp(-1.0, 1.0)
    }

    /// How far off this pixel comes back, in pixels, after going to the other photo's surface
    /// through its own.
    #[inline(always)]
    fn apart(&self, s: &Src, u: f32, v: f32, iz: f32) -> f32 {
        let go = |m: &([f32; 9], P3), x: f32, y: f32, d: f32| -> P3 { std::array::from_fn(|r| (m.0[r * 3] * x + m.0[r * 3 + 1] * y + m.0[r * 3 + 2]) * d + m.1[r]) };
        let c = go(&s.go, u, v, 1.0 / iz);
        if c[2] <= 1e-6 {
            return MOST_APART;
        }
        let (x, y) = ((c[0] / c[2] + 0.5).floor(), (c[1] / c[2] + 0.5).floor());
        if !(x >= 0.0 && y >= 0.0 && x < s.w as f32 && y * (s.w as f32) + x < s.depth.len() as f32) {
            return MOST_APART;
        }
        let d = s.depth[y as usize * s.w + x as usize].abs();
        if d == 0.0 {
            return MOST_APART;
        }
        let b = go(&s.back, x, y, d);
        if b[2] <= 1e-6 {
            return MOST_APART;
        }
        ((b[0] / b[2] - u).hypot(b[1] / b[2] - v)).min(MOST_APART)
    }

    /// The mean of the best K photos; stops early once the plane can't score below `beat`.
    #[inline(always)]
    fn cost(&self, win: &Window, u: usize, v: usize, m: &P3, beat: f32) -> f32 {
        if win.var < VAR_FLOOR {
            return 2.0;
        }
        let [f, cx, cy] = self.k;
        let q = [m[0] / f, m[1] / f, m[2] - (m[0] * cx + m[1] * cy) / f];
        let mut low = [f32::INFINITY; 16];
        let mut kept = 0;
        for (at, s) in self.srcs.iter().enumerate() {
            let left = self.srcs.len() - at;
            if left < self.best_k && kept > 0 {
                let sure = kept.min(self.best_k - left);
                if low[..sure].iter().sum::<f32>() >= beat * (sure + left) as f32 {
                    return 2.0;
                }
            }
            let mut c = self.photo_cost(s, win, u as f32, v as f32, &q);
            if c >= INVALID {
                continue;
            }
            if self.again {
                c += APART * self.apart(s, u as f32, v as f32, q[0] * u as f32 + q[1] * v as f32 + q[2]);
            }
            let mut p = kept.min(self.best_k - 1);
            if kept == self.best_k && c >= low[p] {
                continue;
            }
            while p > 0 && c < low[p - 1] {
                low[p] = low[p - 1];
                p -= 1;
            }
            low[p] = c;
            kept = (kept + 1).min(self.best_k);
        }
        if kept == 0 { 2.0 } else { low[..kept].iter().sum::<f32>() / kept as f32 }
    }
}

#[multiversion(targets("x86_64+avx512f+avx512bw+avx512vl+avx512dq+avx2+fma", "x86_64+avx2+fma", "aarch64+neon"))]
fn sweep(sc: &Scene, planes: &mut [P3], costs: &mut [f32], seed: Option<&[f32]>, leave: Option<&[P3]>, range: [f32; 2], sweeps: u32, start: f32) {
    let (w, h) = (sc.w, sc.h);
    let [lo, hi] = range;
    let ray = |u: usize, v: usize| -> P3 { [(u as f32 - sc.k[1]) / sc.k[0], (v as f32 - sc.k[2]) / sc.k[0], 1.0] };
    let mut win = Window { w: [0.0; MOST], wr: [0.0; MOST], var: 0.0, mid: 0.0 };
    for v in 0..h {
        for u in 0..w {
            let i = v * w + u;
            if let Some(s) = seed {
                if s[i] < 0.0 {
                    planes[i] = OUTSIDE;
                    continue;
                }
                let mut dice = Dice::new(i, 0, 2);
                let d = if s[i] > 0.0 { s[i].clamp(lo, hi) } else { lo + dice.f() * (hi - lo) };
                let r1 = ray(u, v);
                let r = one(r1);
                planes[i] = plane(&random_normal(&mut dice, &r), &r1, d).unwrap_or([0.0, 0.0, 1.0 / d]);
            } else if planes[i] == OUTSIDE {
                continue;
            }
            sc.window(u, v, &mut win);
            costs[i] = sc.cost(&win, u, v, &planes[i], f32::INFINITY);
        }
    }
    for it in 0..sweeps {
        let scale = start * 0.5f32.powi(it as i32);
        for parity in 0..2usize {
            for v in 0..h {
                for u in ((v + parity) & 1..w).step_by(2) {
                    let i = v * w + u;
                    if planes[i] == OUTSIDE || (it > 0 && leave.is_some_and(|l| l[i] == confirm::SURE)) {
                        continue;
                    }
                    sc.window(u, v, &mut win);
                    // Nothing to compare here: no plane can score better than another.
                    if win.var < VAR_FLOOR {
                        continue;
                    }
                    let mut dice = Dice::new(i, it + 1, parity as u32);
                    let r1 = ray(u, v);
                    let (mut m, mut c) = (planes[i], costs[i]);
                    let mut tried = [m; 5];
                    let mut n = 1;
                    let near = [(u > 0).then(|| i - 1), (u + 1 < w).then_some(i + 1), (v > 0).then(|| i - w), (v + 1 < h).then_some(i + w)];
                    for j in near.into_iter().flatten() {
                        let p = planes[j];
                        let iz = dp(&p, &r1);
                        if !(iz * hi > 1.0 && iz * lo < 1.0) || tried[..n].contains(&p) {
                            continue;
                        }
                        tried[n] = p;
                        n += 1;
                        let cc = sc.cost(&win, u, v, &p, c);
                        if cc < c {
                            (c, m) = (cc, p);
                        }
                    }
                    let r = one(r1);
                    let mut d = (1.0 / dp(&m, &r1)).clamp(lo, hi);
                    let k = one(m);
                    let mut nn = [-k[0], -k[1], -k[2]];
                    let span = d.min(hi - lo) * 0.5 * scale;
                    // A fresh direction; then a nudged depth; then both nudged.
                    for way in 0..3 {
                        let (tn, td) = match way {
                            0 => (random_normal(&mut dice, &r), d),
                            1 => (nn, (d + (dice.f() * 2.0 - 1.0) * span).clamp(lo, hi)),
                            _ => {
                                let td = (d + (dice.f() * 2.0 - 1.0) * span).clamp(lo, hi);
                                (nudge(&mut dice, &nn, &r, scale), td)
                            }
                        };
                        let Some(p) = plane(&tn, &r1, td) else { continue };
                        let cc = sc.cost(&win, u, v, &p, c);
                        if cc < c {
                            (c, m, nn, d) = (cc, p, tn, td);
                        }
                    }
                    planes[i] = m;
                    costs[i] = c;
                }
            }
        }
    }
}

/// Starts every pixel from the better of its own plane and the one that bridges the sure
/// points around it, and sweeps from there. → the plain cost, without the other photos' say
#[allow(clippy::too_many_arguments)]
fn look_again(sc: &Scene, own: &[P3], bridge: &[P3], planes: &mut [P3], costs: &mut [f32], range: [f32; 2], sweeps: u32, start: f32) {
    let mut win = Window { w: [0.0; MOST], wr: [0.0; MOST], var: 0.0, mid: 0.0 };
    for v in 0..sc.h {
        for u in 0..sc.w {
            let i = v * sc.w + u;
            planes[i] = own[i];
            if bridge[i] != OUTSIDE && bridge[i] != confirm::SURE && own[i] != OUTSIDE {
                sc.window(u, v, &mut win);
                let c = sc.cost(&win, u, v, &own[i], f32::INFINITY);
                if sc.cost(&win, u, v, &bridge[i], c) < c {
                    planes[i] = bridge[i];
                }
            }
        }
    }
    sweep(sc, planes, costs, None, Some(bridge), range, sweeps, start);
}

fn on_processor(levels: &[Vec<Flat>], task: &Task, plan: &Plan, again: Option<&Again>, job: &Job) -> Result<Raw> {
    let mut off = Offsets { n: 0, groups: 0, dx: [0.0; MOST], dy: [0.0; MOST], spatial: [0.0; MOST] };
    let r = plan.radius / plan.step * plan.step;
    for y in (-r..=r).step_by(plan.step as usize) {
        for x in (-r..=r).step_by(plan.step as usize) {
            off.dx[off.n] = x as f32;
            off.dy[off.n] = y as f32;
            off.spatial[off.n] = (-((x * x + y * y) as f32) * 0.5 / (plan.radius * plan.radius) as f32).exp();
            off.n += 1;
        }
    }
    off.groups = off.n.div_ceil(L);
    let mut sc = Scene { gray: &[], w: 0, h: 0, k: [0.0; 3], srcs: vec![], best_k: plan.best_k(task.sources.len()), off, color: std::array::from_fn(|i| (-((i * i) as f32) * 0.5 / 625.0).exp()), again: again.is_some() };
    let mut planes: Vec<P3> = vec![];
    let mut costs: Vec<f32> = vec![];
    let mut start = 1.0;
    let last = levels.len() - 1;
    for (li, photos) in levels.iter().enumerate().skip(if again.is_some() { last } else { 0 }) {
        job.check()?;
        let f = &photos[task.photo];
        let (pw, ph) = (sc.w, sc.h);
        (sc.gray, sc.w, sc.h, sc.k) = (&f.gray, f.w, f.h, [f.f, f.cx, f.cy]);
        sc.srcs = task
            .sources
            .iter()
            .enumerate()
            .map(|(k, s)| {
                let p = &photos[*s];
                let (r, t) = relative(&f.pose, &p.pose);
                let way = |a: &Flat, b: &Flat| -> ([f32; 9], P3) {
                    let (r, t) = relative(&a.pose, &b.pose);
                    let k = |row: usize, c: usize| match row { 0 => b.f * r[0][c] + b.cx * r[2][c], 1 => b.f * r[1][c] + b.cy * r[2][c], _ => r[2][c] };
                    let m = std::array::from_fn(|i| { let row = i / 3; match i % 3 { 0 => k(row, 0) / a.f, 1 => k(row, 1) / a.f, _ => k(row, 2) - (k(row, 0) * a.cx + k(row, 1) * a.cy) / a.f } });
                    (m, [b.f * t[0] + b.cx * t[2], b.f * t[1] + b.cy * t[2], t[2]])
                };
                let row = |k: usize, c: usize| match k {
                    0 => p.f * r[0][c] + p.cx * r[2][c],
                    1 => p.f * r[1][c] + p.cy * r[2][c],
                    _ => r[2][c],
                };
                let mut a = [0f32; 9];
                for k in 0..3 {
                    a[k * 3] = row(k, 0) / f.f;
                    a[k * 3 + 1] = row(k, 1) / f.f;
                    a[k * 3 + 2] = row(k, 2) - (row(k, 0) * f.cx + row(k, 1) * f.cy) / f.f;
                }
                Src { depth: again.map_or(&[], |g| &g.there[k].0.depth), go: way(f, p), back: way(p, f), gray: &p.gray, w: p.w, a, b: [p.f * t[0] + p.cx * t[2], p.f * t[1] + p.cy * t[2], t[2]], max_x: (p.w - 1) as f32 - 0.004, max_y: (p.h - 1) as f32 - 0.004 }
            })
            .collect();
        let n = f.w * f.h;
        let sweeps = plan.sweeps + (last - li) as u32;
        let mut next = vec![OUTSIDE; n];
        costs = vec![2.0; n];
        if let Some(g) = again {
            look_again(&sc, &g.own, &g.bridge, &mut next, &mut costs, task.range, AGAIN.0, AGAIN.1);
        } else if li == 0 {
            let seed = task.seed(f);
            sweep(&sc, &mut next, &mut costs, Some(&seed), None, task.range, sweeps, start);
        } else {
            // The coarse picture's planes, as they are: m is the same at any size.
            for y in 0..f.h {
                for x in 0..f.w {
                    next[y * f.w + x] = planes[(y / 2).min(ph - 1) * pw + (x / 2).min(pw - 1)];
                }
            }
            sweep(&sc, &mut next, &mut costs, None, None, task.range, sweeps, start);
        }
        planes = next;
        if again.is_some() {
            // What counts in the end is how alike the photos look there.
            sc.again = false;
            let mut win = Window { w: [0.0; MOST], wr: [0.0; MOST], var: 0.0, mid: 0.0 };
            for i in 0..n {
                if planes[i] != OUTSIDE {
                    sc.window(i % sc.w, i / sc.w, &mut win);
                    costs[i] = sc.cost(&win, i % sc.w, i / sc.w, &planes[i], f32::INFINITY);
                }
            }
        }
        start = (2.0 * start * 0.5f32.powi(sweeps as i32 - 1)).min(1.0);
    }
    let f = &levels[last][task.photo];
    Ok(Raw {
        depth: planes.iter().enumerate().map(|(i, m)| if *m == OUTSIDE { 0.0 } else { 1.0 / dp(m, &f.ray((i % f.w) as f32, (i / f.w) as f32)) }).collect(),
        normal: planes.iter().map(|m| if *m == OUTSIDE { [0.0, 0.0, -1.0] } else { one(*m).map(|v| -v) }).collect(),
        cost: costs,
    })
}

// ── All photos ──────────────────────────────────────────────────────────────────
/// One photo's depth, kept small: 7 bytes a pixel.
pub struct Map {
    /// 0 = nothing sure.
    pub depth: Vec<f32>,
    /// In the photo's own frame, in 127ths.
    pub normal: Vec<[i8; 3]>,
}

/// The pyramid: `levels[last]` are the photos as given.
fn pyramid(photos: Vec<Flat>) -> Vec<Vec<Flat>> {
    let mut levels = vec![photos];
    while levels[0].iter().map(|p| p.w.max(p.h)).max().unwrap_or(0) > 640 {
        let next = levels[0].par_iter().map(Flat::half).collect();
        levels.insert(0, next);
    }
    levels
}

/// Measures every task's photo. → maps by photo, None where there was nothing to go by; and
/// the photos again
pub fn measure(photos: Vec<Flat>, tasks: &[Task], plan: Plan, worst: f32, gpu: Option<&Gpu>, job: &Job) -> Result<(Vec<Option<Map>>, Vec<Flat>)> {
    let mut levels = pyramid(photos);
    let n = levels[0].len();
    let done = AtomicUsize::new(0);
    let rounds = 1 + plan.again as usize;
    // Depth below 0: measured, but not sure.
    let pack = |t: &Task, r: Raw| -> Map {
        let k = done.fetch_add(1, Ordering::Relaxed) + 1;
        job.progress("depth", k as f64 / (tasks.len() * rounds) as f64, format!("{} of {} photos{}", (k - 1) % tasks.len() + 1, tasks.len(), if k > tasks.len() { ", second look" } else { "" }));
        let [lo, hi] = t.range;
        // At the very end of the range means: somewhere past it.
        let ok = |i: usize| r.cost[i] <= worst && r.depth[i] > lo * 1.0005 && r.depth[i] < hi * 0.9995;
        Map { depth: (0..r.depth.len()).map(|i| if ok(i) { r.depth[i] } else { -r.depth[i] }).collect(), normal: r.normal.iter().map(|n| n.map(|v| (v * 127.0) as i8)).collect() }
    };
    let failed = AtomicBool::new(false);
    let stack = gpu.filter(|g| g.alive()).and_then(|g| match gpu::depth::Stack::new(g, &levels) {
        Ok(s) => Some(s),
        Err(e) => {
            job.log(format!("Depth on the processor: {e}"));
            None
        }
    });
    let own = Plan { thorough: false, ..plan };
    let near = confirm::neighbors(tasks, n);
    let mut out: Vec<Option<Map>> = (0..n).map(|_| None).collect();
    for round in 0..rounds {
        let photos = levels.last().unwrap();
        let sure = |i: usize| confirm::confirmed(&out, photos, i, &near[i], 2.min(near[i].len().max(1)));
        if plan.again > 0 {
            report(round, &out, tasks, &sure, job);
        }
        let made: Vec<(usize, Map)> = tasks
            .par_iter()
            .with_max_len(1)
            .map(|t| {
                job.check()?;
                let again = out[t.photo].as_ref().filter(|_| round > 0 && t.sources.iter().all(|s| out[*s].is_some())).map(|m| {
                    let f = &photos[t.photo];
                    let own = (0..m.depth.len()).map(|i| { let n = m.normal[i].map(|v| v as f32); let r = f.ray((i % f.w) as f32, (i / f.w) as f32); if m.depth[i] == 0.0 { OUTSIDE } else { plane(&n, &r, m.depth[i].abs()).unwrap_or(OUTSIDE) } }).collect();
                    Again { there: t.sources.iter().filter_map(|s| Some((out[*s].as_ref()?, photos[*s].w))).collect(), own, bridge: confirm::bridge(f, &m.depth, &sure(t.photo)) }
                });
                if let Some(s) = stack.as_ref().filter(|_| !failed.load(Ordering::Relaxed)) {
                    match s.measure(&levels, t, &plan, again.as_ref()) {
                        Ok(r) => return Ok((t.photo, pack(t, r))),
                        Err(e) => {
                            if !failed.swap(true, Ordering::Relaxed) {
                                job.log(format!("The processor measures the rest: {e}"));
                            }
                        }
                    }
                }
                Ok((t.photo, pack(t, on_processor(&levels, t, &own, again.as_ref(), job)?)))
            })
            .collect::<Result<_>>()?;
        for (i, m) in made {
            out[i] = Some(m);
        }
    }
    if plan.again > 0 {
        let photos = levels.last().unwrap();
        report(rounds, &out, tasks, &|i| confirm::confirmed(&out, photos, i, &near[i], 2.min(near[i].len().max(1))), job);
    }
    drop(stack);
    if let Some(g) = gpu {
        g.tidy();
    }
    out.par_iter_mut().flatten().for_each(|m| m.depth.iter_mut().for_each(|d| *d = d.max(0.0)));
    if out.iter().flatten().next().is_none() {
        return Err(trouble("no-depth", ""));
    }
    Ok((out, levels.pop().unwrap()))
}

/// How much the photos confirm of each other.
fn report(round: usize, out: &[Option<Map>], tasks: &[Task], sure: &(dyn Fn(usize) -> Vec<bool> + Sync), job: &Job) {
    if round == 0 {
        return;
    }
    let (yes, all) = tasks.par_iter().map(|t| (sure(t.photo).iter().filter(|v| **v).count(), out[t.photo].as_ref().map_or(0, |m| m.depth.iter().filter(|d| **d != 0.0).count()))).reduce(|| (0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    job.log(format!("Look {round}: other photos confirm {:.1}% of the depth", 100.0 * yes as f64 / all.max(1) as f64));
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sfm::{Lens, Point};
    use crate::views;
    use image::RgbImage;

    /// Five photos of a patterned ball in front of a patterned wall.
    /// `strong`: how much the pattern stands out, 1 = plenty. Each photo has noise of its own.
    pub fn ball_scene() -> (Vec<Flat>, Vec<Cam>, Model, impl Fn(usize, usize, usize) -> Option<f64>) {
        ball_scene_of(1.0, 0.0)
    }
    pub fn ball_scene_of(strong: f64, noise: f64) -> (Vec<Flat>, Vec<Cam>, Model, impl Fn(usize, usize, usize) -> Option<f64>) {
        let (w, h, f) = (240usize, 180usize, 260.0);
        let cams: Vec<Cam> = (0..5)
            .map(|i| {
                let a = (i as f64 - 2.0) * 0.12;
                let c = [6.0 * a.sin(), 0.4 * (i % 2) as f64, -6.0 * a.cos()];
                let z = unit(&scale(&c, -1.0));
                let x = unit(&cross(&[0.0, 1.0, 0.0], &z));
                let r = [x, cross(&z, &x), z];
                let pose = Pose { r, t: scale(&mul(&r, &c), -1.0) };
                Cam { photo: i, name: i.to_string(), pose, lens: Lens { f, cx: w as f64 / 2.0, cy: h as f64 / 2.0, k: [0.0; 3] }, w: w as f64, h: h as f64, center: c }
            })
            .collect();
        let hit = move |c: &Cam, x: f64, y: f64| -> (f64, V3) {
            let d = [(x - c.lens.cx) / f, (y - c.lens.cy) / f, 1.0];
            let g = tmul(&c.pose.r, &d);
            let (b, q, aa) = (dot(&c.center, &g), dot(&c.center, &c.center) - 1.44, dot(&g, &g));
            let disc = b * b - aa * q;
            let t = if disc > 0.0 { (-b - disc.sqrt()) / aa } else { (2.5 - c.center[2]) / g[2] };
            (t, add(&c.center, &scale(&g, t)))
        };
        let paint = |p: &V3| {
            let mut v = 0.0;
            for (k, s) in [(3.1, 1.0), (7.3, 0.8), (13.7, 0.6), (23.0, 0.4)] {
                v += s * ((p[0] * k + 1.3 * (p[1] * k * 0.7).sin()).sin() * (p[1] * k * 1.1 + p[2] * k * 0.9).cos());
            }
            128.0 + 60.0 * strong * v
        };
        let mut dice = Dice::new(7, 0, 0);
        let flats = cams
            .iter()
            .map(|c| {
                let img = RgbImage::from_fn(w as u32, h as u32, |x, y| {
                    let v = paint(&hit(c, x as f64, y as f64).1) + noise * (dice.f() + dice.f() + dice.f() - 1.5) as f64 * 2.0;
                    let v = v.clamp(0.0, 255.0) as u8;
                    image::Rgb([v, v, v])
                });
                views::flatten(&img, c, true)
            })
            .collect();
        let mut points = vec![];
        for y in (20..h - 20).step_by(16) {
            for x in (20..w - 20).step_by(16) {
                points.push(Point { at: hit(&cams[2], x as f64, y as f64).1, views: (0..5).map(|i| (i, 0)).collect() });
            }
        }
        let model = Model { poses: cams.iter().map(|c| Some(c.pose)).collect(), lenses: cams.iter().map(|c| c.lens).collect(), colors: vec![], points, error: 0.0 };
        let c2 = cams.clone();
        (flats, cams, model, move |i: usize, x: usize, y: usize| Some(hit(&c2[i], x as f64, y as f64).0))
    }

    #[test]
    fn measures_a_ball_on_card_and_processor() {
        let (flats, cams, model, truth) = ball_scene();
        let focus = Focus { center: [0.0; 3], radius: 2.6, distance: 6.0 };
        let gpu = Gpu::open(true);
        for (name, g, thorough) in [("processor", None, false), ("card, quick", gpu.as_deref(), false), ("card, thorough", gpu.as_deref(), true)] {
            if name != "processor" && g.is_none() {
                continue;
            }
            let plan = Plan { sources: 4, sweeps: 4, radius: 3, step: 1, thorough, again: 0 };
            let t = tasks(&model, &cams, &focus, &plan);
            assert_eq!(t.len(), 5);
            let t0 = std::time::Instant::now();
            let said = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
            let s2 = said.clone();
            let job = Job::new(move |e| if let crate::job::Event::Log(t) = e { s2.lock().unwrap().push_str(&t) });
            let (maps, _) = measure(flats.clone(), &t, plan, 0.6, g, &job).unwrap();
            assert_eq!(*said.lock().unwrap(), "", "{name}");
            let m = maps[2].as_ref().unwrap();
            let (mut near, mut all) = (0, 0);
            for y in 12..168 {
                for x in 12..228 {
                    let d = truth(2, x, y).unwrap();
                    all += 1;
                    near += ((m.depth[y * 240 + x] as f64 / d - 1.0).abs() < 0.01) as usize;
                }
            }
            println!("{name}: {near} of {all} within 1%, {:?}", t0.elapsed());
            assert!(near * 100 > all * 85, "{name}: {near} of {all}");
        }
    }

    /// A faint pattern under noise, as on a plain glazed pot: a second look finds more of it,
    /// and no more of it wrong.
    #[test]
    fn a_second_look_finds_more_and_stays_right() {
        let (flats, cams, model, truth) = ball_scene_of(0.1, 2.0);
        let focus = Focus { center: [0.0; 3], radius: 2.6, distance: 6.0 };
        let job = Job::new(|_| ());
        let gpu = Gpu::open(true);
        for g in [None, gpu.as_deref()] {
            let mut seen = vec![];
            for again in [0, 1, 2] {
                let plan = Plan { sources: 4, sweeps: 4, radius: 3, step: 1, thorough: false, again };
                let t = tasks(&model, &cams, &focus, &plan);
                let (maps, _) = measure(flats.clone(), &t, plan, 0.9, g, &job).unwrap();
                let (mut right, mut wrong, mut off) = (0, 0, vec![]);
                for i in 0..5 {
                    let near: Vec<usize> = (0..5).filter(|k| *k != i).collect();
                    let sure = confirm::confirmed(&maps, &flats, i, &near, 2);
                    for y in 12..168 {
                        for x in 12..228 {
                            let k = y * 240 + x;
                            if sure[k] {
                                let e = (maps[i].as_ref().unwrap().depth[k] as f64 / truth(i, x, y).unwrap() - 1.0).abs();
                                if e < 0.01 { right += 1 } else { wrong += 1 }
                                off.push(e);
                            }
                        }
                    }
                }
                off.sort_by(f64::total_cmp);
                println!("{} again {again}: {right} right, {wrong} wrong of {}, middle {:.4}", if g.is_some() { "card" } else { "processor" }, 5 * 156 * 216, off[off.len() / 2]);
                seen.push((right, wrong, off[off.len() / 2]));
            }
            assert!(seen[1].0 as f64 > seen[0].0 as f64 * 1.15, "{seen:?}");
            assert!((seen[1].1 as f64 / seen[1].0 as f64) < seen[0].1 as f64 / seen[0].0 as f64 + 0.02 && seen[1].2 < seen[0].2 * 1.05, "{seen:?}");
        }
    }
}
