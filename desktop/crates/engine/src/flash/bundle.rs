//! Points from all photos that see them, and least squares over photos, points and lenses.
//!
//! Ported from `csrc/ba.cu`, `csrc/match.cu` (tracks) and from `Tracks`, `build_tracks`,
//! `pick_subset`, `bundle_adjust`, `triangulate` and `stats` in `flashsfm/backend.py` of
//! FlashSfM (Apache License 2.0). Changed: Rust in place of CUDA and PyTorch, long numbers,
//! and each photo's rows are summed by one core, so that nothing needs a lock. What does not
//! move is left out of the system instead of being held by ones on its diagonal.
use super::dense;
use super::pair::{rodrigues, upright};
use super::Link;
use crate::gpu::Gpu;
use crate::math::*;
use rayon::prelude::*;

/// Details that are one point, longest lists first.
#[derive(Clone, Default)]
pub struct Tracks {
    pub start: Vec<usize>,
    pub photo: Vec<u32>,
    pub feature: Vec<u32>,
    pub xy: Vec<[f64; 2]>,
}
impl Tracks {
    pub fn len(&self) -> usize {
        self.start.len().saturating_sub(1)
    }
    pub fn of(&self, t: usize) -> std::ops::Range<usize> {
        self.start[t]..self.start[t + 1]
    }
    /// The lists that stay, each as the observations that stay, longest first again.
    fn rebuild(&self, mut lists: Vec<(usize, Vec<usize>)>) -> (Tracks, Vec<usize>) {
        lists.sort_by_key(|l| (std::cmp::Reverse(l.1.len()), l.0));
        let mut out = Tracks { start: vec![0], ..Default::default() };
        for (_, l) in &lists {
            for o in l {
                out.photo.push(self.photo[*o]);
                out.feature.push(self.feature[*o]);
                out.xy.push(self.xy[*o]);
            }
            out.start.push(out.photo.len());
        }
        (out, lists.into_iter().map(|l| l.0).collect())
    }
    pub fn keep(&self, keep: &[bool], good: impl Fn(usize) -> bool, least: usize) -> (Tracks, Vec<usize>) {
        self.rebuild((0..self.len()).filter(|t| good(*t)).map(|t| (t, self.of(t).filter(|o| keep[*o]).collect::<Vec<_>>())).filter(|l| l.1.len() >= least).collect())
    }
    pub fn some(&self, pick: impl Fn(usize) -> bool) -> Tracks {
        self.rebuild((0..self.len()).filter(|t| pick(*t)).map(|t| (t, self.of(t).collect())).collect()).0
    }

    /// Follows the matches from photo to photo. A list that has two details of one photo
    /// loses both.
    pub fn follow(features: &[&[[f32; 2]]], links: &[Link], used: &[bool]) -> Tracks {
        const MOST: usize = 64;
        let mut base = vec![0usize; features.len() + 1];
        (0..features.len()).for_each(|i| base[i + 1] = base[i] + features[i].len());
        let mut up: Vec<u32> = (0..base[features.len()] as u32).collect();
        fn top(up: &mut [u32], mut x: u32) -> u32 {
            while up[x as usize] != x {
                up[x as usize] = up[up[x as usize] as usize];
                x = up[x as usize];
            }
            x
        }
        for (l, _) in links.iter().zip(used).filter(|x| *x.1) {
            for (m, _) in l.matches.iter().zip(&l.view.fits).filter(|x| *x.1) {
                let (a, b) = (top(&mut up, base[l.a] as u32 + m[0]), top(&mut up, base[l.b] as u32 + m[1]));
                up[a.max(b) as usize] = a.min(b);
            }
        }
        let mut all: Vec<(u32, u32)> = vec![];
        let mut size = vec![0u32; up.len()];
        for x in 0..up.len() as u32 {
            size[top(&mut up, x) as usize] += 1;
        }
        for x in 0..up.len() as u32 {
            let t = top(&mut up, x);
            if size[t as usize] > 1 {
                all.push((t, x));
            }
        }
        all.sort_unstable();
        let photo = |x: u32| base.partition_point(|b| *b <= x as usize) - 1;
        let mut whole = Tracks { start: vec![0], ..Default::default() };
        for l in all.chunk_by(|a, b| a.0 == b.0) {
            let own: Vec<(usize, u32)> = l.iter().map(|x| (photo(x.1), x.1)).collect();
            let once: Vec<_> = own.iter().enumerate().filter(|(k, x)| (*k == 0 || own[k - 1].0 != x.0) && own.get(k + 1).is_none_or(|y| y.0 != x.0)).map(|x| *x.1).take(MOST).collect();
            if once.len() < 2 {
                continue;
            }
            for (p, x) in once {
                let f = x as usize - base[p];
                whole.photo.push(p as u32);
                whole.feature.push(f as u32);
                whole.xy.push(features[p][f].map(|v| v as f64));
            }
            whole.start.push(whole.photo.len());
        }
        whole.some(|_| true)
    }
    /// Enough to place the photos by: the `q` longest lists of every photo.
    pub fn longest(&self, photos: usize, q: usize) -> Tracks {
        let mut has = vec![0; photos];
        let pick: Vec<bool> = (0..self.len())
            .map(|t| {
                let mut pick = false;
                for o in self.of(t) {
                    let h = &mut has[self.photo[o] as usize];
                    pick |= *h < q;
                    *h += 1;
                }
                pick
            })
            .collect();
        self.some(|t| pick[t])
    }
}

