//! From the raw cloud to a printable solid: find the table, keep the object, give it a flat
//! closed base.
use crate::carve::{self, Frame, Outline, Seen, View};
use crate::fuse::Cloud;
use crate::job::{trouble, Job};
use crate::math::*;
use crate::solid::{self, Map, Mesh};
use crate::table;
use crate::views::{spread_views, Cam, Focus};
use anyhow::Result;
use rayon::prelude::*;

#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub remove_table: bool,
    pub flat_base: bool,
    /// Close what no photo saw by the outlines.
    pub fill: bool,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Report {
    pub table: bool,
    pub isolated: bool,
    pub kept: usize,
    pub base: bool,
    /// The outlines decided what belongs to the object.
    pub cut: bool,
    pub filled: usize,
}

/// The points the surface is built from, upright, the table at z = 0.
pub struct Ready {
    pub points: Cloud,
    /// How many of `points` were measured; after them come the underside and the filling.
    pub measured: usize,
    pub frame: Frame,
    pub gap: f64,
    pub height: f32,
    pub report: Report,
}

impl Ready {
    /// Without the underside and the filling.
    pub fn measured_points(&self) -> Cloud {
        let n = self.measured;
        Cloud { pos: self.points.pos[..n].to_vec(), nrm: self.points.nrm[..n].to_vec(), col: self.points.col[..n].to_vec() }
    }
}

/// Photos that vote on where the object is. More of them add time and little else.
const VIEWS: usize = 32;

