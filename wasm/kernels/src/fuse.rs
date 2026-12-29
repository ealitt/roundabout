//! Depth pictures from a LiDAR phone, merged into one volume (a truncated signed distance
//! field): each cell keeps the average distance to the nearest surface along the views that
//! saw it, so the noise of single pictures cancels out and what only one saw by mistake is
//! carved away by the others.
//!
//! The volume is three arrays, one entry per cell, x fastest: distance (i16, ±1 = the
//! truncation distance), weight (u16) and color (red, green, blue, color weight).

use core::arch::wasm32::*;

const ONE: f32 = 32000.0;
/// Weight of one sure measurement at one meter.
const SURE: f32 = 256.0;
const COLOR_MOST: u32 = 24;

#[repr(C)]
pub struct View {
    /// Grid: cells per side, cell size, position of cell (0, 0, 0).
    n: [f32; 3],
    cell: f32,
    origin: [f32; 3],
    band: f32,
    /// Depth picture: focal lengths and center in its own pixels.
    k: [f32; 4],
    /// World to camera, x right, y down, z forward.
    r: [f32; 9],
    t: [f32; 3],
    farthest: f32,
}

/// How far each depth pixel can be trusted: the sensor's own confidence, less with distance,
/// and nothing on the edges of things, where one pixel holds a mix of near and far.
unsafe fn trust(depth: &[u16], conf: *const u8, w: usize, h: usize, farthest: f32, out: &mut [f32]) {
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let d = depth[i] as f32 * 0.001;
            let sure = if conf.is_null() { 1.0 } else { [0.0, 0.2, 1.0][(*conf.add(i)).min(2) as usize] };
            out[i] = 0.0;
            if d <= 0.05 || d > farthest || sure == 0.0 || x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                continue;
            }
            let (l, r, u, b) = (depth[i - 1] as f32, depth[i + 1] as f32, depth[i - w] as f32, depth[i + w] as f32);
            let step = (l.max(r).max(u).max(b) - l.min(r).min(u).min(b)) * 0.001;
            if step > 0.08 * d {
                continue;
            }
            out[i] = SURE * sure / (d * d).max(0.25);
        }
    }
}

