//! What several depth pictures agree on, and the planes that bridge the gaps between it.
//! A second look at each photo starts from both: where little is to be seen, the surface
//! most likely runs straight on from the sure points around. The idea is ACMMP's (MIT, Xu,
//! Kong, Tao and Pollefeys 2022), which builds its planes from one photo's good matches;
//! here they come from points that other photos confirm.
use crate::depth::{relative, Map, Task};
use crate::math::*;
use crate::views::Flat;
use rayon::prelude::*;

type P3 = [f32; 3];
/// Stands for: no plane here.
pub const NONE: P3 = [0.0; 3];
/// Stands for: this pixel is sure already, so one sweep of a second look does for it.
pub const SURE: P3 = [0.0, 0.0, -1.0];

/// Pixels of one photo's depth that at least `least` of `near` confirm: the same place within
/// 1% of its distance, and back on the same pixel.
pub fn confirmed(maps: &[Option<Map>], photos: &[Flat], photo: usize, near: &[usize], least: usize) -> Vec<bool> {
    let (Some(m), p) = (&maps[photo], &photos[photo]) else { return vec![] };
    let ways: Vec<_> = near.iter().filter_map(|s| Some((maps[*s].as_ref()?, &photos[*s], relative(&p.pose, &photos[*s].pose), relative(&photos[*s].pose, &p.pose)))).collect();
    let go = |w: &([P3; 3], P3), r: P3, d: f32| -> P3 { std::array::from_fn(|k| (w.0[k][0] * r[0] + w.0[k][1] * r[1] + w.0[k][2] * r[2]) * d + w.1[k]) };
    let mut out = vec![false; p.w * p.h];
    out.par_chunks_mut(p.w).enumerate().for_each(|(y, row)| {
        for (x, ok) in row.iter_mut().enumerate() {
            let d = m.depth[y * p.w + x];
            if d <= 0.0 {
                continue;
            }
            let ray = p.ray(x as f32, y as f32);
            let mut votes = 0;
            for (o, q, there, back) in &ways {
                let c = go(there, ray, d);
                if c[2] <= 0.0 {
                    continue;
                }
                let (u, v) = ((q.f * c[0] / c[2] + q.cx).round(), (q.f * c[1] / c[2] + q.cy).round());
                if u < 0.0 || v < 0.0 || u >= q.w as f32 || v >= q.h as f32 {
                    continue;
                }
                let dd = o.depth[v as usize * q.w + u as usize];
                if dd <= 0.0 || (dd / c[2] - 1.0).abs() > 0.01 {
                    continue;
                }
                let b = go(back, q.ray(u, v), dd);
                votes += ((p.f * b[0] / b[2] + p.cx - x as f32).hypot(p.f * b[1] / b[2] + p.cy - y as f32) <= 1.6) as usize;
                if votes >= least {
                    *ok = true;
                    break;
                }
            }
        }
    });
    out
}

/// Whose word counts for each photo: those it was measured against, and those measured
/// against it.
pub fn neighbors(tasks: &[Task], n: usize) -> Vec<Vec<usize>> {
    let mut near: Vec<Vec<usize>> = vec![vec![]; n];
    for t in tasks {
        for s in &t.sources {
            near[t.photo].push(*s);
            near[*s].push(t.photo);
        }
    }
    near.iter_mut().for_each(|l| {
        l.sort_unstable();
        l.dedup();
    });
    near
}

/// The plane through three points of a photo's surface, as m with 1/depth = m · ray.
fn through(p: &Flat, c: [(f32, f32, f32); 3]) -> Option<P3> {
    let r = c.map(|(x, y, _)| p.ray(x, y).map(|v| v as f64));
    let m = solve3(&r, &c.map(|v| 1.0 / v.2 as f64))?;
    Some(m.map(|v| v as f32))
}

/// A plane per unsure pixel that bridges the sure points around it. None where they lie at very
/// different depths, as at an outline, or too far apart to say anything.
pub fn bridge(p: &Flat, depth: &[f32], sure: &[bool]) -> Vec<P3> {
    const CELL: usize = 4;
    let mut out: Vec<P3> = sure.iter().map(|s| if *s { SURE } else { NONE }).collect();
    let mut at: Vec<(usize, usize)> = vec![];
    for y0 in (0..p.h).step_by(CELL) {
        for x0 in (0..p.w).step_by(CELL) {
            // The middle one in depth of those in the cell: a stray one seldom is.
            let mut c: Vec<(usize, usize)> = (y0..(y0 + CELL).min(p.h)).flat_map(|y| (x0..(x0 + CELL).min(p.w)).map(move |x| (x, y))).filter(|(x, y)| sure[y * p.w + x]).collect();
            if c.len() < 2 {
                continue;
            }
            c.sort_by(|a, b| depth[a.1 * p.w + a.0].total_cmp(&depth[b.1 * p.w + b.0]));
            at.push(c[c.len() / 2]);
        }
    }
    if at.len() < 3 {
        return out;
    }
    let pts: Vec<delaunator::Point> = at.iter().map(|(x, y)| delaunator::Point { x: *x as f64, y: *y as f64 }).collect();
    let long = (p.w.max(p.h) as f32 / 8.0).max(12.0);
    for t in delaunator::triangulate(&pts).triangles.chunks_exact(3) {
        let c: [(f32, f32, f32); 3] = std::array::from_fn(|k| { let (x, y) = at[t[k]]; (x as f32, y as f32, depth[y * p.w + x]) });
        let side = (0..3).map(|k| { let (a, b) = (c[k], c[(k + 1) % 3]); (a.0 - b.0).hypot(a.1 - b.1) }).fold(0.0, f32::max);
        let (lo, hi) = c.iter().fold((f32::MAX, 0f32), |(l, h), v| (l.min(v.2), h.max(v.2)));
        // Steeper than about 75 degrees is an outline more often than a surface.
        if side > long || hi - lo > 4.0 * side * lo / p.f {
            continue;
        }
        let Some(m) = through(p, c) else { continue };
        let area = (c[1].0 - c[0].0) * (c[2].1 - c[0].1) - (c[2].0 - c[0].0) * (c[1].1 - c[0].1);
        if area.abs() < 1e-3 {
            continue;
        }
        let range = |f: fn(&(f32, f32, f32)) -> f32| { let v = c.each_ref().map(f); (v.iter().copied().fold(f32::MAX, f32::min) as usize, v.iter().copied().fold(0.0, f32::max) as usize) };
        let ((x0, x1), (y0, y1)) = (range(|v| v.0), range(|v| v.1));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let e = |a: usize, b: usize| ((c[b].0 - c[a].0) * (y as f32 - c[a].1) - (c[b].1 - c[a].1) * (x as f32 - c[a].0)) * area.signum();
                if e(0, 1) >= 0.0 && e(1, 2) >= 0.0 && e(2, 0) >= 0.0 && out[y * p.w + x] != SURE {
                    out[y * p.w + x] = m;
                }
            }
        }
    }
    out
}