/// `cloud` has the focus in its middle; cameras and focus are in the photos' frame.
/// `masks`: outlines by photo name. `seen`: with a single photo's outline, only what that
/// photo sees inside it is the object.
pub fn prepare(cloud: &Cloud, cams: &[Cam], focus: &Focus, shape: Shape, masks: Option<&std::collections::HashMap<String, Outline>>, seen: bool) -> Ready {
    let reach = focus.radius;
    let eyes: Vec<V3> = cams.iter().map(|c| sub(&c.center, &focus.center)).collect();
    let (near, stride) = table::sample_near(&cloud.pos, reach * 1.1);
    let found = table::find(&near, &eyes, reach);
    // Which way is up: the table says so. Without one, the photos' own upright.
    let up = match &found {
        Some(t) => t.normal,
        None => unit(&cams.iter().fold([0.0; 3], |s, c| sub(&s, &c.pose.r[1]))),
    };
    let (mut e1, mut e2) = basis(&up);
    // The first photo looks at the front.
    let (fx, fy) = (dot(&e1, &eyes[0]), dot(&e2, &eyes[0]));
    let fl = fx.hypot(fy);
    if fl > 1e-9 {
        let back = scale(&add(&scale(&e1, fx), &scale(&e2, fy)), -1.0 / fl);
        e1 = cross(&back, &up);
        e2 = back;
    }
    let r: M3 = [e1, e2, up];
    let drop = found.as_ref().map_or(0.0, |t| t.offset);
    // `lift` moves the cloud's own frame; the photos' frame has the focus added.
    let lift = scale(&up, drop);
    let frame = Frame { r, center: add(&focus.center, &lift) };
    let p = solid::place(&cloud.pos, &r, lift, 1.0, [0.0; 3]);
    let nrm: Vec<[f32; 3]> = solid::place(&cloud.nrm, &r, [0.0; 3], 1.0, [0.0; 3]);

    let mut keep = None;
    let mut floor = 0.0f32;
    let gap = table::point_gap(&near, reach * 2.0) / (stride as f64).sqrt();
    let (reach32, gap32) = (reach as f32, gap as f32);
    let top = |k: &[bool]| p.iter().zip(k).filter(|(_, k)| **k).map(|(q, _)| q[2]).fold(0.0, f32::max);
    if let Some(t) = found.as_ref().filter(|_| shape.remove_table) {
        floor = (t.noise * 3.0).max(gap * 1.2).max(reach * 0.006) as f32;
        // Close to the table, a point that faces straight up is still the table: the noisy
        // rim around the contact line. The object's own sides face outwards there.
        let rim = (floor * 4.0).max(reach32 * 0.06);
        let is_rim = |i: usize| p[i][2] < rim && nrm[i][2] > 0.7;
        let cell = (gap32 * 2.0).max(reach32 / 130.0);
        keep = table::isolate(&p, floor, reach32 * 0.95, cell, is_rim);
        // Something as flat as a coin is all rim: then height alone decides.
        match &keep {
            Some(k) if top(k) >= rim * 1.5 => {
                // Under an overhang the photos mix object and table into thin flaps. They
                // have the table's color, or too few points, and sit low.
                let bad = low_strays(&p, &cloud.col, k, floor, reach32, top(k), (gap32 * 4.0).max(reach32 / 60.0));
                if let Some(better) = table::isolate(&p, floor, reach32 * 0.95, cell, |i| is_rim(i) || bad[i]) {
                    keep = Some(better);
                }
            }
            _ => keep = table::isolate(&p, floor, reach32 * 0.95, cell, |_| false).or(keep),
        }
    }
    // Without a table the object is still the largest connected thing in the middle. The
    // specks around it must go in any case.
    if keep.is_none() && shape.remove_table {
        keep = table::isolate(&p, -reach32, reach32 * 0.95, (gap32 * 2.0).max(reach32 / 130.0), |_| false);
    }

    // Outlines beat every rule of thumb above, if enough of the scene agrees with them.
    let mut views: Vec<View> = vec![];
    let mut outlines: Vec<Option<Outline>> = vec![];
    let mut cut = false;
    if let Some(masks) = masks.filter(|m| !m.is_empty() && cams.len() > 2) {
        let (some, spare): (Vec<&Cam>, Vec<&Cam>) = cams.iter().partition(|c| masks.contains_key(&c.name));
        let spare: Vec<Cam> = spare.into_iter().cloned().collect();
        let room = VIEWS.saturating_sub(some.len());
        let more = if room > 0 && !spare.is_empty() { spread_views(&spare, room) } else { vec![] };
        let list: Vec<&Cam> = some.into_iter().chain(more.iter().map(|i| &spare[*i])).collect();
        views = list.iter().map(|c| View::of(c, &frame)).collect();
        outlines = list.iter().map(|c| masks.get(&c.name).cloned()).collect();
        let pictures = if seen { carve::pictures(&p, &nrm, &views) } else { vec![] };
        let cell = (gap32 * if seen { 4.0 } else { 2.0 }).max(reach32 / 130.0);
        let total = |k: &Option<Vec<bool>>| k.as_ref().map_or(0, |k| k.iter().filter(|v| **v).count());
        let enough = (if seen { 0.0 } else { total(&keep) as f64 * 0.2 }).max(300.0) as usize;
        let under = |list: &[Option<Outline>]| {
            let inside = carve::inside(&p, &views, list, seen.then_some(&pictures[..]));
            let low = if found.is_some() && shape.remove_table { floor } else { -reach32 * 2.0 };
            table::isolate(&p, low, reach32 * 1.1, cell, |i| !inside[i])
        };
        let mut best = under(&outlines);
        // An outline around the wrong thing leaves next to nothing that all of them share.
        // The one whose absence brings the most back is the odd one out. A third may go.
        for _ in 0..outlines.iter().flatten().count() / 3 {
            if total(&best) > enough {
                break;
            }
            let without: Vec<(usize, Option<Vec<bool>>)> = (0..outlines.len())
                .filter(|i| outlines[*i].is_some())
                .collect::<Vec<_>>()
                .into_par_iter()
                .map(|i| {
                    let mut l = outlines.clone();
                    l[i] = None;
                    (i, under(&l))
                })
                .collect();
            let (i, b) = without.into_iter().max_by_key(|w| total(&w.1)).unwrap();
            outlines[i] = None;
            best = b;
        }
        if total(&best) > enough {
            keep = best;
            cut = true;
        }
    }
    let isolated = keep.is_some();
    let keep = keep.unwrap_or_else(|| p.iter().map(|q| q[0].hypot(q[1]) < reach32 * 1.05 && q[2].abs() < reach32 * 2.0).collect());
    let mut kept: Vec<usize> = (0..p.len()).filter(|i| keep[*i]).collect();
    let height = top(&keep);
    let cell = (gap32 * 1.5).max(height / 120.0);
    let base = if found.is_some() && isolated && shape.flat_base { table::footprint(&p, &keep, cell, height, floor) } else { vec![] };

    let mut out = Cloud::default();
    let mut report = Report { table: found.is_some(), isolated, kept: kept.len(), base: !base.is_empty(), cut, filled: 0 };
    // The parts that no photo measured, from the outlines. Lines of sight alone are too loose
    // for it.
    let mut extra = None;
    if shape.fill && cut && kept.len() > 300 {
        let own: Vec<[f32; 3]> = kept.iter().map(|i| p[*i]).collect();
        let on: Vec<[f32; 3]> = kept.iter().map(|i| nrm[*i]).collect();
        let (mut lo, mut hi) = solid::bounds(&own);
        // Outlines show the object past its last point, but not below the lowest one: what a
        // photo's edge cuts off has no shape to go by.
        let more = 0.2 * (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f32::max);
        for a in 0..3 {
            hi[a] += more;
            if a < 2 {
                lo[a] -= more;
            }
        }
        // Behind a plain part of the object, depth sometimes lands on the background. Read as
        // a line of sight, that would cut the part away, so only the object's points speak.
        let pictures = carve::pictures(&own, &on, &views);
        let mut grid = carve::carve(lo, hi, &views, &pictures, &outlines, 3);
        carve::wrap(&mut grid, &own);
        let f = carve::fill(&grid, &own, if base.is_empty() { f32::NEG_INFINITY } else { cell * 3.0 });
        if !f.pos.is_empty() {
            // Outlines are sure enough to overrule a few stray points.
            kept = kept.iter().zip(&f.weak).filter(|(_, w)| !**w).map(|(i, _)| *i).collect();
            report.filled = f.pos.len();
            extra = Some(f);
        }
    }
    for i in &kept {
        out.pos.push(p[*i]);
        out.nrm.push(nrm[*i]);
        out.col.push(cloud.col[*i]);
    }
    let measured = out.len();
    // The underside: points just below the table, facing down, in the object's own color.
    if !base.is_empty() {
        let own: Vec<usize> = kept.iter().copied().filter(|i| p[*i][2] > height * 0.15).collect();
        let own = if own.is_empty() { &kept } else { &own };
        let low: [u8; 3] = std::array::from_fn(|a| median(own.iter().map(|i| cloud.col[*i][a] as f64).collect()) as u8);
        for q in &base {
            out.pos.push([q[0], q[1], -cell * 1.5]);
            out.nrm.push([0.0, 0.0, -1.0]);
            out.col.push(low);
        }
    }
    if let Some(f) = extra {
        out.col.extend(std::iter::repeat_n([180u8; 3], f.pos.len()));
        out.pos.extend(f.pos);
        out.nrm.extend(f.nrm);
    }
    Ready { points: out, measured, frame, gap, height, report }
}