/// Numbers of a lens: its focal length as a share of each photo's `size`, a bend, how far its
/// middle is from the photo's, also as a share, and two more bends. A point at r from the
/// middle shows at f·(1 + k₁·r² + k₂·r⁴ + k₃·r⁶)·r.
pub const NL: usize = 6;
pub type LensNumbers = [f64; NL];
/// Which of them may change.
pub const PLAIN: [bool; NL] = [true, true, false, false, false, false];

/// How the photos were taken.
#[derive(Clone)]
pub struct Cameras {
    pub r: Vec<M3>,
    pub c: Vec<V3>,
    pub lens: Vec<LensNumbers>,
    /// Which lens each photo has, and where its middle is.
    pub of: Vec<usize>,
    pub size: Vec<f64>,
    pub mid: Vec<[f64; 2]>,
}

struct Obs {
    e: [f64; 2],
    /// By the photo's turn and center, by the point, by the lens.
    cam: [[f64; 6]; 2],
    pt: [[f64; 3]; 2],
    lens: [[f64; NL]; 2],
    w: f64,
    rho: f64,
    ok: bool,
}
impl Cameras {
    #[inline(always)]
    fn see(&self, photo: usize, xy: &[f64; 2], x: &V3, s2: f64) -> Obs {
        let r = &self.r[photo];
        let p = mul(r, &sub(x, &self.c[photo]));
        if p[2] <= 1e-4 {
            return Obs { e: [0.0; 2], cam: [[0.0; 6]; 2], pt: [[0.0; 3]; 2], lens: [[0.0; NL]; 2], w: 0.0, rho: 8.0 * s2, ok: false };
        }
        let size = self.size[photo];
        let [f, k1, dx, dy, k2, k3] = self.lens[self.of[photo]];
        let f = f * size;
        let mid = [self.mid[photo][0] + dx * size, self.mid[photo][1] + dy * size];
        let iz = 1.0 / p[2];
        let (u, v) = (p[0] * iz, p[1] * iz);
        let q = u * u + v * v;
        let d = 1.0 + q * (k1 + q * (k2 + q * k3));
        let k = k1 + q * (2.0 * k2 + q * 3.0 * k3);
        let e = [f * d * u + mid[0] - xy[0], f * d * v + mid[1] - xy[1]];
        let (a, b, c) = (f * (d + 2.0 * k * u * u), f * 2.0 * k * u * v, f * (d + 2.0 * k * v * v));
        let g = [[a * iz, b * iz, -(a * u + b * v) * iz], [b * iz, c * iz, -(b * u + c * v) * iz]];
        let pt: [[f64; 3]; 2] = std::array::from_fn(|i| tmul(r, &g[i]));
        let cam = std::array::from_fn(|i| {
            let (g, t) = (&g[i], &pt[i]);
            [g[2] * p[1] - g[1] * p[2], g[0] * p[2] - g[2] * p[0], g[1] * p[0] - g[0] * p[1], -t[0], -t[1], -t[2]]
        });
        let s = (e[0] * e[0] + e[1] * e[1]) / s2;
        Obs { e, cam, pt, lens: [[f * d * u, f * q * u, size, 0.0, f * q * q * u, f * q * q * q * u], [f * d * v, f * q * v, 0.0, size, f * q * q * v, f * q * q * q * v]], w: 1.0 / (1.0 + s), rho: s2 * (1.0 + s).ln(), ok: true }
    }
}

