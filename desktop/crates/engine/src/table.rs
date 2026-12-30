//! Finding the table, and the object standing on it.
use crate::math::*;
use crate::solid::{Map, Set};
use rayon::prelude::*;

type P = [f32; 3];

pub struct Table {
    /// Towards the cameras.
    pub normal: V3,
    pub offset: f64,
    pub noise: f64,
    pub share: f64,
}

/// Every k-th point within `radius` of the middle, about 60,000 of them.
pub fn sample_near(pos: &[P], radius: f64) -> (Vec<V3>, usize) {
    let stride = (pos.len() / 120_000).max(1);
    let r2 = (radius * radius) as f32;
    (pos.iter().step_by(stride).filter(|p| p[0] * p[0] + p[1] * p[1] + p[2] * p[2] <= r2).map(|p| p.map(|v| v as f64)).collect(), stride)
}

/// The surface the object stands on: the widest flat patch with every camera on one side and
/// nothing behind it. It never asks which way is up. All relative to the focus.
pub fn find(points: &[V3], cameras: &[V3], radius: f64) -> Option<Table> {
    let n = points.len();
    if n < 200 {
        return None;
    }
    let tolerance = radius * 0.012;
    let measure = |normal: &V3, offset: f64, step: usize, tol: f64| {
        let (mut on, mut behind, mut seen) = (0, 0, 0);
        for p in points.iter().step_by(step) {
            let h = dot(p, normal) - offset;
            seen += 1;
            behind += (h < -tol * 3.0) as usize;
            on += (h >= -tol * 3.0 && h <= tol) as usize;
        }
        (on as f64 / seen as f64, behind as f64 / seen as f64)
    };
    // Around a large object the table can be under a tenth of the points, so few triples lie
    // on it: many tries, each dropped at the first test it fails.
    let (quick, test) = ((n / 250).max(1), (n / 4000).max(1));
    let best = (0..60u32)
        .into_par_iter()
        .filter_map(|lane| {
            let mut rng = Rng(7 + lane * 7919);
            let mut best: Option<(V3, f64, f64)> = None;
            for _ in 0..250 {
                let [a, b, c] = std::array::from_fn(|_| points[rng.below(n)]);
                let m = cross(&sub(&b, &a), &sub(&c, &a));
                if norm(&m) < radius * radius * 0.01 {
                    continue;
                }
                let mut normal = unit(&m);
                let mut offset = dot(&normal, &a);
                let front = cameras.iter().filter(|p| dot(&normal, p) > offset).count() as f64 / cameras.len() as f64;
                if front < 0.5 {
                    normal = scale(&normal, -1.0);
                    offset = -offset;
                }
                if front.max(1.0 - front) < 0.95 || measure(&normal, offset, quick, tolerance).1 > 0.2 {
                    continue;
                }
                let (on, behind) = measure(&normal, offset, test, tolerance);
                let score = on - 1.5 * behind;
                if behind <= 0.12 && best.as_ref().is_none_or(|x| score > x.2) {
                    best = Some((normal, offset, score));
                }
            }
            best
        })
        .collect::<Vec<_>>()
        .into_iter()
        .reduce(|a, b| if b.2 > a.2 { b } else { a })?;
    if best.2 < 0.04 {
        return None;
    }
    // Settled by least squares on the points that lie on it, twice, tightening.
    let (mut normal, mut offset, _) = best;
    let mut noise = tolerance;
    for tol in [tolerance * 1.5, tolerance] {
        let (e1, e2) = basis(&normal);
        let on: Vec<(V3, f64)> = points.iter().map(|p| ([dot(p, &e1), dot(p, &e2), 1.0], dot(p, &normal) - offset)).filter(|x| x.1.abs() <= tol).collect();
        if on.len() < 50 {
            break;
        }
        let (mut a, mut b) = ([[0.0; 3]; 3], [0.0; 3]);
        for (row, h) in &on {
            for r in 0..3 {
                b[r] += row[r] * h;
                for c in 0..3 {
                    a[r][c] += row[r] * row[c];
                }
            }
        }
        let Some(x) = solve3(&a, &b) else { break };
        let raw = sub(&sub(&normal, &scale(&e1, x[0])), &scale(&e2, x[1]));
        let l = norm(&raw);
        noise = 1.4826 * median(on.iter().map(|(r, h)| (h - dot(r, &x)).abs()).collect());
        normal = scale(&raw, 1.0 / l);
        offset = (offset + x[2]) / l;
    }
    let (share, _) = measure(&normal, offset, 1, (noise * 3.0).max(tolerance * 0.5));
    Some(Table { normal, offset, noise, share })
}

/// The typical gap between neighboring points, from cell counts at shrinking sizes.
pub fn point_gap(pos: &[V3], extent: f64) -> f64 {
    let mut cell = extent / 24.0;
    let step = (pos.len() / 150_000).max(1);
    for _ in 0..9 {
        let mut cells: Set<u64> = Set::default();
        let mut used = 0;
        for p in pos.iter().step_by(step) {
            used += 1;
            cells.insert(key(p.map(|v| (v / cell).floor() as i64)));
        }
        if used as f64 / (cells.len().max(1) as f64) < 2.5 {
            return cell / (step as f64).sqrt();
        }
        cell /= 1.5;
    }
    cell
}
fn key(c: [i64; 3]) -> u64 {
    c.iter().fold(0, |k, v| k << 21 | (v.clamp(&-1_000_000, &1_000_000) + 1_048_576) as u64)
}