/// Points in the lowest third that look like the table or hang on by almost nothing. Color
/// decides only as far as the two really differ.
fn low_strays(p: &[[f32; 3]], col: &[[u8; 3]], keep: &[bool], floor: f32, reach: f32, height: f32, cell: f32) -> Vec<bool> {
    let low = height * 0.33;
    let bin = |i: usize| (col[i][0] as usize >> 5) * 64 + (col[i][1] as usize >> 5) * 8 + (col[i][2] as usize >> 5);
    let (mut table, mut thing, mut nt, mut no) = (vec![0.5f64; 512], vec![0.5f64; 512], 256.0, 256.0);
    for i in 0..p.len() {
        if keep[i] && p[i][2] > low {
            thing[bin(i)] += 1.0;
            no += 1.0;
        } else if p[i][2].abs() < floor && p[i][0].hypot(p[i][1]) < reach {
            table[bin(i)] += 1.0;
            nt += 1.0;
        }
    }
    let odds: Vec<f64> = (0..512).map(|k| (table[k] / nt).ln() - (thing[k] / no).ln()).collect();
    // Judged by small cells, not by single points, so a speckled object keeps its speckles.
    let key = |i: usize| p[i].iter().fold(0u64, |k, v| k << 21 | ((v / cell).floor() as i64 + 1_048_576) as u64);
    let mut cells: Map<u64, (f64, f64)> = Map::default();
    for i in (0..p.len()).filter(|i| keep[*i]) {
        let c = cells.entry(key(i)).or_default();
        c.0 += 1.0;
        c.1 += odds[bin(i)];
    }
    let usual = median(cells.values().map(|c| c.0).collect());
    (0..p.len())
        .map(|i| {
            keep[i] && p[i][2] <= low && {
                let c = cells[&key(i)];
                c.0 < usual * 0.12 || c.1 / c.0 > 0.7
            }
        })
        .collect()
}