/// The inverse of a symmetric 3 × 3.
fn inverse(v: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let c = [cross(&v[1], &v[2]), cross(&v[2], &v[0]), cross(&v[0], &v[1])];
    let d = 1.0 / dot(&v[0], &c[0]);
    c.map(|r| scale(&r, d))
}

/// What a round of least squares needs of every list: its point taken out of the equations.
struct Round {
    obs: Vec<Obs>,
    /// For each observation, its photo's and its lens's part against the point.
    w: Vec<([V3; 6], [V3; NL])>,
    inv: Vec<[[f64; 3]; 3]>,
    g: Vec<V3>,
    s: Vec<f64>,
    rhs: Vec<f64>,
    cost: f64,
}

pub struct How {
    pub rounds: usize,
    pub scale: f64,
    pub tolerance: f64,
    pub damp: f64,
    pub turns_fixed: bool,
    pub lens: [bool; NL],
}

fn build(tr: &Tracks, by_photo: &[Vec<(u32, u32)>], at: &Cameras, x: &[V3], damp: f64, s2: f64) -> Round {
    let (n, g_n) = (at.r.len(), at.lens.len());
    let m = 6 * n + NL * g_n;
    let parts: Vec<_> = (0..tr.len())
        .into_par_iter()
        .with_min_len(256)
        .map(|t| {
            let obs: Vec<Obs> = tr.of(t).map(|o| at.see(tr.photo[o] as usize, &tr.xy[o], &x[t], s2)).collect();
            let (mut v, mut g) = ([[0.0; 3]; 3], [0.0; 3]);
            for q in &obs {
                for i in 0..3 {
                    for j in 0..3 {
                        v[i][j] += q.w * (q.pt[0][i] * q.pt[0][j] + q.pt[1][i] * q.pt[1][j]);
                    }
                    g[i] += q.w * (q.pt[0][i] * q.e[0] + q.pt[1][i] * q.e[1]);
                }
            }
            let tr_ = (v[0][0] + v[1][1] + v[2][2]) * 1e-6 + 1e-12;
            (0..3).for_each(|i| v[i][i] += v[i][i] * damp + tr_);
            let w: Vec<([V3; 6], [V3; NL])> = obs
                .iter()
                .map(|q| (std::array::from_fn(|i| std::array::from_fn(|j| q.w * (q.cam[0][i] * q.pt[0][j] + q.cam[1][i] * q.pt[1][j]))), std::array::from_fn(|i| std::array::from_fn(|j| q.w * (q.lens[0][i] * q.pt[0][j] + q.lens[1][i] * q.pt[1][j])))))
                .collect();
            (obs, w, inverse(&v), g)
        })
        .collect();
    let (mut obs, mut w, mut inv, mut g) = (Vec::with_capacity(tr.photo.len()), Vec::with_capacity(tr.photo.len()), Vec::with_capacity(tr.len()), Vec::with_capacity(tr.len()));
    for (o, ww, i, gg) in parts {
        obs.extend(o);
        w.extend(ww);
        inv.push(i);
        g.push(gg);
    }
    let cost = obs.iter().map(|q| q.rho).sum();
    // The sum over a list's photos of one lens.
    let lens_sum = |t: usize, l: usize| -> [V3; NL] {
        let mut s = [[0.0; 3]; NL];
        for o in tr.of(t) {
            if at.of[tr.photo[o] as usize] == l {
                (0..NL).for_each(|i| s[i] = add(&s[i], &w[o].1[i]));
            }
        }
        s
    };
    let mut s = vec![0.0; m * m];
    let mut rhs = vec![0.0; m];
    let (top, border) = s.split_at_mut(6 * n * m);
    // Each photo's rows, and next to them what it has in common with the lenses.
    let sides: Vec<Vec<[[f64; 6]; NL]>> = top
        .par_chunks_mut(6 * m)
        .zip(rhs[..6 * n].par_chunks_mut(6))
        .enumerate()
        .map(|(k, (rows, rhs))| {
            let mut side = vec![[[0.0; 6]; NL]; g_n];
            let own = at.of[k];
            for (t, o) in &by_photo[k] {
                let (t, o) = (*t as usize, *o as usize);
                let (q, wo) = (&obs[o], &w[o].0);
                let ig = mul(&inv[t], &g[t]);
                let y: [V3; 6] = std::array::from_fn(|i| mul(&inv[t], &wo[i]));
                for i in 0..6 {
                    rhs[i] += dot(&wo[i], &ig) - q.w * (q.cam[0][i] * q.e[0] + q.cam[1][i] * q.e[1]);
                    for j in 0..=i {
                        rows[i * m + 6 * k + j] += q.w * (q.cam[0][i] * q.cam[0][j] + q.cam[1][i] * q.cam[1][j]);
                    }
                    for j in 0..NL {
                        side[own][j][i] += q.w * (q.lens[0][j] * q.cam[0][i] + q.lens[1][j] * q.cam[1][i]);
                    }
                }
                for p in tr.start[t]..=o {
                    let (l, u) = (tr.photo[p] as usize * 6, &w[p].0);
                    for i in 0..6 {
                        let r = &mut rows[i * m + l..i * m + l + 6];
                        for j in 0..6 {
                            r[j] -= dot(&y[i], &u[j]);
                        }
                    }
                }
                for (h, side) in side.iter_mut().enumerate() {
                    let z = lens_sum(t, h);
                    for j in 0..NL {
                        for i in 0..6 {
                            side[j][i] -= dot(&y[i], &z[j]);
                        }
                    }
                }
            }
            side
        })
        .collect();
    for (k, side) in sides.iter().enumerate() {
        for (h, b) in side.iter().enumerate() {
            for j in 0..NL {
                border[(NL * h + j) * m + 6 * k..(NL * h + j) * m + 6 * k + 6].copy_from_slice(&b[j]);
            }
        }
    }
    for t in 0..tr.len() {
        let ig = mul(&inv[t], &g[t]);
        for o in tr.of(t) {
            let (q, h) = (&obs[o], at.of[tr.photo[o] as usize]);
            for i in 0..NL {
                rhs[6 * n + NL * h + i] -= q.w * (q.lens[0][i] * q.e[0] + q.lens[1][i] * q.e[1]);
                for j in 0..=i {
                    border[(NL * h + i) * m + 6 * n + NL * h + j] += q.w * (q.lens[0][i] * q.lens[0][j] + q.lens[1][i] * q.lens[1][j]);
                }
            }
        }
        let sums: Vec<[V3; NL]> = (0..g_n).map(|h| lens_sum(t, h)).collect();
        for h in 0..g_n {
            for i in 0..NL {
                let y = mul(&inv[t], &sums[h][i]);
                rhs[6 * n + NL * h + i] += dot(&sums[h][i], &ig);
                for (l, u) in sums.iter().enumerate().take(h + 1) {
                    for j in 0..if l == h { i + 1 } else { NL } {
                        border[(NL * h + i) * m + 6 * n + NL * l + j] -= dot(&y, &u[j]);
                    }
                }
            }
        }
    }
    Round { obs, w, inv, g, s, rhs, cost }
}

