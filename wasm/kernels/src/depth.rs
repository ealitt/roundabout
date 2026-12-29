//! PatchMatch multi-view depth for one photo, four window samples at a time.
//!
//! The same method as WebSfM's `compute_depth_map` (slanted planes, red-black sweeps,
//! bilateral-weighted ZNCC, mean of the best K views), laid out for speed:
//!  - a plane is kept as m with 1/Z = m·ray, so a neighbor's plane needs no conversion
//!    and the warp into a photo is one 3×3 matrix, stepped across the window;
//!  - everything about the reference window (weights, centered values, variance) is worked
//!    out once per pixel, not once per plane and photo;
//!  - 32-bit floats and 128-bit SIMD instead of 64-bit scalars.

use core::arch::wasm32::*;

/// Values in `params` ahead of the sources.
const HEAD: usize = 9;
const MAX_SOURCES: usize = 16;
const MAX_SAMPLES: usize = 124; // 11 × 11, rounded up to whole groups of four
const INVALID: f32 = 1e9;
const VAR_FLOOR: f32 = 1e-4;
const TAU: f32 = core::f32::consts::TAU;

type V3 = [f32; 3];
/// A pixel left out. As a plane it has no depth, so neighbors never take it.
const OUTSIDE: V3 = [0.0; 3];

struct Source<'a> {
    gray: &'a [u8],
    /// 1 where a sample whose top left texel is here would read a masked texel. Empty = none.
    bad: Vec<u8>,
    w: usize,
    a: [f32; 9], // K_s R K_r⁻¹
    b: V3,       // K_s t
    max_x: f32,
    max_y: f32,
}

/// The reference window around one pixel.
struct Window {
    groups: usize,
    w: [f32; MAX_SAMPLES],  // weights, summing to 1
    wr: [f32; MAX_SAMPLES], // weight × (value − weighted mean)
    var: f32,
    mid: f32,
}

struct Offsets {
    n: usize,
    groups: usize,
    dx: [f32; MAX_SAMPLES],
    dy: [f32; MAX_SAMPLES],
    spatial: [f32; MAX_SAMPLES],
}