// ── The surface ─────────────────────────────────────────────────────────────────
/// A first, coarse surface shows quickly whether the points describe one thing. An object
/// comes to about 30,000 triangles there. Where large parts were never seen, or photos
/// contradict each other, the empty space fills with millions.
const COARSE: u32 = 6;
const TANGLED: usize = 300_000;
/// Past this share of surface with no point near it, it is a balloon, not a guess.
const BALLOON: f64 = 0.35;

pub struct Surface {
    pub mesh: Mesh,
    /// It has holes to close: large parts were never seen.
    pub open: bool,
    /// Detail that was reached.
    pub depth: u32,
    /// The share of it that no measured point is near.
    pub guessed: f64,
}

/// `near`: with it, what lies further than this from every point goes.
fn wrap(pts: &Cloud, depth: u32, follow: f32, crumbs: f64, near: Option<f32>, job: &Job) -> Result<Mesh> {
    let mut m = crate::poisson::surface(&pts.pos, &pts.nrm, depth, follow, job)?;
    if let Some(near) = near {
        let by = Nearby::new(&pts.pos, near);
        let ok: Vec<bool> = m.pos.par_iter().map(|p| by.any(p)).collect();
        m = solid::compact(&m, m.tri.iter().filter(|t| t.iter().any(|i| ok[*i as usize])).copied().collect());
    }
    Ok(if crumbs > 0.0 { solid::drop_crumbs(&m, crumbs) } else { m })
}

/// The points in a grid of cells, to find the nearest ones.
pub struct Nearby<'a> {
    pos: &'a [[f32; 3]],
    cell: f32,
    at: Map<u64, (u32, u32)>,
    order: Vec<u32>,
}
impl<'a> Nearby<'a> {
    pub fn new(pos: &'a [[f32; 3]], cell: f32) -> Self {
        let mut keyed: Vec<(u64, u32)> = pos.par_iter().enumerate().map(|(i, p)| (Self::key(p.map(|v| (v / cell).floor() as i64)), i as u32)).collect();
        keyed.par_sort_unstable();
        let mut at: Map<u64, (u32, u32)> = Map::default();
        let mut from = 0;
        for g in keyed.chunk_by(|a, b| a.0 == b.0) {
            at.insert(g[0].0, (from, from + g.len() as u32));
            from += g.len() as u32;
        }
        Nearby { pos, cell, at, order: keyed.into_iter().map(|k| k.1).collect() }
    }
    fn key(c: [i64; 3]) -> u64 {
        c.iter().fold(0, |k, v| k << 21 | (v + 1_048_576) as u64 & 0x1f_ffff)
    }
    /// Calls `f` with every point within a cell's length or so.
    pub fn around(&self, p: &[f32; 3], mut f: impl FnMut(usize, f32)) {
        let c = p.map(|v| (v / self.cell).floor() as i64);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some((a, b)) = self.at.get(&Self::key([c[0] + dx, c[1] + dy, c[2] + dz])) {
                        for i in &self.order[*a as usize..*b as usize] {
                            let q = self.pos[*i as usize];
                            f(*i as usize, (0..3).map(|k| (q[k] - p[k]).powi(2)).sum());
                        }
                    }
                }
            }
        }
    }
    pub fn any(&self, p: &[f32; 3]) -> bool {
        let mut hit = false;
        self.around(p, |_, d| hit |= d <= self.cell * self.cell);
        hit
    }
}