/// From here on the card is quicker. Measured on an M1 with 10 rounds: 60 photos take the
/// processor 0.16 s and the chip 0.49, 120 photos 0.7 and 0.6, 480 photos 6.0 and 1.8.
pub const MANY: usize = 120;

/// → the new cameras and points, and how far off they are in pixels. On the graphics card
/// where there is one and the photos are many.
pub fn adjust(gpu: Option<&Gpu>, tr: &Tracks, at: &Cameras, x: &[V3], how: &How) -> (Cameras, Vec<V3>, f64) {
    if let Some(Ok(a)) = gpu.filter(|g| g.alive() && at.r.len() >= MANY).map(|g| crate::gpu::fit::adjust(g, tr, at, x, how)) {
        return a;
    }
    by_cores(tr, at, x, how)
}
fn by_cores(tr: &Tracks, at: &Cameras, x: &[V3], how: &How) -> (Cameras, Vec<V3>, f64) {
    let (n, g_n) = (at.r.len(), at.lens.len());
    let m = 6 * n + NL * g_n;
    let s2 = how.scale * how.scale;
    let mut by_photo: Vec<Vec<(u32, u32)>> = vec![vec![]; n];
    for t in 0..tr.len() {
        for o in tr.of(t) {
            by_photo[tr.photo[o] as usize].push((t as u32, o as u32));
        }
    }
    // What moves: photos that see something, and the lenses these have.
    let mut free: Vec<usize> = (0..n).filter(|i| !by_photo[*i].is_empty()).flat_map(|i| (if how.turns_fixed { 3 } else { 0 }..6).map(move |k| 6 * i + k)).collect();
    for l in 0..g_n {
        if (0..n).any(|i| at.of[i] == l && !by_photo[i].is_empty()) {
            free.extend((0..NL).filter(|k| how.lens[*k]).map(|k| 6 * n + NL * l + k));
        }
    }
    let f = free.len();
    let mut damp = how.damp;
    let mut best = build(tr, &by_photo, at, x, damp, s2);
    let mut now = (at.clone(), x.to_vec());
    for _ in 0..how.rounds {
        // Each unknown in its own measure, so that pixels and angles go together.
        let weight = |i: usize| {
            let (mut d, k) = (0.0, free[i]);
            if k >= 6 * n {
                let (h, j) = ((k - 6 * n) / NL, (k - 6 * n) % NL);
                for (q, p) in best.obs.iter().zip(&tr.photo) {
                    if now.0.of[*p as usize] == h {
                        d += q.w * (q.lens[0][j].powi(2) + q.lens[1][j].powi(2));
                    }
                }
            } else {
                for (_, o) in &by_photo[k / 6] {
                    let q = &best.obs[*o as usize];
                    d += q.w * (q.cam[0][k % 6].powi(2) + q.cam[1][k % 6].powi(2));
                }
            }
            d
        };
        let d: Vec<f64> = (0..f).into_par_iter().map(weight).collect();
        let mean = d.iter().sum::<f64>() / f.max(1) as f64;
        let d: Vec<f64> = d.iter().map(|v| 1.0 / (v + 1e-8 * mean + 1e-20).sqrt()).collect();
        let mut a = vec![0.0; f * f];
        a.par_chunks_mut(f.max(1)).enumerate().for_each(|(i, row)| {
            let from = &best.s[free[i] * m..free[i] * m + m];
            (0..=i).for_each(|j| row[j] = from[free[j]] * d[i] * d[j]);
            row[i] += damp + 1e-6;
        });
        let mut b: Vec<f64> = (0..f).map(|i| best.rhs[free[i]] * d[i]).collect();
        let mut next = None;
        if dense::factor(&mut a, f) {
            dense::back(&a, f, &mut b, 1);
            let mut dx = vec![0.0; m];
            (0..f).for_each(|i| dx[free[i]] = b[i] * d[i]);
            let old = &now.0;
            let cams = Cameras {
                r: (0..n).map(|i| upright(&matmul(&rodrigues(&[dx[6 * i], dx[6 * i + 1], dx[6 * i + 2]]), &old.r[i]))).collect(),
                c: (0..n).map(|i| add(&old.c[i], &[dx[6 * i + 3], dx[6 * i + 4], dx[6 * i + 5]])).collect(),
                lens: (0..g_n).map(|l| std::array::from_fn(|k| { let (v, d) = (old.lens[l][k], dx[6 * n + NL * l + k]); if k == 0 { v * d.clamp(-1.0, 1.0).exp() } else { v + d } })).collect(),
                of: old.of.clone(),
                size: old.size.clone(),
                mid: old.mid.clone(),
            };
            let pts: Vec<V3> = (0..tr.len())
                .into_par_iter()
                .with_min_len(256)
                .map(|t| {
                    let mut g = best.g[t];
                    for o in tr.of(t) {
                        let p = tr.photo[o] as usize;
                        let (wc, wl) = &best.w[o];
                        (0..6).for_each(|i| g = add(&g, &scale(&wc[i], dx[6 * p + i])));
                        (0..NL).for_each(|i| g = add(&g, &scale(&wl[i], dx[6 * n + NL * old.of[p] + i])));
                    }
                    sub(&now.1[t], &mul(&best.inv[t], &g))
                })
                .collect();
            let r = build(tr, &by_photo, &cams, &pts, (damp / 5.0).max(1e-8), s2);
            next = (r.cost < best.cost).then_some((r, cams, pts));
        }
        match next {
            Some((r, cams, pts)) => {
                let done = best.cost - r.cost < how.tolerance * best.cost;
                (best, now) = (r, (cams, pts));
                damp = (damp / 5.0).max(1e-8);
                if done {
                    break;
                }
            }
            None => {
                damp = (damp * 10.0).min(1e3);
                if damp >= 1e3 {
                    break;
                }
            }
        }
    }
    let off = (best.cost / tr.photo.len().max(1) as f64).sqrt();
    (now.0, now.1, off)
}