/// Adds one depth picture. `conf` and `rgba` may be null; `scratch` holds w·h floats.
#[no_mangle]
pub unsafe extern "C" fn fuse_add(
    dist: *mut i16, weight: *mut u16, color: *mut u8, view: *const View,
    depth: *const u16, conf: *const u8, w: usize, h: usize,
    rgba: *const u8, cw: usize, ch: usize, scratch: *mut f32,
) {
    let v = &*view;
    let depth = core::slice::from_raw_parts(depth, w * h);
    let sure = core::slice::from_raw_parts_mut(scratch, w * h);
    trust(depth, conf, w, h, v.farthest, sure);
    let [nx, ny, nz] = v.n.map(|n| n as usize);
    let [fx, fy, cx, cy] = v.k;
    let r = &v.r;
    let (wf, hf) = (w as f32 - 1.0, h as f32 - 1.0);
    let (su, sv) = (cw as f32 / w as f32, ch as f32 / h as f32);
    // One cell further along x moves the point this much in the camera's frame.
    let d = [r[0] * v.cell, r[3] * v.cell, r[6] * v.cell];
    for z in 0..nz {
        let pz = v.origin[2] + z as f32 * v.cell;
        for y in 0..ny {
            let py = v.origin[1] + y as f32 * v.cell;
            let px = v.origin[0];
            let a = [
                r[0] * px + r[1] * py + r[2] * pz + v.t[0],
                r[3] * px + r[4] * py + r[5] * pz + v.t[1],
                r[6] * px + r[7] * py + r[8] * pz + v.t[2],
            ];
            // The part of this row that the picture shows: five planes, each linear in x.
            let (mut lo, mut hi) = (0.0f32, nx as f32 - 1.0);
            let mut clip = |at: f32, by: f32| {
                // at + by·i ≥ 0
                if by > 1e-12 {
                    lo = lo.max(-at / by)
                } else if by < -1e-12 {
                    hi = hi.min(-at / by)
                } else if at < 0.0 {
                    hi = -1.0
                }
            };
            clip(a[2] - 0.05, d[2]);
            clip(fx * a[0] + cx * a[2], fx * d[0] + cx * d[2]);
            clip((wf - cx) * a[2] - fx * a[0], (wf - cx) * d[2] - fx * d[0]);
            clip(fy * a[1] + cy * a[2], fy * d[1] + cy * d[2]);
            clip((hf - cy) * a[2] - fy * a[1], (hf - cy) * d[2] - fy * d[1]);
            if hi < lo {
                continue;
            }
            let row = (z * ny + y) * nx;
            let end = hi.floor() as usize + 1;
            let mut x0 = lo.ceil() as usize;
            while x0 < end {
                // Four cells at a time: the pixel each one falls on and its distance ahead.
                let i = f32x4_add(f32x4_splat(x0 as f32), f32x4(0.0, 1.0, 2.0, 3.0));
                let along = |k: usize| f32x4_add(f32x4_splat(a[k]), f32x4_mul(f32x4_splat(d[k]), i));
                let zs = along(2);
                let inv = f32x4_div(f32x4_splat(1.0), zs);
                let us = f32x4_add(f32x4_mul(f32x4_mul(f32x4_splat(fx), along(0)), inv), f32x4_splat(cx));
                let qs = f32x4_add(f32x4_mul(f32x4_mul(f32x4_splat(fy), along(1)), inv), f32x4_splat(cy));
                let half = f32x4_splat(0.5);
                let ui = i32x4_trunc_sat_f32x4(f32x4_add(us, half));
                let qi = i32x4_trunc_sat_f32x4(f32x4_add(qs, half));
                let last = i32x4_splat((w * h) as i32 - 1);
                let ats = i32x4_max(i32x4_splat(0), i32x4_min(last, i32x4_add(i32x4_mul(qi, i32x4_splat(w as i32)), ui)));
                let mut at = [0i32; 4];
                let mut zc = [0f32; 4];
                v128_store(at.as_mut_ptr() as *mut v128, ats);
                v128_store(zc.as_mut_ptr() as *mut v128, zs);
                let mut uq: Option<([f32; 4], [f32; 4])> = None;
                for j in 0..4.min(end - x0) {
                    let add = *sure.get_unchecked(at[j] as usize);
                    let near = 0.001 * *depth.get_unchecked(at[j] as usize) as f32 - zc[j];
                    if add == 0.0 || near < -1.5 * v.band {
                        continue; // not measured, or hidden behind the surface: nothing known
                    }
                    let c = row + x0 + j;
                    let old_w = *weight.add(c) as f32;
                    let old = *dist.add(c) as f32;
                    let all = (old_w + add).min(60000.0);
                    if near > 1.5 * v.band {
                        // Empty space in front of the surface.
                        *weight.add(c) = all as u16;
                        if old < ONE || old_w == 0.0 {
                            *dist.add(c) = mix(old, old_w, ONE, add);
                        }
                        continue;
                    }
                    let (u, q) = {
                        let (us, qs) = uq.get_or_insert_with(|| {
                            let mut b = ([0f32; 4], [0f32; 4]);
                            v128_store(b.0.as_mut_ptr() as *mut v128, us);
                            v128_store(b.1.as_mut_ptr() as *mut v128, qs);
                            b
                        });
                        (us[j].max(0.0), qs[j].max(0.0))
                    };
                    // Between the pixels, so flat things don't come out in steps.
                    let (u0, q0) = ((u as usize).min(w - 2), (q as usize).min(h - 2));
                    let (fu, fq) = (u - u0 as f32, q - q0 as f32);
                    let b = q0 * w + u0;
                    let px = |j: usize| *depth.get_unchecked(j) as f32;
                    let seen = 0.001 * ((px(b) * (1.0 - fu) + px(b + 1) * fu) * (1.0 - fq) + (px(b + w) * (1.0 - fu) + px(b + w + 1) * fu) * fq);
                    let gap = seen - zc[j];
                    if gap < -v.band {
                        continue;
                    }
                    *dist.add(c) = mix(old, old_w, (gap / v.band).min(1.0) * ONE, add);
                    *weight.add(c) = all as u16;
                    if !rgba.is_null() && gap.abs() < v.band * 0.6 {
                        let p = rgba.add((((q + 0.5) * sv) as usize).min(ch - 1) * cw * 4 + (((u + 0.5) * su) as usize).min(cw - 1) * 4);
                        let to = color.add(c * 4);
                        let n = *to.add(3) as u32;
                        for k in 0..3 {
                            *to.add(k) = ((*to.add(k) as u32 * n + *p.add(k) as u32 + (n + 1) / 2) / (n + 1)) as u8;
                        }
                        *to.add(3) = (n + 1).min(COLOR_MOST) as u8;
                    }
                }
                x0 += 4;
            }
        }
    }
}