/// `detail`: each step halves the cells and makes about four times the triangles.
pub fn surface(ready: &Ready, detail: u32, follow: f32, crumbs: f64, job: &Job) -> Result<Surface> {
    let pts = &ready.points;
    let (lo, hi) = solid::bounds(&pts.pos);
    let long = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f32::max);
    let spacing = ready.gap.max(1e-9);
    let near = Some(3.0 * (spacing as f32).max(long / 128.0));
    let mut open = false;
    let mut mesh = wrap(pts, COARSE.min(detail), follow, crumbs, None, job)?;
    job.check()?;
    job.progress("surface", 0.15, "");
    let by = Nearby::new(&pts.pos, (long / 64.0 * 2.0).max(spacing as f32 * 3.0));
    let guessed = mesh.pos.par_iter().filter(|p| !by.any(p)).count() as f64 / mesh.pos.len().max(1) as f64;
    job.log(format!("{} triangles in a first surface, {:.0}% of it with no point near", mesh.tri.len(), guessed * 100.0));
    if mesh.tri.len() > TANGLED || (!ready.report.cut && guessed > BALLOON) {
        open = true;
        mesh = wrap(pts, COARSE.min(detail), follow, crumbs, near, job)?;
        job.check()?;
    }
    if mesh.tri.len() > TANGLED {
        return Err(trouble("photos-disagree", format!("{} triangles from {} points in a first surface", mesh.tri.len(), pts.len())));
    }
    // Cells much smaller than the space between points only add noise.
    let sensible = ((long as f64 * 1.1 / spacing).log2().ceil() as u32 + 1).clamp(COARSE, 11);
    let mut depth = COARSE.min(detail);
    if detail > COARSE {
        let want = detail.min(sensible);
        job.progress("surface", 0.25, "");
        let finer = wrap(pts, want, follow, crumbs, near.filter(|_| open), job)?;
        if !finer.tri.is_empty() {
            (mesh, depth) = (finer, want);
        }
    }
    job.check()?;
    if mesh.tri.is_empty() {
        return Err(trouble("no-surface", ""));
    }
    Ok(Surface { mesh, open, depth, guessed })
}

/// The surface, cut flat at the table and closed. → the solid, and whether it is only a wall
/// of even thickness because large parts were never seen
pub fn close(mut m: Mesh, base: bool, open: bool) -> (Mesh, bool) {
    if solid::inspect(&m).volume < 0.0 && !open {
        m.tri.iter_mut().for_each(|t| t.swap(1, 2));
    }
    let up = [0.0, 0.0, 1.0];
    if open {
        // Crumbs first: each one would get its own cap.
        m = solid::drop_crumbs(&m, 0.03);
        let c = solid::inspect(&m);
        let long = c.size.iter().fold(0.0f32, |a, b| a.max(*b));
        m = solid::close_holes(&m, long * 0.6, long * 0.07);
        if !solid::inspect(&m).closed {
            if base {
                m = solid::cut_plane(&m, up, 0.0, false).0;
            }
            return (solid::thicken(&solid::drop_crumbs(&m, 0.03), long * 0.02), true);
        }
    }
    if base {
        m = solid::cut_plane(&m, up, 0.0, true).0;
    }
    (solid::drop_specks(&solid::drop_crumbs(&m, 0.03), 0.04), false)
}

/// Corners without a color take the color of the surface around them.
pub fn spread_color(m: &mut Mesh, mut known: Vec<bool>) {
    if !known.iter().any(|k| *k) {
        return;
    }
    let mut left: Vec<[u32; 3]> = m.tri.clone();
    loop {
        left.retain(|t| t.iter().any(|v| !known[*v as usize]));
        let mut sum: Map<u32, [u32; 4]> = Map::default();
        for t in &left {
            for k in 0..3 {
                for (to, from) in [(t[k], t[(k + 1) % 3]), (t[(k + 1) % 3], t[k])] {
                    if known[to as usize] || !known[from as usize] {
                        continue;
                    }
                    let s = sum.entry(to).or_default();
                    (0..3).for_each(|a| s[a] += m.col[from as usize][a] as u32);
                    s[3] += 1;
                }
            }
        }
        if sum.is_empty() {
            break;
        }
        for (v, s) in sum {
            m.col[v as usize] = std::array::from_fn(|a| (s[a] / s[3]) as u8);
            known[v as usize] = true;
        }
    }
}