/// How far off the points are on average in the photos, in pixels.
pub fn off(tr: &Tracks, at: &Cameras, x: &[V3]) -> f64 {
    let all: Vec<f64> = (0..tr.len()).into_par_iter().with_min_len(256).flat_map_iter(|t| tr.of(t).map(move |o| (t, o))).map(|(t, o)| at.see(tr.photo[o] as usize, &tr.xy[o], &x[t], 1.0)).filter(|q| q.ok).map(|q| q.e[0] * q.e[0] + q.e[1] * q.e[1]).collect();
    (all.iter().sum::<f64>() / all.len().max(1) as f64).sqrt()
}

/// Points from the lines of sight, wrong ones outvoted, then polished.
pub fn triangulate(tr: &Tracks, at: &Cameras, gate: f64) -> Vec<V3> {
    let s2 = gate * gate;
    (0..tr.len())
        .into_par_iter()
        .with_min_len(64)
        .map(|t| {
            let rays: Vec<(V3, V3, f64)> = tr
                .of(t)
                .map(|o| {
                    let p = tr.photo[o] as usize;
                    let [f, k, ..] = at.lens[at.of[p]];
                    let f = f * at.size[p];
                    let (u, v) = ((tr.xy[o][0] - at.mid[p][0]) / f, (tr.xy[o][1] - at.mid[p][1]) / f);
                    let s = 1.0 / (1.0 + k * (u * u + v * v));
                    (at.c[p], unit(&tmul(&at.r[p], &[u * s, v * s, 1.0])), f)
                })
                .collect();
            let mut x = [0.0; 3];
            for it in 0..4 {
                let (mut v, mut g) = ([[0.0; 3]; 3], [0.0; 3]);
                for (c, d, f) in &rays {
                    let mut w = 1.0;
                    if it > 0 {
                        let e = sub(&x, c);
                        let z = dot(&e, d);
                        let p = sub(&e, &scale(d, z));
                        let far = dot(&e, &e).max(1e-12);
                        w = 1.0 / (far * (1.0 + dot(&p, &p) / far * f * f / (16.0 * s2)));
                        if z < 0.0 {
                            w *= 0.01;
                        }
                    }
                    let a: M3 = std::array::from_fn(|i| std::array::from_fn(|j| w * ((i == j) as u8 as f64 - d[i] * d[j])));
                    g = add(&g, &mul(&a, c));
                    (0..3).for_each(|i| v[i] = add(&v[i], &a[i]));
                }
                let tr_ = (v[0][0] + v[1][1] + v[2][2]) * 1e-7;
                (0..3).for_each(|i| v[i][i] += tr_);
                x = mul(&inverse(&v), &g);
            }
            let (mut damp, mut last, mut best) = (1e-3, f64::INFINITY, x);
            for it in 0..6 {
                let (mut v, mut g, mut cost) = ([[0.0; 3]; 3], [0.0; 3], 0.0);
                for o in tr.of(t) {
                    let q = at.see(tr.photo[o] as usize, &tr.xy[o], &x, s2);
                    cost += q.rho;
                    for i in 0..3 {
                        for j in 0..3 {
                            v[i][j] += q.w * (q.pt[0][i] * q.pt[0][j] + q.pt[1][i] * q.pt[1][j]);
                        }
                        g[i] += q.w * (q.pt[0][i] * q.e[0] + q.pt[1][i] * q.e[1]);
                    }
                }
                if cost < last {
                    (last, best) = (cost, x);
                    damp *= 0.3;
                } else {
                    damp = damp * 10.0 + 1e-3;
                }
                if it == 5 {
                    break;
                }
                (0..3).for_each(|i| v[i][i] += v[i][i] * damp + 1e-9);
                x = sub(&x, &mul(&inverse(&v), &g));
            }
            if best.iter().all(|v| v.is_finite()) { best } else { [0.0; 3] }
        })
        .collect()
}

