//! From one depth picture per photo to one cloud of points: only what several photos agree
//! on stays, and what they agree on becomes one point, not one per photo.
use crate::depth::{Map, Task};
use crate::job::Job;
use crate::math::*;
use crate::views::{Flat, Focus};
use rayon::prelude::*;
use std::sync::atomic::{AtomicU8, Ordering};

/// Points with their directions and colors, in one frame.
#[derive(Clone, Default)]
pub struct Cloud {
    pub pos: Vec<[f32; 3]>,
    pub nrm: Vec<[f32; 3]>,
    pub col: Vec<[u8; 3]>,
}
impl Cloud {
    pub fn len(&self) -> usize {
        self.pos.len()
    }
    pub fn is_empty(&self) -> bool {
        self.pos.is_empty()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Agree {
    /// How many other photos must see the same.
    pub least: usize,
    /// Use every n-th pixel across and down.
    pub thin: usize,
}

/// Sets depth to 0 for pixels just inside a jump in depth whose color is that of the far
/// side. A window near an outline sees mostly the object, so background beside it gets the
/// object's depth; it gives itself away by its color.
fn trim_halo(depth: &mut [f32], rgb: &[u8], w: usize, h: usize) {
    const REACH: usize = 5;
    const JUMP: f32 = 1.04;
    const APART: f32 = 45.0;
    const WAYS: [(isize, isize); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)];
    let off = |i: usize, j: usize| (0..3).map(|c| (rgb[i * 3 + c] as f32 - rgb[j * 3 + c] as f32).powi(2)).sum::<f32>().sqrt();
    let m = REACH + 2;
    if w < 2 * m || h < 2 * m {
        return;
    }
    let mut drop = vec![];
    for y in m..h - m {
        for x in m..w - m {
            let i = y * w + x;
            let d = depth[i];
            if d <= 0.0 {
                continue;
            }
            let mut votes = 0;
            for (dx, dy) in WAYS {
                let to = |k: isize| (i as isize + k * (dy * w as isize + dx)) as usize;
                let Some(k) = (1..=REACH as isize).find(|k| depth[to(*k)] > d * JUMP) else { continue };
                // The far side, a step past the jump, and the most different thing on this side.
                let far = to(k + 1);
                if depth[far] <= d * JUMP {
                    continue;
                }
                let apart = (1..=m as isize).map(|b| to(-b)).filter(|j| depth[*j] > 0.0 && (depth[*j] / d - 1.0).abs() < JUMP - 1.0).map(|j| off(j, far)).fold(0.0, f32::max);
                if apart <= APART {
                    continue;
                }
                votes += if (0..k).all(|s| off(to(s), far) < apart * 0.3) { 1 } else { -1 };
            }
            if votes > 0 {
                drop.push(i);
            }
        }
    }
    drop.into_iter().for_each(|i| depth[i] = 0.0);
}

/// Points around the focus, in a frame with the focus in the middle.
pub fn fuse(maps: &mut [Option<Map>], photos: &[Flat], tasks: &[Task], focus: &Focus, agree: Agree, job: &Job) -> anyhow::Result<Cloud> {
    let n = maps.len();
    maps.par_iter_mut().zip(photos).for_each(|(m, p)| {
        if let Some(m) = m {
            trim_halo(&mut m.depth, &p.rgb, p.w, p.h);
        }
    });
    // Who sees the same: the photos each was measured against, and the ones measured
    // against it.
    let mut near: Vec<Vec<usize>> = vec![vec![]; n];
    for t in tasks {
        for s in &t.sources {
            if maps[*s].is_some() {
                near[t.photo].push(*s);
                near[*s].push(t.photo);
            }
        }
    }
    for (i, l) in near.iter_mut().enumerate() {
        l.sort_unstable();
        l.dedup();
        l.sort_by(|a, b| norm(&sub(&photos[*a].center, &photos[i].center)).total_cmp(&norm(&sub(&photos[*b].center, &photos[i].center))));
        l.truncate(14);
    }
    let used: Vec<Vec<AtomicU8>> = maps.iter().map(|m| m.as_ref().map_or(vec![], |m| (0..m.depth.len()).map(|_| AtomicU8::new(0)).collect())).collect();
    // The photos closest to the object first: they show it finest.
    let mut order: Vec<usize> = (0..n).filter(|i| maps[*i].is_some()).collect();
    order.sort_by(|a, b| norm(&sub(&photos[*a].center, &focus.center)).total_cmp(&norm(&sub(&photos[*b].center, &focus.center))));
    let reach = (focus.radius * 1.15 * 1.75).powi(2);
    let mut out = Cloud::default();
    for (done, &i) in order.iter().enumerate() {
        job.check()?;
        job.progress("points", done as f64 / order.len() as f64, format!("{} points", out.len()));
        let (m, p) = (maps[i].as_ref().unwrap(), &photos[i]);
        let least = agree.least.min(near[i].len().max(1));
        let rt = transpose(&p.pose.r);
        // From this photo's frame into each neighbor's.
        let ways: Vec<(usize, M3, V3)> = near[i].iter().map(|s| (*s, photos[*s].pose.r, photos[*s].pose.t)).collect();
        let rows: Vec<Vec<([f32; 3], [f32; 3], [u8; 3])>> = (0..p.h)
            .into_par_iter()
            .step_by(agree.thin)
            .map(|y| {
                let mut row = vec![];
                for x in (0..p.w).step_by(agree.thin) {
                    let k = y * p.w + x;
                    let d = m.depth[k];
                    if d <= 0.0 || used[i][k].load(Ordering::Relaxed) != 0 {
                        continue;
                    }
                    let at = p.point(x as f32, y as f32, d);
                    let c = sub(&at, &focus.center);
                    if dot(&c, &c) > reach {
                        continue;
                    }
                    let dir = |m: &Map, k: usize, rt: &M3| mul(rt, &m.normal[k].map(|v| v as f64 / 127.0));
                    let own = dir(m, k, &rt);
                    let mut votes = 0;
                    let mut against = 0;
                    let (mut sum, mut nsum) = (at, own);
                    let mut tint = [0u32; 3];
                    let paint = |t: &mut [u32; 3], q: &Flat, k: usize| (0..3).for_each(|c| t[c] += q.rgb[k * 3 + c] as u32);
                    paint(&mut tint, p, k);
                    let mut hits = [(0usize, 0usize); 14];
                    for (s, r, t) in &ways {
                        let q = &photos[*s];
                        let c = add(&mul(r, &at), t);
                        if c[2] <= 0.0 {
                            continue;
                        }
                        let (u, v) = (q.f as f64 * c[0] / c[2] + q.cx as f64, q.f as f64 * c[1] / c[2] + q.cy as f64);
                        let (ui, vi) = (u.round(), v.round());
                        if ui < 0.0 || vi < 0.0 || ui >= q.w as f64 || vi >= q.h as f64 {
                            continue;
                        }
                        let kk = vi as usize * q.w + ui as usize;
                        let other = maps[*s].as_ref().unwrap();
                        let dd = other.depth[kk] as f64;
                        if dd <= 0.0 {
                            continue;
                        }
                        if dd > c[2] * 1.03 {
                            against += 1; // it looks right through this point
                            continue;
                        }
                        if (dd / c[2] - 1.0).abs() > 0.01 {
                            continue;
                        }
                        let there = q.point(ui as f32, vi as f32, dd as f32);
                        // Back in this photo, both must fall on nearly the same pixel.
                        let b = add(&mul(&p.pose.r, &there), &p.pose.t);
                        let (bu, bv) = (p.f as f64 * b[0] / b[2] + p.cx as f64, p.f as f64 * b[1] / b[2] + p.cy as f64);
                        if (bu - x as f64).hypot(bv - y as f64) > 1.6 {
                            continue;
                        }
                        let on = dir(other, kk, &transpose(&q.pose.r));
                        if dot(&on, &own) < 0.5 {
                            continue;
                        }
                        hits[votes] = (*s, kk);
                        votes += 1;
                        sum = add(&sum, &there);
                        nsum = add(&nsum, &on);
                        paint(&mut tint, q, kk);
                    }
                    if votes < least || against > votes {
                        continue;
                    }
                    for (s, kk) in &hits[..votes] {
                        used[*s][*kk].store(1, Ordering::Relaxed);
                    }
                    let k = (votes + 1) as f64;
                    let c = sub(&scale(&sum, 1.0 / k), &focus.center);
                    row.push((c.map(|v| v as f32), unit(&nsum).map(|v| v as f32), tint.map(|v| (v / (votes as u32 + 1)) as u8)));
                }
                row
            })
            .collect();
        for (p, n, c) in rows.into_iter().flatten() {
            out.pos.push(p);
            out.nrm.push(n);
            out.col.push(c);
        }
    }
    Ok(out)
}

/// The share of points near the focus that several photos look right through. High when the
/// object moved between photos: every position then has photos that see nothing there.
pub fn seen_through(maps: &[Option<Map>], photos: &[Flat], cloud: &Cloud, focus: &Focus) -> f64 {
    let near = (focus.radius * 0.6).powi(2);
    let some: Vec<V3> = cloud.pos.iter().map(|p| p.map(|v| v as f64)).filter(|p| dot(p, p) < near).collect();
    let some: Vec<V3> = some.iter().step_by((some.len() / 6000).max(1)).map(|p| add(p, &focus.center)).collect();
    let through = some.par_iter().filter(|at| {
        let (mut on, mut past) = (0, 0);
        for (m, q) in maps.iter().zip(photos) {
            let Some(m) = m else { continue };
            let c = add(&mul(&q.pose.r, at), &q.pose.t);
            let (u, v) = ((q.f as f64 * c[0] / c[2] + q.cx as f64).round(), (q.f as f64 * c[1] / c[2] + q.cy as f64).round());
            if c[2] <= 0.0 || u < 0.0 || v < 0.0 || u >= q.w as f64 || v >= q.h as f64 {
                continue;
            }
            let d = m.depth[v as usize * q.w + u as usize] as f64;
            on += (d > 0.0 && (d - c[2]).abs() < c[2] * 0.015) as usize;
            past += (d > c[2] + focus.radius * 0.1) as usize;
        }
        past >= 2 && past * 2 > on
    });
    through.count() as f64 / some.len().max(1) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::depth::{measure, tasks, Plan};

    #[test]
    fn a_ball_becomes_one_clean_layer_of_points() {
        let (flats, cams, model, _) = crate::depth::tests::ball_scene();
        let focus = Focus { center: [0.0; 3], radius: 2.6, distance: 6.0 };
        let plan = Plan { sources: 4, sweeps: 4, radius: 3, step: 1, thorough: false, again: 0 };
        let t = tasks(&model, &cams, &focus, &plan);
        let job = Job::quiet();
        let (mut maps, flats) = measure(flats, &t, plan, 0.6, None, &job).unwrap();
        let all: usize = maps.iter().flatten().map(|m| m.depth.iter().filter(|d| **d > 0.0).count()).sum();
        let c = fuse(&mut maps, &flats, &t, &focus, Agree { least: 2, thin: 1 }, &job).unwrap();
        assert!(c.len() > 20_000 && c.len() < all / 2, "{} of {all}", c.len());
        let off: Vec<f64> = c.pos.iter().filter(|p| p[2] < 0.0).map(|p| ((p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() as f64 - 1.2).abs()).collect();
        assert!(off.len() > 4000);
        assert!(median(off.clone()) < 0.004, "{}", median(off));
    }
}