pub fn pictures_of(ready: &Ready, views: &[View]) -> Vec<Seen> {
    carve::pictures(&ready.points.pos[..ready.measured], &ready.points.nrm[..ready.measured], views)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ball with a flat foot on a table, as points.
    fn scene() -> (Cloud, Vec<Cam>, Focus) {
        let mut c = Cloud::default();
        let mut rng = Rng(11);
        for _ in 0..60_000 {
            let (x, y) = (rng.next() * 6.0 - 3.0, rng.next() * 6.0 - 3.0);
            if x * x + y * y < 0.5 {
                continue; // under the ball
            }
            c.pos.push([x as f32, (0.004 * (rng.next() - 0.5)) as f32 + 1.0, y as f32]);
            c.nrm.push([0.0, -1.0, 0.0]);
            c.col.push([90, 90, 200]);
        }
        for _ in 0..40_000 {
            let d = unit(&[rng.next() - 0.5, rng.next() - 0.5, rng.next() - 0.5]);
            // y runs down in the photos' frame; the ball's lowest part is cut off.
            if d[1] > 0.75 {
                continue;
            }
            c.pos.push(d.map(|v| v as f32 * 1.2));
            c.nrm.push(d.map(|v| v as f32));
            c.col.push([200, 120, 60]);
        }
        let cams = (0..12)
            .map(|i| {
                let a = i as f64 / 12.0 * std::f64::consts::TAU;
                let center = [6.0 * a.cos(), -2.5, 6.0 * a.sin()];
                let z = unit(&scale(&center, -1.0));
                let x = unit(&cross(&[0.0, 1.0, 0.0], &z));
                let r = [x, cross(&z, &x), z];
                Cam { photo: i, name: i.to_string(), pose: crate::sfm::Pose { r, t: scale(&mul(&r, &center), -1.0) }, lens: crate::sfm::Lens { f: 1000.0, cx: 500.0, cy: 400.0, k: [0.0; 3] }, w: 1000.0, h: 800.0, center }
            })
            .collect::<Vec<_>>();
        (c, cams, Focus { center: [0.0; 3], radius: 2.6, distance: 6.5 })
    }

    #[test]
    fn a_ball_on_a_table_becomes_a_closed_solid_with_a_flat_base() {
        let (cloud, cams, focus) = scene();
        let shape = Shape { remove_table: true, flat_base: true, fill: true };
        let r = prepare(&cloud, &cams, &focus, shape, None, false);
        assert!(r.report.table && r.report.isolated && r.report.base, "{:?}", r.report);
        assert!((r.height - 2.2).abs() < 0.03, "{}", r.height);
        let s = surface(&r, 7, 4.0, 0.05, &Job::quiet()).unwrap();
        assert!(!s.open);
        let (m, shell) = close(s.mesh, true, s.open);
        let c = solid::inspect(&m);
        assert!(!shell && c.closed, "{c:?}");
        assert!(c.min[2].abs() < 1e-4 && (c.max[2] - 2.2).abs() < 0.05, "{c:?}");
        // The ball less its cap: 4/3 π r³ less π h² (3r − h) / 3 with h = 0.2.
        assert!((c.volume - 7.09).abs() < 0.25, "{}", c.volume);
    }

    #[test]
    fn outlines_decide_and_fill_what_was_not_seen() {
        let (mut cloud, cams, focus) = scene();
        // Nobody measured the top; and a stick stands beside the ball.
        let keep: Vec<bool> = cloud.pos.iter().map(|p| p[1] > -0.75).collect();
        let pick = |i: usize| keep[i];
        let mut c = Cloud::default();
        (0..cloud.len()).filter(|i| pick(*i)).for_each(|i| { c.pos.push(cloud.pos[i]); c.nrm.push(cloud.nrm[i]); c.col.push(cloud.col[i]); });
        cloud = c;
        let shape = Shape { remove_table: true, flat_base: true, fill: true };
        let masks = cams
            .iter()
            .map(|cam| {
                let v = View::of(cam, &Frame { r: I3, center: [0.0; 3] });
                let (w, h) = (250usize, 200usize);
                let mut on = vec![0u8; w * h];
                // The ball's round outline, and below the table's height nothing.
                for (k, o) in on.iter_mut().enumerate() {
                    let (x, y) = (((k % w) as f64 + 0.5) / w as f64, ((k / w) as f64 + 0.5) / h as f64);
                    let d = [(x * 1000.0 - 500.0) / 1000.0, (y * 800.0 - 400.0) / 1000.0, 1.0];
                    let g = unit(&tmul(&cam.pose.r, &d));
                    let b = dot(&cam.center, &g);
                    let disc = b * b - dot(&cam.center, &cam.center) + 1.44;
                    *o = (disc > 0.0 && cam.center[1] + g[1] * (-b - disc.sqrt()) < 0.95) as u8;
                }
                let _ = &v;
                (cam.name.clone(), Outline { w, h, on })
            })
            .collect();
        let r = prepare(&cloud, &cams, &focus, shape, Some(&masks), false);
        assert!(r.report.cut && r.report.filled > 100, "{:?}", r.report);
        let top = r.points.pos.iter().map(|p| p[2]).fold(0.0, f32::max);
        assert!((top - 2.2).abs() < 0.12, "the top at {top}");
    }
}