/// Which observations lie within `gate` pixels, and for each list the widest angle
/// between two lines of sight that do, in degrees.
pub fn check(tr: &Tracks, at: &Cameras, x: &[V3], gate: f64) -> (Vec<bool>, Vec<f64>) {
    let all: Vec<(Vec<bool>, f64)> = (0..tr.len())
        .into_par_iter()
        .with_min_len(64)
        .map(|t| {
            let keep: Vec<bool> = tr.of(t).map(|o| { let q = at.see(tr.photo[o] as usize, &tr.xy[o], &x[t], 1.0); q.ok && q.e[0].hypot(q.e[1]) < gate }).collect();
            let dir: Vec<V3> = tr.of(t).zip(&keep).filter(|k| *k.1).map(|(o, _)| unit(&sub(&x[t], &at.c[tr.photo[o] as usize]))).collect();
            let least = (0..dir.len()).flat_map(|i| (0..i).map(move |j| (i, j))).map(|(i, j)| dot(&dir[i], &dir[j])).fold(1.0, f64::min);
            (keep, least.clamp(-1.0, 1.0).acos().to_degrees())
        })
        .collect();
    let wide = all.iter().map(|a| a.1).collect();
    (all.into_iter().flat_map(|a| a.0).collect(), wide)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 14 photos around 400 points, two lenses, a few wrong observations, and a start that
    /// is off. Both solvers find the same way back.
    #[test]
    fn the_card_fits_as_the_processor_does() {
        let mut g = Rng(8);
        let n = 14;
        let lens = [[0.9, -0.05, 0.004, -0.003, 0.01, 0.0], [1.2, 0.03, -0.002, 0.002, 0.0, 0.0]];
        let mut off = |s: f64| (g.next() - 0.5) * s;
        let x: Vec<V3> = (0..400).map(|_| [off(1.4), off(1.4), off(1.4)]).collect();
        let truth = Cameras {
            r: (0..n).map(|i| rodrigues(&[0.1 * (i % 3) as f64, 0.45 * i as f64, 0.05])).collect(),
            c: vec![],
            lens: lens.to_vec(),
            of: (0..n).map(|i| i % 2).collect(),
            size: (0..n).map(|i| if i % 4 < 2 { 1600.0 } else { 1200.0 }).collect(),
            mid: (0..n).map(|i| if i % 4 < 2 { [800.0, 600.0] } else { [600.0, 450.0] }).collect(),
        };
        let truth = Cameras { c: truth.r.iter().map(|r| scale(&r[2], -3.0)).collect(), ..truth };
        let mut tr = Tracks { start: vec![0], ..Default::default() };
        for (t, x) in x.iter().enumerate() {
            for p in (0..n).filter(|p| (p * 7 + t) % 3 != 0) {
                let q = truth.see(p, &[0.0; 2], x, 1.0);
                let wrong = if (t + p) % 41 == 0 { 60.0 } else { 0.4 };
                tr.photo.push(p as u32);
                tr.feature.push(t as u32);
                tr.xy.push([q.e[0] + off(wrong), q.e[1] + off(wrong)]);
            }
            tr.start.push(tr.photo.len());
        }
        let mut at = truth.clone();
        (0..n).for_each(|i| (at.r[i], at.c[i]) = (matmul(&rodrigues(&[off(0.02), off(0.02), off(0.02)]), &at.r[i]), add(&at.c[i], &[off(0.05), off(0.05), off(0.05)])));
        at.lens.iter_mut().for_each(|l| *l = [l[0] * 1.03, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let start: Vec<V3> = x.iter().map(|x| add(x, &[off(0.03), off(0.03), off(0.03)])).collect();
        for (turns_fixed, free) in [(false, [true, true, true, true, true, false]), (true, PLAIN)] {
            let how = How { rounds: 25, scale: 2.0, tolerance: 1e-5, damp: 1e-4, turns_fixed, lens: free };
            let (a, ax, ao) = by_cores(&tr, &at, &start, &how);
            assert!(if turns_fixed { ao > 1.0 } else { off_by(&a, &truth) < 2e-3 && ao < 1.0 }, "{ao} {}", off_by(&a, &truth));
            // Windows' software card takes minutes over this shader, which runs through Metal alone.
            let Some(g) = Gpu::open(true).filter(|g| !(cfg!(windows) && g.card().software)) else { return };
            let (b, bx, bo) = crate::gpu::fit::adjust(&g, &tr, &at, &start, &how).unwrap();
            assert!((ao - bo).abs() < 2e-3 * ao, "{ao} {bo}");
            assert!(off_by(&a, &b) < 1e-3, "{}", off_by(&a, &b));
            if turns_fixed {
                assert!(a.r.iter().flatten().flatten().zip(b.r.iter().flatten().flatten()).all(|(a, b)| (a - b).abs() < 1e-5));
            }
            assert_eq!((ax.len(), b.lens[0][5]), (bx.len(), 0.0));
        }
    }
    /// Not a test: says from how many photos on the card is quicker.
    /// cargo test --release -p roundabout-engine --lib -- --ignored --nocapture how_long
    #[test]
    #[ignore]
    fn how_long_the_fit_takes() {
        let card = Gpu::open(true);
        for n in [60usize, 120, 240, 480] {
            let mut g = Rng(8);
            let mut off = |s: f64| (g.next() - 0.5) * s;
            let truth = Cameras {
                r: (0..n).map(|i| rodrigues(&[0.2 * (i % 5) as f64, std::f64::consts::TAU * i as f64 / n as f64, 0.05])).collect(),
                c: vec![],
                lens: vec![[1.1, 0.0, 0.0, 0.0, 0.0, 0.0]],
                of: vec![0; n],
                size: vec![1600.0; n],
                mid: vec![[800.0, 600.0]; n],
            };
            let truth = Cameras { c: truth.r.iter().map(|r| scale(&r[2], -3.0)).collect(), ..truth };
            let x: Vec<V3> = (0..n * 40).map(|_| [off(1.4), off(1.4), off(1.4)]).collect();
            let mut tr = Tracks { start: vec![0], ..Default::default() };
            for (t, x) in x.iter().enumerate() {
                for k in 0..8 {
                    let p = (t * 13 + k * (1 + t % 7)) % n;
                    let q = truth.see(p, &[0.0; 2], x, 1.0);
                    tr.photo.push(p as u32);
                    tr.feature.push(t as u32);
                    tr.xy.push([q.e[0] + off(0.4), q.e[1] + off(0.4)]);
                }
                tr.start.push(tr.photo.len());
            }
            let mut at = truth.clone();
            (0..n).for_each(|i| at.c[i] = add(&at.c[i], &[off(0.05), off(0.05), off(0.05)]));
            let how = How { rounds: 10, scale: 2.0, tolerance: 0.0, damp: 1e-4, turns_fixed: false, lens: PLAIN };
            for _ in 0..2 {
                let t = std::time::Instant::now();
                let (_, _, a) = by_cores(&tr, &at, &x, &how);
                let cores = t.elapsed().as_secs_f64();
                let t = std::time::Instant::now();
                let b = card.as_ref().and_then(|g| crate::gpu::fit::adjust(g, &tr, &at, &x, &how).ok());
                println!("check: fit of {n} photos: processor {cores:.2} s, {a:.3} px; card {:.2} s, {:?} px", t.elapsed().as_secs_f64(), b.map(|b| b.2));
            }
        }
    }
    /// The largest difference between how photos stand to each other, and between lenses.
    fn off_by(a: &Cameras, b: &Cameras) -> f64 {
        let size = |c: &Cameras| norm(&sub(&c.c[0], &c.c[7]));
        let mut most: f64 = (0..a.lens.len()).map(|l| (a.lens[l][0] / b.lens[l][0] - 1.0).abs()).fold(0.0, f64::max);
        for i in 0..a.r.len() {
            for j in 0..i {
                let (p, q) = (matmul(&a.r[i], &transpose(&a.r[j])), matmul(&b.r[i], &transpose(&b.r[j])));
                let (u, v) = (mul(&a.r[i], &scale(&sub(&a.c[j], &a.c[i]), 1.0 / size(a))), mul(&b.r[i], &scale(&sub(&b.c[j], &b.c[i]), 1.0 / size(b))));
                most = most.max((0..3).map(|k| norm(&sub(&p[k], &q[k]))).fold(0.0, f64::max)).max(norm(&sub(&u, &v)));
            }
        }
        most
    }
}