/// The average of what is known and what is new, by weight. Rounded by hand: WebAssembly has
/// no instruction for it.
#[inline(always)]
fn mix(old: f32, old_w: f32, new: f32, add: f32) -> i16 {
    (((old * old_w + new * add) / (old_w + add) + 32768.5) as i32 - 32768) as i16
}

/// Where the distance crosses zero: a point on every such cell edge, with the direction the
/// surface faces and its color. Writes at most `cap` and returns how many there are.
#[no_mangle]
pub unsafe extern "C" fn fuse_points(
    dist: *const i16, weight: *const u16, color: *const u8, view: *const View, least: u32,
    pos: *mut f32, nrm: *mut f32, col: *mut u8, cap: usize,
) -> usize {
    let v = &*view;
    let n = v.n.map(|n| n as usize);
    let step = [1, n[0], n[0] * n[1]];
    let known = |c: usize| *weight.add(c) as u32 >= least;
    let slope = |c: usize, p: [usize; 3]| -> [f32; 3] {
        core::array::from_fn(|a| {
            let here = *dist.add(c) as f32;
            let next = p[a] + 1 < n[a] && known(c + step[a]);
            let prev = p[a] > 0 && known(c - step[a]);
            match (prev, next) {
                (true, true) => (*dist.add(c + step[a]) as f32 - *dist.add(c - step[a]) as f32) * 0.5,
                (false, true) => *dist.add(c + step[a]) as f32 - here,
                (true, false) => here - *dist.add(c - step[a]) as f32,
                _ => 0.0,
            }
        })
    };
    let mut count = 0;
    for z in 0..n[2] {
        for y in 0..n[1] {
            for x in 0..n[0] {
                let c = z * step[2] + y * step[1] + x;
                if !known(c) {
                    continue;
                }
                let p = [x, y, z];
                let d0 = *dist.add(c) as f32;
                if d0.abs() >= ONE * 0.98 {
                    continue;
                }
                for a in 0..3 {
                    if p[a] + 1 >= n[a] || !known(c + step[a]) {
                        continue;
                    }
                    let e = c + step[a];
                    let d1 = *dist.add(e) as f32;
                    if (d0 > 0.0) == (d1 > 0.0) || d1.abs() >= ONE * 0.98 {
                        continue;
                    }
                    let f = d0 / (d0 - d1);
                    let mut q = p;
                    q[a] += 1;
                    let (g0, g1) = (slope(c, p), slope(e, q));
                    let g: [f32; 3] = core::array::from_fn(|k| g0[k] * (1.0 - f) + g1[k] * f);
                    let len = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
                    if len < 1.0 {
                        continue;
                    }
                    if count < cap {
                        for k in 0..3 {
                            *pos.add(count * 3 + k) = v.origin[k] + (p[k] as f32 + if k == a { f } else { 0.0 }) * v.cell;
                            *nrm.add(count * 3 + k) = g[k] / len;
                        }
                        // The colored end of the edge, or the nearer one when both are.
                        let (c0, c1) = (color.add(c * 4), color.add(e * 4));
                        let from = if *c1.add(3) == 0 || (*c0.add(3) > 0 && f < 0.5) { c0 } else { c1 };
                        for k in 0..3 {
                            *col.add(count * 3 + k) = if *from.add(3) == 0 { 180 } else { *from.add(k) };
                        }
                    }
                    count += 1;
                }
            }
        }
    }
    count
}