/// Keeps the object: points in table coordinates (z up, table at 0), grouped by touching
/// cells. The group nearest the middle with the most cells is the object, with any part of
/// real size close to it. None when nothing stands there.
pub fn isolate(p: &[P], floor: f32, reach: f32, cell: f32, skip: impl Fn(usize) -> bool + Sync) -> Option<Vec<bool>> {
    struct Cell {
        c: [i64; 3],
        n: u32,
        group: i32,
    }
    let keys: Vec<Option<(u64, [i64; 3])>> = p
        .par_iter()
        .enumerate()
        .map(|(i, q)| {
            if q[2] < floor || q[0] * q[0] + q[1] * q[1] > reach * reach || q[2] > 2.0 * reach || skip(i) {
                return None;
            }
            let c = q.map(|v| (v / cell).floor() as i64);
            Some((key(c), c))
        })
        .collect();
    let mut at: Map<u64, u32> = Map::default();
    let mut cells: Vec<Cell> = vec![];
    let mut of = vec![u32::MAX; p.len()];
    for (i, k) in keys.iter().enumerate() {
        let Some((k, c)) = k else { continue };
        let j = *at.entry(*k).or_insert_with(|| {
            cells.push(Cell { c: *c, n: 0, group: -1 });
            cells.len() as u32 - 1
        });
        cells[j as usize].n += 1;
        of[i] = j;
    }
    struct Group {
        n: f64,
        sum: [f64; 2],
        cells: usize,
        min: [i64; 3],
        max: [i64; 3],
    }
    let mut groups: Vec<Group> = vec![];
    // A cell with a single stray point joins nothing: it can't bridge two things.
    for s in 0..cells.len() {
        if cells[s].group >= 0 || cells[s].n < 2 {
            continue;
        }
        let id = groups.len() as i32;
        let mut g = Group { n: 0.0, sum: [0.0; 2], cells: 0, min: [i64::MAX; 3], max: [i64::MIN; 3] };
        let mut stack = vec![s];
        cells[s].group = id;
        while let Some(k) = stack.pop() {
            let (c, n) = (cells[k].c, cells[k].n as f64);
            g.n += n;
            g.cells += 1;
            for a in 0..3 {
                g.min[a] = g.min[a].min(c[a]);
                g.max[a] = g.max[a].max(c[a] + 1);
            }
            g.sum[0] += (c[0] as f64 + 0.5) * n;
            g.sum[1] += (c[1] as f64 + 0.5) * n;
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        if let Some(&j) = at.get(&key([c[0] + dx, c[1] + dy, c[2] + dz])) {
                            let o = &mut cells[j as usize];
                            if o.group < 0 && o.n >= 2 {
                                o.group = id;
                                stack.push(j as usize);
                            }
                        }
                    }
                }
            }
        }
        groups.push(g);
    }
    let score = |g: &Group| {
        let d = g.sum[0].hypot(g.sum[1]) / g.n * cell as f64;
        g.cells as f64 * (-(d / (0.45 * reach as f64)).powi(2)).exp()
    };
    let (id, main) = groups.iter().enumerate().max_by(|a, b| score(a.1).total_cmp(&score(b.1)))?;
    if main.cells < 12 {
        return None;
    }
    let widest = (0..3).map(|a| main.max[a] - main.min[a]).max().unwrap();
    let pad = ((0.04 * widest as f64).round() as i64).max(2);
    let keep: Vec<bool> = groups
        .iter()
        .enumerate()
        .map(|(k, g)| k == id || (g.cells as f64 >= main.cells as f64 * 0.02 && (0..3).all(|a| g.min[a] <= main.max[a] + pad && g.max[a] >= main.min[a] - pad)))
        .collect();
    Some(of.iter().map(|j| *j != u32::MAX && cells[*j as usize].group >= 0 && keep[cells[*j as usize].group as usize]).collect())
}

/// Points for the underside no photo saw: the lowest slice of the object, filled in. Where a
/// photo saw the table, the object can't be touching it, so an overhang doesn't become a
/// wide foot. → x and y, `cell` apart
pub fn footprint(p: &[P], keep: &[bool], cell: f32, height: f32, floor: f32) -> Vec<[f32; 2]> {
    // Photos rarely see all of the contact line, so the ring of low points can have a gap.
    // Closed gently first, then with a wider and wider reach.
    let mut best: Option<(Vec<[f32; 2]>, f64)> = None;
    for (slice, reach) in [(0.06, 0.0), (0.12, 0.0), (0.25, 0.0), (0.12, 0.15), (0.12, 0.3), (0.25, 0.5)] {
        let Some(got) = fill_slice(p, keep, cell, (height * slice).max(cell * 3.0), reach, floor) else { continue };
        let share = got.1;
        if best.as_ref().is_none_or(|b| share > b.1) {
            best = Some(got);
        }
        if share > 0.6 {
            break;
        }
    }
    best.map(|b| b.0).unwrap_or_default()
}