struct Rng(u32);
impl Rng {
    #[inline(always)]
    fn new(seed: u32, i: usize, it: u32, parity: u32) -> Self {
        let mut h = (seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (i as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        h ^= ((it as u64) << 32 | parity as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
        h ^= h >> 29;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 32;
        Rng(h as u32 | 1)
    }
    #[inline(always)]
    fn f(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x >> 8) as f32 * (1.0 / 16_777_216.0)
    }
}

#[inline(always)]
fn dot(a: &V3, b: &V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline(always)]
fn unit(a: V3) -> V3 {
    let k = 1.0 / dot(&a, &a).max(1e-30).sqrt();
    [a[0] * k, a[1] * k, a[2] * k]
}
#[inline(always)]
fn cross(a: &V3, b: &V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// A random normal facing the camera, cosine-weighted about the viewing ray.
#[inline(always)]
fn random_normal(r: &mut Rng, ray: &V3) -> V3 {
    let rr = r.f().sqrt();
    let phi = r.f() * TAU;
    let z = (1.0 - rr * rr).max(0.0).sqrt();
    let helper = if ray[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let t1 = unit(cross(&helper, ray));
    let t2 = cross(ray, &t1);
    let (x, y) = (rr * phi.cos(), rr * phi.sin());
    [t1[0] * x + t2[0] * y - ray[0] * z, t1[1] * x + t2[1] * y - ray[1] * z, t1[2] * x + t2[2] * y - ray[2] * z]
}

#[inline(always)]
fn nudge_normal(r: &mut Rng, n: &V3, ray: &V3, scale: f32) -> V3 {
    let ex = (r.f() - 0.5) * scale;
    let ey = (r.f() - 0.5) * scale;
    let pull = r.f() * 0.3 * scale;
    let p = unit([n[0] + ex - pull * ray[0], n[1] + ey - pull * ray[1], n[2] - pull * ray[2]]);
    if dot(&p, ray) < -0.1 { p } else { *n }
}

/// The plane through `depth` on the pixel's ray (z = 1) with normal n, as m = n / (n·P).
#[inline(always)]
fn plane(n: &V3, ray1: &V3, depth: f32) -> Option<V3> {
    let d = dot(n, ray1) * depth;
    if d.abs() < 1e-9 {
        return None;
    }
    let k = 1.0 / d;
    Some([n[0] * k, n[1] * k, n[2] * k])
}

struct Scene<'a> {
    gray: &'a [u8],
    w: usize,
    h: usize,
    k: [f32; 4],
    srcs: Vec<Source<'a>>,
    best_k: usize,
    off: Offsets,
    color: [f32; 256],
}

impl Scene<'_> {
    #[inline(always)]
    fn window(&self, u: usize, v: usize, out: &mut Window) {
        let o = &self.off;
        let c = self.gray[v * self.w + u];
        let mut vals = [0f32; MAX_SAMPLES];
        let r = -(o.dy[0] as i32);
        let inside = u as i32 >= r && v as i32 >= r && u as i32 + r < self.w as i32 && v as i32 + r < self.h as i32;
        let base = (v * self.w + u) as i32;
        let mut sum = 0.0;
        for k in 0..o.n {
            let (dx, dy) = (o.dx[k] as i32, o.dy[k] as i32);
            if !inside {
                let (x, y) = (u as i32 + dx, v as i32 + dy);
                if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
                    out.w[k] = 0.0;
                    continue;
                }
            }
            // SAFETY: inside the picture, checked above.
            let g = unsafe { *self.gray.get_unchecked((base + dy * self.w as i32 + dx) as usize) };
            let w = o.spatial[k] * self.color[g.abs_diff(c) as usize];
            vals[k] = g as f32 - c as f32;
            out.w[k] = w;
            sum += w;
        }
        for k in o.n..o.groups * 4 {
            out.w[k] = 0.0;
        }
        let inv = 1.0 / sum;
        let mut mean = 0.0;
        for k in 0..o.n {
            out.w[k] *= inv;
            mean += out.w[k] * vals[k];
        }
        let mut var = 0.0;
        for k in 0..o.groups * 4 {
            let d = vals[k] - mean;
            out.wr[k] = out.w[k] * d;
            var += out.wr[k] * d;
        }
        out.var = var;
        out.mid = c as f32;
        out.groups = o.groups;
    }

    /// 1 − correlation of the window with one photo through the plane q (m in pixels).
    #[inline(always)]
    fn photo_cost(&self, s: &Source, win: &Window, u: f32, v: f32, q: &V3) -> f32 {
        let (a, b) = (&s.a, &s.b);
        let iz = q[0] * u + q[1] * v + q[2];
        let hx0 = a[0] * u + a[1] * v + a[2] + b[0] * iz;
        let hy0 = a[3] * u + a[4] * v + a[5] + b[1] * iz;
        let hz0 = a[6] * u + a[7] * v + a[8] + b[2] * iz;
        let (xx, xy) = (a[0] + b[0] * q[0], a[1] + b[0] * q[1]);
        let (yx, yy) = (a[3] + b[1] * q[0], a[4] + b[1] * q[1]);
        let (zx, zy) = (a[6] + b[2] * q[0], a[7] + b[2] * q[1]);
        // The window's corners bound it (a homography keeps convex shapes convex), so one
        // test replaces a range check per sample.
        let r = -self.off.dy[0];
        for (cx, cy) in [(-r, -r), (r, -r), (-r, r), (r, r)] {
            let z = hz0 + zx * cx + zy * cy;
            if z <= 1e-6 {
                return INVALID;
            }
            let (x, y) = (hx0 + xx * cx + xy * cy, hy0 + yx * cx + yy * cy);
            if x < 0.0 || y < 0.0 || x >= s.max_x * z || y >= s.max_y * z {
                return INVALID;
            }
        }
        // SAFETY: every sample lies inside the source, checked above; f32 rounding at the
        // border is covered by the clamp, and `gray` carries one spare row (see `depth_map`).
        unsafe {
            let (vx0, vy0, vz0) = (f32x4_splat(hx0), f32x4_splat(hy0), f32x4_splat(hz0));
            let (vxx, vxy) = (f32x4_splat(xx), f32x4_splat(xy));
            let (vyx, vyy) = (f32x4_splat(yx), f32x4_splat(yy));
            let (vzx, vzy) = (f32x4_splat(zx), f32x4_splat(zy));
            let one = f32x4_splat(1.0);
            let mid = f32x4_splat(win.mid);
            let (mxx, mxy) = (f32x4_splat(s.max_x), f32x4_splat(s.max_y));
            let zero = f32x4_splat(0.0);
            let stride = i32x4_splat(s.w as i32);
            let k128 = f32x4_splat(128.0);
            let inv128 = f32x4_splat(1.0 / 128.0);
            let c128 = i32x4_splat(128);
            let (mut sm, mut sq, mut cov) = (zero, zero, zero);
            let g = s.gray.as_ptr();
            for i in 0..win.groups {
                let dx = v128_load(self.off.dx.as_ptr().add(i * 4) as *const v128);
                let dy = v128_load(self.off.dy.as_ptr().add(i * 4) as *const v128);
                let z = f32x4_add(vz0, f32x4_add(f32x4_mul(vzx, dx), f32x4_mul(vzy, dy)));
                let iz = f32x4_div(one, z);
                let x = f32x4_mul(iz, f32x4_add(vx0, f32x4_add(f32x4_mul(vxx, dx), f32x4_mul(vxy, dy))));
                let y = f32x4_mul(iz, f32x4_add(vy0, f32x4_add(f32x4_mul(vyx, dx), f32x4_mul(vyy, dy))));
                let x = f32x4_pmin(mxx, f32x4_pmax(zero, x));
                let y = f32x4_pmin(mxy, f32x4_pmax(zero, y));
                let xi = i32x4_trunc_sat_f32x4(x);
                let yi = i32x4_trunc_sat_f32x4(y);
                let fx = i32x4_trunc_sat_f32x4(f32x4_mul(f32x4_sub(x, f32x4_convert_i32x4(xi)), k128));
                let fy = f32x4_sub(y, f32x4_convert_i32x4(yi));
                let at = i32x4_add(i32x4_mul(yi, stride), xi);
                let i0 = i32x4_extract_lane::<0>(at) as usize;
                let i1 = i32x4_extract_lane::<1>(at) as usize;
                let i2 = i32x4_extract_lane::<2>(at) as usize;
                let i3 = i32x4_extract_lane::<3>(at) as usize;
                if !s.bad.is_empty() && (s.bad[i0] | s.bad[i1] | s.bad[i2] | s.bad[i3]) != 0 {
                    return INVALID;
                }
                // Two neighbors per sample and row, as 16-bit pairs; the dot with (1−fx, fx).
                let px = |i: usize| g.add(i) as *const u16;
                let row = |o: usize| {
                    let v = v128_load16_splat(px(i0 + o));
                    let v = v128_load16_lane::<1>(v, px(i1 + o));
                    let v = v128_load16_lane::<2>(v, px(i2 + o));
                    v128_load16_lane::<3>(v, px(i3 + o))
                };
                let (top, low) = (row(0), row(s.w));
                let pair = v128_or(i32x4_shl(fx, 16), i32x4_sub(c128, fx));
                let t = f32x4_convert_i32x4(i32x4_dot_i16x8(u16x8_extend_low_u8x16(top), pair));
                let l = f32x4_convert_i32x4(i32x4_dot_i16x8(u16x8_extend_low_u8x16(low), pair));
                let val = f32x4_sub(f32x4_mul(inv128, f32x4_add(t, f32x4_mul(f32x4_sub(l, t), fy))), mid);
                let w = v128_load(win.w.as_ptr().add(i * 4) as *const v128);
                let wr = v128_load(win.wr.as_ptr().add(i * 4) as *const v128);
                let wv = f32x4_mul(w, val);
                sm = f32x4_add(sm, wv);
                sq = f32x4_add(sq, f32x4_mul(wv, val));
                cov = f32x4_add(cov, f32x4_mul(wr, val));
            }
            let sum = |v: v128| {
                f32x4_extract_lane::<0>(v) + f32x4_extract_lane::<1>(v) + f32x4_extract_lane::<2>(v) + f32x4_extract_lane::<3>(v)
            };
            let mean = sum(sm);
            let var = sum(sq) - mean * mean;
            if var < VAR_FLOOR {
                return 2.0;
            }
            1.0 - (sum(cov) / (win.var * var).sqrt()).clamp(-1.0, 1.0)
        }
    }

    /// The mean of the best K photos. A photo that sees nothing of the window sits out.
    /// Stops early, with a value of `beat` or more, once the plane can't score below it.
    #[inline(always)]
    fn cost(&self, win: &Window, u: usize, v: usize, m: &V3, beat: f32) -> f32 {
        if win.var < VAR_FLOOR {
            return 2.0;
        }
        let [fx, fy, cx, cy] = self.k;
        let q = [m[0] / fx, m[1] / fy, m[2] - m[0] * cx / fx - m[1] * cy / fy];
        let mut low = [f32::INFINITY; MAX_SOURCES];
        let mut kept = 0;
        let n = self.srcs.len();
        for (at, s) in self.srcs.iter().enumerate() {
            // Were every photo left a perfect match, the best K would still hold these.
            let left = n - at;
            if left < self.best_k && kept > 0 {
                let sure = kept.min(self.best_k - left);
                if low[..sure].iter().sum::<f32>() >= beat * (sure + left) as f32 {
                    return 2.0;
                }
            }
            let c = self.photo_cost(s, win, u as f32, v as f32, &q);
            if c >= INVALID {
                continue;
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
        if kept == 0 {
            return 2.0;
        }
        low[..kept].iter().sum::<f32>() / kept as f32
    }
}

/// Inputs, all copied into this memory by the caller:
///   gray      reference pixels, then every source's, each source followed by one spare row
///   mask      the sources' masks in the same layout as their pixels, or null
///   params    f32: K_r (fx fy cx cy), depth range (2), refinement start, σ spatial, σ color,
///             then per source w h fx fy cx cy, R (9), t (3)
///   seed_map  a starting depth per pixel (0 = none, below 0 = leave the pixel empty), or null
///   out       5 floats a pixel: the depth plane, the cost plane, then normals interleaved
/// Returns 1 when `out` was written.
#[no_mangle]
pub unsafe extern "C" fn depth_map(
    gray: *const u8, rw: usize, rh: usize, n_src: usize, mask: *const u8, params: *const f32,
    seed_map: *const f32, radius: i32, step: i32, iterations: u32, best_k: usize, seed: u32, out: *mut f32,
) -> u32 {
    let npix = rw * rh;
    let n_src = n_src.min(MAX_SOURCES);
    if npix == 0 || n_src == 0 {
        return 0;
    }
    let p = core::slice::from_raw_parts(params, HEAD + n_src * 18);
    let k = [p[0], p[1], p[2], p[3]];
    let dmin = p[4].max(1e-4);
    let dmax = p[5].max(dmin * 1.001);
    let (start, s_space, s_color) = (if p[6] > 0.0 { p[6] } else { 1.0 }, p[7], p[8]);
    let weigh = s_space > 0.0 && s_color > 0.0;

    let radius = radius.clamp(1, 5);
    let step = step.max(1);
    let first = -((radius / step) * step);
    let mut off = Offsets { n: 0, groups: 0, dx: [0.0; MAX_SAMPLES], dy: [0.0; MAX_SAMPLES], spatial: [0.0; MAX_SAMPLES] };
    let mut y = first;
    while y <= -first {
        let mut x = first;
        while x <= -first {
            off.dx[off.n] = x as f32;
            off.dy[off.n] = y as f32;
            off.spatial[off.n] = if weigh { (-((x * x + y * y) as f32) * 0.5 / (s_space * s_space)).exp() } else { 1.0 };
            off.n += 1;
            x += step;
        }
        y += step;
    }
    off.groups = off.n.div_ceil(4);
    let mut color = [1f32; 256];
    if weigh {
        for (i, c) in color.iter_mut().enumerate() {
            *c = (-((i * i) as f32) * 0.5 / (s_color * s_color)).exp();
        }
    }

    let mut srcs = Vec::with_capacity(n_src);
    let mut at = npix;
    for i in 0..n_src {
        let q = &p[HEAD + i * 18..HEAD + (i + 1) * 18];
        let (w, h) = (q[0] as usize, q[1] as usize);
        let len = w * (h + 1);
        let (fx, fy, cx, cy) = (q[2], q[3], q[4], q[5]);
        let (r, t) = (&q[6..15], &q[15..18]);
        // K_s R, then times K_r⁻¹.
        let kr = |row: usize, c: usize| match row {
            0 => fx * r[c] + cx * r[6 + c],
            1 => fy * r[3 + c] + cy * r[6 + c],
            _ => r[6 + c],
        };
        let mut a = [0f32; 9];
        for row in 0..3 {
            a[row * 3] = kr(row, 0) / k[0];
            a[row * 3 + 1] = kr(row, 1) / k[1];
            a[row * 3 + 2] = kr(row, 2) - kr(row, 0) * k[2] / k[0] - kr(row, 1) * k[3] / k[1];
        }
        let mut bad = Vec::new();
        if !mask.is_null() {
            let m = core::slice::from_raw_parts(mask.add(at - npix), len);
            if m[..w * h].iter().any(|&b| b != 0) {
                bad = vec![0u8; len];
                for y in 0..h {
                    for x in 0..w {
                        let (x1, y1) = ((x + 1).min(w - 1), (y + 1).min(h - 1));
                        bad[y * w + x] = m[y * w + x] | m[y * w + x1] | m[y1 * w + x] | m[y1 * w + x1];
                    }
                }
            }
        }
        srcs.push(Source {
            gray: core::slice::from_raw_parts(gray.add(at), len),
            bad,
            w,
            a,
            b: [fx * t[0] + cx * t[2], fy * t[1] + cy * t[2], t[2]],
            max_x: (w - 1) as f32 - 0.004,
            max_y: (h - 1) as f32,
        });
        at += len;
    }
    let sc = Scene {
        gray: core::slice::from_raw_parts(gray, npix),
        w: rw,
        h: rh,
        k,
        srcs,
        best_k: best_k.clamp(1, MAX_SOURCES),
        off,
        color,
    };

    let ray1 = |u: usize, v: usize| -> V3 { [(u as f32 - k[2]) / k[0], (v as f32 - k[3]) / k[1], 1.0] };
    let mut planes = vec![[0f32; 3]; npix];
    let mut costs = vec![2f32; npix];
    let mut win = Window { groups: 0, w: [0.0; MAX_SAMPLES], wr: [0.0; MAX_SAMPLES], var: 0.0, mid: 0.0 };

    for v in 0..rh {
        for u in 0..rw {
            let i = v * rw + u;
            let s = if seed_map.is_null() { 0.0 } else { *seed_map.add(i) };
            if s < 0.0 {
                planes[i] = OUTSIDE;
                continue;
            }
            let mut rng = Rng::new(seed, i, 0, 2);
            let d = if s > 0.0 { s.clamp(dmin, dmax) } else { dmin + rng.f() * (dmax - dmin) };
            let r1 = ray1(u, v);
            let ray = unit(r1);
            let mut m = plane(&random_normal(&mut rng, &ray), &r1, d);
            if m.is_none() {
                m = plane(&[-ray[0], -ray[1], -ray[2]], &r1, d);
            }
            let m = m.unwrap_or([0.0, 0.0, 1.0 / d]);
            planes[i] = m;
            sc.window(u, v, &mut win);
            costs[i] = sc.cost(&win, u, v, &m, f32::INFINITY);
        }
    }

    for it in 0..iterations.max(1) {
        let scale = start * 0.5f32.powi(it as i32);
        for parity in 0..2usize {
            for v in 0..rh {
                let mut u = (v + parity) & 1;
                while u < rw {
                    let i = v * rw + u;
                    if planes[i] == OUTSIDE {
                        u += 2;
                        continue;
                    }
                    sc.window(u, v, &mut win);
                    // Nothing to compare here: no plane can score better than another.
                    if win.var < VAR_FLOOR {
                        u += 2;
                        continue;
                    }
                    let mut rng = Rng::new(seed, i, it + 1, parity as u32);
                    let r1 = ray1(u, v);
                    let (mut m, mut c) = (planes[i], costs[i]);
                    let mut tried = [m; 5];
                    let mut n_tried = 1;
                    let near = [
                        (u > 0).then(|| i - 1),
                        (u + 1 < rw).then(|| i + 1),
                        (v > 0).then(|| i.wrapping_sub(rw)),
                        (v + 1 < rh).then(|| i + rw),
                    ];
                    for j in near.into_iter().flatten() {
                        let cand = planes[j];
                        let iz = dot(&cand, &r1);
                        if !(iz * dmax > 1.0 && iz * dmin < 1.0) || tried[..n_tried].contains(&cand) {
                            continue;
                        }
                        tried[n_tried] = cand;
                        n_tried += 1;
                        let cc = sc.cost(&win, u, v, &cand, c);
                        if cc < c {
                            c = cc;
                            m = cand;
                        }
                    }
                    let ray = unit(r1);
                    let mut d = (1.0 / dot(&m, &r1)).clamp(dmin, dmax);
                    let k = unit(m);
                    let mut n = [-k[0], -k[1], -k[2]];
                    let span = d.min(dmax - dmin) * 0.5 * scale;
                    // A fresh direction; then a nudged depth; then both nudged.
                    let n2 = random_normal(&mut rng, &ray);
                    let mut attempt = |nn: V3, dd: f32, n: &mut V3, d: &mut f32| {
                        if let Some(p) = plane(&nn, &r1, dd) {
                            let cc = sc.cost(&win, u, v, &p, c);
                            if cc < c {
                                c = cc;
                                m = p;
                                *n = nn;
                                *d = dd;
                            }
                        }
                    };
                    attempt(n2, d, &mut n, &mut d);
                    let d2 = (d + (rng.f() * 2.0 - 1.0) * span).clamp(dmin, dmax);
                    attempt(n, d2, &mut n, &mut d);
                    let d3 = (d + (rng.f() * 2.0 - 1.0) * span).clamp(dmin, dmax);
                    let n3 = nudge_normal(&mut rng, &n, &ray, scale);
                    attempt(n3, d3, &mut n, &mut d);
                    planes[i] = m;
                    costs[i] = c;
                    u += 2;
                }
            }
        }
    }

    let out = core::slice::from_raw_parts_mut(out, npix * 5);
    for i in 0..npix {
        let m = &planes[i];
        if *m == OUTSIDE {
            out[i] = 0.0;
            out[npix + i] = 2.0;
            out[npix * 2 + i * 3..npix * 2 + i * 3 + 3].copy_from_slice(&[0.0, 0.0, -1.0]);
            continue;
        }
        let k = unit(*m);
        out[i] = 1.0 / dot(m, &ray1(i % rw, i / rw));
        out[npix + i] = costs[i];
        for a in 0..3 {
            out[npix * 2 + i * 3 + a] = -k[a];
        }
    }
    1
}