fn fill_slice(p: &[P], keep: &[bool], cell: f32, top: f32, reach: f32, floor: f32) -> Option<(Vec<[f32; 2]>, f64)> {
    let low: Vec<[f32; 2]> = p.iter().zip(keep).filter(|(q, k)| **k && q[2] <= top).map(|(q, _)| [q[0], q[1]]).collect();
    if low.len() < 20 {
        return None;
    }
    let min = low.iter().fold([f32::INFINITY; 2], |m, q| [m[0].min(q[0]), m[1].min(q[1])]);
    let max = low.iter().fold([f32::NEG_INFINITY; 2], |m, q| [m[0].max(q[0]), m[1].max(q[1])]);
    let wide = (max[0] - min[0]).max(max[1] - min[1]);
    if wide / cell > 1500.0 {
        return fill_slice(p, keep, cell * 2.0, top, reach, floor);
    }
    let more = ((reach * wide / cell / 2.0).round() as usize).max(4);
    let pad = more + 3;
    let w = ((max[0] - min[0]) / cell).ceil() as usize + 2 * pad;
    let h = ((max[1] - min[1]) / cell).ceil() as usize + 2 * pad;
    let at = |q: &[f32; 2]| (((q[1] - min[1]) / cell) as usize + pad) * w + ((q[0] - min[0]) / cell) as usize + pad;
    let mut grid = vec![false; w * h];
    low.iter().for_each(|q| grid[at(q)] = true);
    let spread = |g: &[bool], to: bool| -> Vec<bool> {
        let mut o = g.to_vec();
        for y in 1..h - 1 {
            for i in y * w + 1..y * w + w - 1 {
                if g[i] != to && (g[i - 1] == to || g[i + 1] == to || g[i - w] == to || g[i + w] == to) {
                    o[i] = to;
                }
            }
        }
        o
    };
    // Close gaps in the ring, fill what it surrounds, then undo the growth and one cell more,
    // so the underside doesn't stick out past the object.
    for _ in 0..more {
        grid = spread(&grid, true);
    }
    let mut outside = vec![false; w * h];
    outside[0] = true;
    let mut stack = vec![0usize];
    while let Some(i) = stack.pop() {
        let x = i % w;
        for j in [(x > 0).then(|| i - 1), (x + 1 < w).then_some(i + 1), i.checked_sub(w), (i + w < w * h).then_some(i + w)].into_iter().flatten() {
            if !outside[j] && !grid[j] {
                outside[j] = true;
                stack.push(j);
            }
        }
    }
    grid = outside.iter().map(|v| !v).collect();
    for _ in 0..=more {
        grid = spread(&grid, false);
    }
    let area = grid.iter().filter(|v| **v).count();
    if area == 0 {
        return None;
    }
    let share = area as f64 * (cell as f64).powi(2) / hull_area(low).max(1e-12);
    let mut table = vec![0u8; w * h];
    for (q, _) in p.iter().zip(keep).filter(|(q, k)| !**k && q[2].abs() <= floor && q[0] >= min[0] && q[1] >= min[1] && q[0] <= max[0] && q[1] <= max[1]) {
        let t = &mut table[at(&[q[0], q[1]])];
        *t = (*t + 1).min(2);
    }
    let bare: Vec<bool> = grid.iter().zip(&table).map(|(g, t)| *g && *t < 2).collect();
    // Nearly all of it seen as table: then the seen points are noise, not evidence.
    if bare.iter().filter(|v| **v).count() as f64 > area as f64 * 0.15 {
        grid = bare;
    }
    let xy: Vec<[f32; 2]> = (0..w * h).filter(|i| grid[*i]).map(|i| [min[0] + ((i % w) as f32 - pad as f32 + 0.5) * cell, min[1] + ((i / w) as f32 - pad as f32 + 0.5) * cell]).collect();
    (xy.len() >= 12).then_some((xy, share))
}

fn hull_area(mut s: Vec<[f32; 2]>) -> f64 {
    s.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let turn = |a: &[f32; 2], b: &[f32; 2], c: &[f32; 2]| (b[0] - a[0]) as f64 * (c[1] - a[1]) as f64 - (b[1] - a[1]) as f64 * (c[0] - a[0]) as f64;
    let half = |it: &mut dyn Iterator<Item = &[f32; 2]>| {
        let mut o: Vec<[f32; 2]> = vec![];
        for q in it {
            while o.len() > 1 && turn(&o[o.len() - 2], &o[o.len() - 1], q) <= 0.0 {
                o.pop();
            }
            o.push(*q);
        }
        o.pop();
        o
    };
    let mut hull = half(&mut s.iter());
    hull.extend(half(&mut s.iter().rev()));
    (0..hull.len()).map(|i| { let (a, b) = (hull[i], hull[(i + 1) % hull.len()]); a[0] as f64 * b[1] as f64 - b[0] as f64 * a[1] as f64 }).sum::<f64>().abs() / 2.0
}
