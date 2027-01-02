//! Where each photo was taken, and the points they share: photos join one at a time.
//!
//! The order of work follows the published design notes of Spirula Studio's SfM module
//! (which follow COLMAP): the best placed photo first and ranked again after each one, votes
//! for what a feature is, points from all photos that see them, a small solve after every
//! photo and a full one as the model grows, and a way back for photos that turn out wrong.
//! Written from those notes; no code of theirs (GPL) is in here. The least-squares solvers
//! are WebSfM's (MIT).
use crate::essential;
use crate::job::{Job, Snapshot};
use crate::math::*;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

/// One photo as the solver sees it, in the pixels its features were found in.
#[derive(Clone)]
pub struct Shot {
    pub name: String,
    pub w: f64,
    pub h: f64,
    /// Photos with the same number share a lens.
    pub lens: usize,
    pub focal: f64,
    pub focal_known: bool,
    pub features: Vec<[f32; 2]>,
    pub colors: Vec<[u8; 3]>,
}

/// Matches between two photos that agree on one view geometry.
#[derive(Clone, Debug)]
pub struct Pair {
    pub a: usize,
    pub b: usize,
    pub matches: Vec<[u32; 2]>,
    /// Share of the matches that one flat plane explains.
    pub flat: f64,
    /// Too few to make points with, but good enough to vote.
    pub weak: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Lens {
    pub f: f64,
    pub cx: f64,
    pub cy: f64,
    pub k: [f64; 3],
}
impl Lens {
    /// From the bent picture to where a straight lens would show it.
    pub fn straight(&self, x: f64, y: f64) -> [f64; 2] {
        let (xd, yd) = ((x - self.cx) / self.f, (y - self.cy) / self.f);
        let rd = (xd * xd + yd * yd).sqrt();
        if self.k == [0.0; 3] || rd < 1e-12 {
            return [x, y];
        }
        let mut r = rd;
        for _ in 0..12 {
            let q = r * r;
            let g = r * (1.0 + q * (self.k[0] + q * (self.k[1] + q * self.k[2]))) - rd;
            let d = 1.0 + q * (3.0 * self.k[0] + q * (5.0 * self.k[1] + q * 7.0 * self.k[2]));
            if d < 0.1 {
                break;
            }
            r -= g / d;
            if g.abs() < 1e-12 {
                break;
            }
        }
        let s = r / rd;
        [self.f * xd * s + self.cx, self.f * yd * s + self.cy]
    }
    /// How much a point at this squared distance from the middle moves outwards.
    #[inline(always)]
    pub fn bend(&self, r2: f64) -> f64 {
        1.0 + r2 * (self.k[0] + r2 * (self.k[1] + r2 * self.k[2]))
    }
    pub fn scaled(&self, s: f64) -> Lens {
        Lens { f: self.f * s, cx: (self.cx + 0.5) * s - 0.5, cy: (self.cy + 0.5) * s - 0.5, k: self.k }
    }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Pose {
    pub r: M3,
    pub t: V3,
}
impl Pose {
    pub fn center(&self) -> V3 {
        scale(&tmul(&self.r, &self.t), -1.0)
    }
}

#[derive(Clone, Default)]
pub struct Point {
    pub at: V3,
    /// (photo, feature). Empty = given up.
    pub views: Vec<(u32, u32)>,
}

pub struct Model {
    pub poses: Vec<Option<Pose>>,
    pub lenses: Vec<Lens>,
    pub points: Vec<Point>,
    pub colors: Vec<[u8; 3]>,
    /// Typical distance, in pixels, between a point and where photos saw it.
    pub error: f64,
}
impl Model {
    pub fn placed(&self) -> usize {
        self.poses.iter().flatten().count()
    }
}

const MIN_FIT: usize = 15; // photos hold on to at least this many points
const MIN_SHARE: f64 = 0.25; // of the points the pose could see
const TRIES: u32 = 3;
const WINDOW: usize = 6; // photos the small solve moves
const GATE: f64 = 4.0; // px between a point and where a photo saw it
const MIN_ANGLE: f64 = 1.5; // degrees between lines of sight

// ── Which feature in one photo is which in the others ───────────────────────────
struct Links {
    /// Per photo: where feature f's partners start.
    start: Vec<Vec<u32>>,
    to: Vec<Vec<(u32, u32, bool)>>,
    near: Vec<Vec<u32>>,
}
impl Links {
    fn new(shots: &[Shot], pairs: &[Pair]) -> Links {
        let n = shots.len();
        let mut start: Vec<Vec<u32>> = shots.iter().map(|s| vec![0; s.features.len() + 1]).collect();
        let mut near = vec![HashSet::new(); n];
        for p in pairs {
            near[p.a].insert(p.b as u32);
            near[p.b].insert(p.a as u32);
            for [i, j] in &p.matches {
                start[p.a][*i as usize + 1] += 1;
                start[p.b][*j as usize + 1] += 1;
            }
        }
        for s in &mut start {
            for i in 1..s.len() {
                s[i] += s[i - 1];
            }
        }
        let mut at = start.clone();
        let mut to: Vec<Vec<(u32, u32, bool)>> = start.iter().map(|s| vec![(0, 0, false); *s.last().unwrap() as usize]).collect();
        for p in pairs {
            for [i, j] in &p.matches {
                for (x, f, y, g) in [(p.a, *i, p.b, *j), (p.b, *j, p.a, *i)] {
                    let k = &mut at[x][f as usize];
                    to[x][*k as usize] = (y as u32, g, p.weak);
                    *k += 1;
                }
            }
        }
        let near = near.into_iter().map(|s| { let mut v: Vec<u32> = s.into_iter().collect(); v.sort_unstable(); v }).collect();
        Links { start, to, near }
    }
    #[inline(always)]
    fn of(&self, photo: usize, feature: usize) -> &[(u32, u32, bool)] {
        &self.to[photo][self.start[photo][feature] as usize..self.start[photo][feature + 1] as usize]
    }
}

// ── A point from all the photos that see it, some of them wrong ─────────────────
#[derive(Clone, Copy)]
struct Sight {
    photo: u32,
    feature: u32,
    pose: Pose,
    lens: Lens,
    x: [f64; 2],
}
#[inline(always)]
fn off_by(pose: &Pose, lens: &Lens, p: &V3, x: &[f64; 2]) -> f64 {
    let q = add(&mul(&pose.r, p), &pose.t);
    if q[2] <= 1e-9 {
        return f64::INFINITY;
    }
    (lens.f * q[0] / q[2] + lens.cx - x[0]).hypot(lens.f * q[1] / q[2] + lens.cy - x[1])
}
fn between(ca: &V3, da: &V3, cb: &V3, db: &V3) -> Option<V3> {
    let w = sub(cb, ca);
    let d = dot(da, db);
    let (wa, wb) = (dot(&w, da), dot(&w, db));
    let den = 1.0 - d * d;
    if den < 1e-12 {
        return None;
    }
    let (s, t) = ((wa - d * wb) / den, (d * wa - wb) / den);
    (s > 0.0 && t > 0.0).then(|| scale(&add(&add(ca, &scale(da, s)), &add(cb, &scale(db, t))), 0.5))
}
fn polish(at: V3, views: &[Sight]) -> Option<V3> {
    let mut p = at;
    for _ in 0..4 {
        let (mut h, mut g) = ([[0.0; 3]; 3], [0.0; 3]);
        for v in views {
            let q = add(&mul(&v.pose.r, &p), &v.pose.t);
            if q[2] <= 1e-9 {
                return None;
            }
            let (px, py) = (q[0] / q[2], q[1] / q[2]);
            let (ru, rv) = (v.lens.f * px + v.lens.cx - v.x[0], v.lens.f * py + v.lens.cy - v.x[1]);
            let r = &v.pose.r;
            let ju: V3 = std::array::from_fn(|k| v.lens.f * (r[0][k] - px * r[2][k]) / q[2]);
            let jv: V3 = std::array::from_fn(|k| v.lens.f * (r[1][k] - py * r[2][k]) / q[2]);
            for a in 0..3 {
                g[a] += ju[a] * ru + jv[a] * rv;
                for b in 0..3 {
                    h[a][b] += ju[a] * ju[b] + jv[a] * jv[b];
                }
            }
        }
        let Some(d) = solve3(&h, &g) else { break };
        p = sub(&p, &d);
        if !p.iter().all(|v| v.is_finite()) {
            return None;
        }
    }
    Some(p)
}
/// `views`, the first one new. Every pair wide enough proposes a point; the proposal most
/// views agree on wins, and those views settle it.
fn point_from(views: &[Sight], gate: f64, wide: f64) -> Option<(V3, Vec<Sight>)> {
    let rays: Vec<(V3, V3)> = views
        .iter()
        .map(|v| (v.pose.center(), unit(&tmul(&v.pose.r, &[(v.x[0] - v.lens.cx) / v.lens.f, (v.x[1] - v.lens.cy) / v.lens.f, 1.0]))))
        .collect();
    // A long list is mostly neighbors saying the same thing.
    let some: Vec<usize> = if views.len() > 8 { std::iter::once(0).chain((0..7).map(|k| 1 + k * (views.len() - 1) / 7)).collect() } else { (0..views.len()).collect() };
    let mut best: Option<(V3, Vec<Sight>, f64)> = None;
    for (n, &a) in some.iter().enumerate() {
        for &b in &some[n + 1..] {
            if dot(&rays[a].1, &rays[b].1) > wide {
                continue;
            }
            let Some(at) = between(&rays[a].0, &rays[a].1, &rays[b].0, &rays[b].1) else { continue };
            if off_by(&views[a].pose, &views[a].lens, &at, &views[a].x) > gate || off_by(&views[b].pose, &views[b].lens, &at, &views[b].x) > gate {
                continue;
            }
            let mut sum = 0.0;
            let fit: Vec<Sight> = views
                .iter()
                .filter(|v| {
                    let e = off_by(&v.pose, &v.lens, &at, &v.x);
                    if e <= gate {
                        sum += e;
                    }
                    e <= gate
                })
                .copied()
                .collect();
            if best.as_ref().is_none_or(|x| fit.len() > x.1.len() || (fit.len() == x.1.len() && sum < x.2)) {
                best = Some((at, fit, sum));
            }
        }
    }
    let (at, fit, _) = best?;
    let at = polish(at, &fit)?;
    let fit: Vec<Sight> = fit.into_iter().filter(|v| off_by(&v.pose, &v.lens, &at, &v.x) <= gate).collect();
    if fit.len() < 2 || !wide_enough(&at, fit.iter().map(|v| v.pose.center()), wide) {
        return None;
    }
    Some((at, fit))
}
/// Seen from two directions far enough apart?
fn wide_enough(at: &V3, centers: impl Iterator<Item = V3>, wide: f64) -> bool {
    let dirs: Vec<V3> = centers.map(|c| unit(&sub(at, &c))).collect();
    dirs.iter().enumerate().any(|(i, p)| dirs[i + 1..].iter().any(|q| dot(p, q) < wide))
}

/// How well known points cover a photo: on grids from 2 × 2 to 64 × 64, filled cells of the
/// finer grids count more. Points all over a photo make a sharp pose; as many in a corner don't.
fn spread(features: &[[f32; 2]], w: f64, h: f64) -> f64 {
    let mut score = 0.0;
    let mut seen = [0u64; 64];
    for l in (1..=6u32).rev() {
        let n = 1usize << l;
        seen = [0; 64];
        let mut filled = 0;
        for f in features {
            let x = ((f[0] as f64 / w * n as f64) as usize).min(n - 1);
            let y = ((f[1] as f64 / h * n as f64) as usize).min(n - 1);
            if seen[y] >> x & 1 == 0 {
                seen[y] |= 1 << x;
                filled += 1;
            }
        }
        score += (filled * n * n) as f64;
    }
    let _ = seen;
    score
}

struct Seen {
    points: Vec<u32>,
    features: Vec<u32>,
    score: f64,
}
struct Waiting {
    seen: Option<Seen>,
    tries: u32,
    tried_at: f64,
    asked: usize,
}
impl Waiting {
    fn new() -> Waiting {
        Waiting { seen: None, tries: 0, tried_at: 0.0, asked: 0 }
    }
}
enum Found {
    Join(u32, u32, u32),
    New(V3, Vec<Sight>),
}

/// A lens that bends the corners over, or a focal length that runs away, is no lens.
fn sane(old: &Lens, l: &Lens, s: &Shot) -> bool {
    let r = (s.w / 2.0).hypot(s.h / 2.0) / l.f;
    (0.5..2.0).contains(&(l.f / old.f)) && l.k[0].abs() < 1.5 && (0.25..8.0).contains(&(l.f / s.w.max(s.h))) && (0..=8).all(|q| {
        let r2 = (r * q as f64 / 8.0).powi(2);
        1.0 + r2 * (3.0 * l.k[0] + r2 * (5.0 * l.k[1] + r2 * 7.0 * l.k[2])) > 0.2
    })
}

struct Grower<'a> {
    /// All photos were placed at once, so they are fitted that way too.
    at_once: bool,
    gpu: Option<&'a crate::gpu::Gpu>,
    shots: &'a [Shot],
    pairs: &'a [Pair],
    links: &'a Links,
    job: &'a Job,
    poses: Vec<Option<Pose>>,
    lenses: Vec<Lens>,
    /// Features as a straight lens would show them.
    straight: Vec<Vec<[f64; 2]>>,
    points: Vec<Point>,
    point_of: Vec<Vec<i32>>,
    live: usize,
    /// Orientations are mixed within a lens, so its middle can't be solved for.
    mixed: bool,
    settled: (usize, usize),
    error: f64,
    solving: f64,
}

/// Everything the photos can be placed by. `Err` when nothing starts.
pub fn place(shots: &[Shot], pairs: &[Pair], job: &Job) -> anyhow::Result<Model> {
    let links = Links::new(shots, pairs);
    let seeds = seeds(shots, pairs, &links, job)?;
    if seeds.is_empty() {
        return Err(crate::job::trouble("no-cameras", "no two photos show the object from different sides"));
    }
    let mut best: Option<Model> = None;
    let mut used: HashSet<usize> = HashSet::new();
    let mut tried = 0;
    for s in &seeds {
        if tried >= 3 || (used.contains(&s.a) && used.contains(&s.b)) {
            continue;
        }
        tried += 1;
        job.check()?;
        job.log(format!("Starting from {} and {}: {} points, {:.1}° apart", shots[s.a].name, shots[s.b].name, s.points.len(), s.angle));
        let mut g = Grower::new(shots, pairs, &links, job);
        g.start(s);
        g.grow()?;
        let m = g.finish();
        job.log(format!("{} of {} photos placed, {} points, {:.2} px off", m.placed(), shots.len(), m.points.len(), m.error));
        used.extend(m.poses.iter().enumerate().filter(|(_, p)| p.is_some()).map(|(i, _)| i));
        if best.as_ref().is_none_or(|b| m.placed() > b.placed()) {
            best = Some(m);
        }
        if best.as_ref().unwrap().placed() * 10 >= shots.len() * 7 {
            break;
        }
    }
    let best = best.unwrap();
    if best.placed() < 3 {
        return Err(crate::job::trouble("no-cameras", format!("{} of {} photos", best.placed(), shots.len())));
    }
    Ok(best)
}

/// Goes on from photos that were placed all at once: the full lens, more points, and the
/// photos that were left out, one at a time.
pub fn go_on(gpu: Option<&crate::gpu::Gpu>, shots: &[Shot], pairs: &[Pair], poses: Vec<Option<Pose>>, lenses: Vec<Lens>, points: Vec<Point>, job: &Job) -> anyhow::Result<Model> {
    let links = Links::new(shots, pairs);
    let mut g = Grower::new(shots, pairs, &links, job);
    (g.poses, g.lenses) = (poses, lenses);
    (g.at_once, g.gpu) = (true, gpu);
    let (of, all) = (&g.lenses, shots);
    g.straight.par_iter_mut().enumerate().for_each(|(i, s)| {
        for (x, f) in s.iter_mut().zip(&all[i].features) {
            *x = of[i].straight(f[0] as f64, f[1] as f64);
        }
    });
    for p in points {
        g.add_point(p.at, p.views.into_iter());
    }
    g.report();
    g.settle(1);
    if g.placed() < shots.len() {
        g.grow()?;
    }
    Ok(g.finish())
}

// ── The two photos to start from ────────────────────────────────────────────────
struct Seed {
    a: usize,
    b: usize,
    pose: Pose,
    points: Vec<(V3, [u32; 2])>,
    angle: f64,
    score: f64,
}
fn first_lens(s: &Shot) -> Lens {
    Lens { f: s.focal * s.w.max(s.h), cx: s.w / 2.0, cy: s.h / 2.0, k: [0.0; 3] }
}
fn seeds(shots: &[Shot], pairs: &[Pair], links: &Links, job: &Job) -> anyhow::Result<Vec<Seed>> {
    // Pairs with many matches are often the ones that hardly moved, so a wide net is cast.
    let mut order: Vec<&Pair> = pairs.iter().filter(|p| !p.weak && p.matches.len() >= 24).collect();
    order.sort_by_key(|p| std::cmp::Reverse(p.matches.len()));
    order.truncate(240);
    let mut out: Vec<Seed> = order
        .par_iter()
        .filter_map(|p| {
            if job.cancelled() {
                return None;
            }
            let (ka, kb) = (first_lens(&shots[p.a]), first_lens(&shots[p.b]));
            let ray = |k: &Lens, f: &[f32; 2]| [(f[0] as f64 - k.cx) / k.f, (f[1] as f64 - k.cy) / k.f];
            let a: Vec<[f64; 2]> = p.matches.iter().map(|m| ray(&ka, &shots[p.a].features[m[0] as usize])).collect();
            let b: Vec<[f64; 2]> = p.matches.iter().map(|m| ray(&kb, &shots[p.b].features[m[1] as usize])).collect();
            let gate = 3.0 / ((ka.f + kb.f) / 2.0);
            let (e, _) = essential::search(&a, &b, gate, 200)?;
            let first = Pose { r: I3, t: [0.0; 3] };
            let read = |(r, t): (M3, V3)| {
                let second = Pose { r, t };
                let c = second.center();
                let mut angles = vec![];
                let mut points = vec![];
                for (i, m) in p.matches.iter().enumerate() {
                    let da = unit(&[a[i][0], a[i][1], 1.0]);
                    let db = unit(&tmul(&r, &[b[i][0], b[i][1], 1.0]));
                    let Some(at) = between(&[0.0; 3], &da, &c, &db) else { continue };
                    let (xa, xb) = (shots[p.a].features[m[0] as usize].map(|v| v as f64), shots[p.b].features[m[1] as usize].map(|v| v as f64));
                    if off_by(&first, &ka, &at, &xa) > GATE || off_by(&second, &kb, &at, &xb) > GATE {
                        continue;
                    }
                    let angle = dot(&da, &db).clamp(-1.0, 1.0).acos().to_degrees();
                    if angle < MIN_ANGLE {
                        continue;
                    }
                    angles.push(angle);
                    points.push((at, *m));
                }
                (second, points, median(angles))
            };
            let (pose, points, angle) = essential::poses(&e).into_iter().map(read).max_by_key(|x| x.1.len())?;
            if points.len() < 20 || angle < 2.0 {
                return None;
            }
            // Good seeds move enough to measure, not so much that little matches, and their
            // points are known to other photos.
            let known = points.iter().filter(|(_, m)| links.of(p.a, m[0] as usize).len() >= 2).count();
            let turn = if angle < 14.0 { angle / 14.0 } else if angle > 45.0 { 45.0 / angle } else { 1.0 };
            let flat = 1.0 - 0.6 * ((p.flat - 0.6) / 0.4).clamp(0.0, 1.0);
            let score = (known as f64 + 0.2 * points.len() as f64).min(1200.0) * turn * flat;
            Some(Seed { a: p.a, b: p.b, pose, points, angle, score })
        })
        .collect();
    job.check()?;
    out.sort_by(|x, y| y.score.total_cmp(&x.score).then((x.a, x.b).cmp(&(y.a, y.b))));
    Ok(out)
}

impl<'a> Grower<'a> {
    fn new(shots: &'a [Shot], pairs: &'a [Pair], links: &'a Links, job: &'a Job) -> Self {
        let mut shapes: HashMap<usize, bool> = HashMap::new();
        let mixed = shots.iter().any(|s| *shapes.entry(s.lens).or_insert(s.w > s.h) != (s.w > s.h));
        Grower {
            at_once: false,
            gpu: None,
            shots,
            pairs,
            links,
            job,
            poses: vec![None; shots.len()],
            lenses: shots.iter().map(first_lens).collect(),
            straight: shots.iter().map(|s| s.features.iter().map(|f| [f[0] as f64, f[1] as f64]).collect()).collect(),
            points: vec![],
            point_of: shots.iter().map(|s| vec![-1; s.features.len()]).collect(),
            live: 0,
            mixed,
            settled: (2, 1),
            error: 0.0,
            solving: 0.0,
        }
    }
    fn placed(&self) -> usize {
        self.poses.iter().flatten().count()
    }
    fn add_point(&mut self, at: V3, views: impl Iterator<Item = (u32, u32)>) {
        let id = self.points.len() as i32;
        let views: Vec<(u32, u32)> = views.filter(|(i, f)| self.point_of[*i as usize][*f as usize] < 0).collect();
        if views.len() < 2 {
            return;
        }
        for (i, f) in &views {
            self.point_of[*i as usize][*f as usize] = id;
        }
        self.points.push(Point { at, views });
        self.live += 1;
    }
    fn add_view(&mut self, p: u32, i: u32, f: u32) -> bool {
        let point = &mut self.points[p as usize];
        if point.views.is_empty() || self.point_of[i as usize][f as usize] >= 0 || point.views.iter().any(|v| v.0 == i) {
            return false;
        }
        point.views.push((i, f));
        self.point_of[i as usize][f as usize] = p as i32;
        true
    }
    fn drop_point(&mut self, p: usize) {
        for (i, f) in std::mem::take(&mut self.points[p].views) {
            self.point_of[i as usize][f as usize] = -1;
        }
        self.live -= 1;
    }
    fn start(&mut self, s: &Seed) {
        self.poses[s.a] = Some(Pose { r: I3, t: [0.0; 3] });
        self.poses[s.b] = Some(s.pose);
        for (at, m) in &s.points {
            self.add_point(*at, [(s.a as u32, m[0]), (s.b as u32, m[1])].into_iter());
        }
        self.solve(None, 0, 20);
        self.clean(GATE);
        self.settled = (2, self.live.max(1));
    }

    /// A photo's features with the point each stands for. Photos that know the feature
    /// vote; a tie between two points says nothing.
    fn seen(&self, i: usize) -> Seen {
        let mut claim: HashMap<u32, (u32, f32, bool)> = HashMap::new();
        let mut votes: Vec<(u32, f32)> = vec![];
        for f in 0..self.straight[i].len() {
            votes.clear();
            for (o, g, weak) in self.links.of(i, f) {
                if self.poses[*o as usize].is_none() {
                    continue;
                }
                let p = self.point_of[*o as usize][*g as usize];
                if p < 0 {
                    continue;
                }
                let w = if *weak { 0.5 } else { 1.0 };
                match votes.iter_mut().find(|v| v.0 == p as u32) {
                    Some(v) => v.1 += w,
                    None => votes.push((p as u32, w)),
                }
            }
            let Some(best) = votes.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0))) else { continue };
            if votes.iter().any(|v| v.0 != best.0 && v.1 == best.1) {
                continue;
            }
            // One point is seen once in a photo: the feature more photos vouch for has it.
            claim
                .entry(best.0)
                .and_modify(|c| {
                    if best.1 > c.1 {
                        *c = (f as u32, best.1, true)
                    } else if best.1 == c.1 {
                        c.2 = false
                    }
                })
                .or_insert((f as u32, best.1, true));
        }
        let mut got: Vec<(u32, u32)> = claim.into_iter().filter(|(_, c)| c.2).map(|(p, c)| (p, c.0)).collect();
        got.sort_unstable();
        let at: Vec<[f32; 2]> = got.iter().map(|g| self.shots[i].features[g.1 as usize]).collect();
        Seen { score: spread(&at, self.shots[i].w, self.shots[i].h), points: got.iter().map(|g| g.0).collect(), features: got.iter().map(|g| g.1).collect() }
    }

    /// The free features of a placed photo: joined to a point that fits, or a new point.
    fn look_for_points(&self, i: usize) -> Vec<Found> {
        let Some(pose) = self.poses[i] else { return vec![] };
        let lens = self.lenses[i];
        let wide = MIN_ANGLE.to_radians().cos();
        (0..self.straight[i].len())
            .into_par_iter()
            .with_min_len(256)
            .filter_map(|f| {
                if self.point_of[i][f] >= 0 {
                    return None;
                }
                let links = self.links.of(i, f);
                if links.is_empty() {
                    return None;
                }
                let x = self.straight[i][f];
                let mut near: Option<(u32, f64)> = None;
                let mut views = vec![Sight { photo: i as u32, feature: f as u32, pose, lens, x }];
                for (o, g, weak) in links {
                    let Some(other) = self.poses[*o as usize] else { continue };
                    if *weak {
                        continue;
                    }
                    let p = self.point_of[*o as usize][*g as usize];
                    if p >= 0 {
                        let point = &self.points[p as usize];
                        if point.views.iter().any(|v| v.0 == i as u32) {
                            continue;
                        }
                        let e = off_by(&pose, &lens, &point.at, &x);
                        if e < near.map_or(GATE, |n| n.1) {
                            near = Some((p as u32, e));
                        }
                    } else if !views.iter().any(|v| v.photo == *o) {
                        views.push(Sight { photo: *o, feature: *g, pose: other, lens: self.lenses[*o as usize], x: self.straight[*o as usize][*g as usize] });
                    }
                }
                if let Some((p, _)) = near {
                    return Some(Found::Join(p, i as u32, f as u32));
                }
                if views.len() < 2 {
                    return None;
                }
                point_from(&views, GATE, wide).map(|(at, v)| Found::New(at, v))
            })
            .collect()
    }
    fn take_in(&mut self, found: Vec<Found>) -> (usize, usize) {
        let (mut joined, mut made) = (0, 0);
        for f in found {
            match f {
                Found::Join(p, i, k) => joined += self.add_view(p, i, k) as usize,
                Found::New(at, views) => {
                    let before = self.live;
                    self.add_point(at, views.iter().map(|v| (v.photo, v.feature)));
                    made += self.live - before;
                }
            }
        }
        (joined, made)
    }

    // ── Solving ─────────────────────────────────────────────────────────────────

    /// Which parts of the lens the model can tell by now.
    fn lens_terms(&self) -> u32 {
        let cams = self.placed();
        if cams < 3 {
            return 0;
        }
        let mut terms = 0;
        let known = self.poses.iter().zip(self.shots).filter(|(p, _)| p.is_some()).all(|(_, s)| s.focal_known);
        if !known || cams >= 5 {
            terms |= 1;
        }
        let (mut many, mut obs) = (0, 0);
        for p in &self.points {
            many += (p.views.len() >= 3) as usize;
            obs += p.views.len();
        }
        if cams >= 6 && (many as f64 >= 0.15 * self.live as f64 || many >= 200) {
            terms |= 4;
            if cams >= 8 && obs >= 10_000 {
                terms |= 8;
            }
            if cams >= 10 && obs >= 10_000 && !self.mixed {
                terms |= 2;
            }
            if cams >= 20 && obs >= 30_000 {
                terms |= 16;
            }
        }
        terms
    }

    /// Least squares over poses, points and (with `terms`) the lens. `around`: only the
    /// poses of these photos move, and only what they see counts.
    fn solve(&mut self, around: Option<&[usize]>, terms: u32, rounds: u32) {
        let t0 = std::time::Instant::now();
        if self.at_once && around.is_none() {
            self.fit(terms, rounds as usize);
            self.solving += t0.elapsed().as_secs_f64();
            return;
        }
        let mut slot = vec![-1i32; self.shots.len()];
        let mut cams: Vec<usize> = vec![];
        let mut pts: Vec<usize> = vec![];
        let moving: HashSet<usize> = around.map(|a| a.iter().copied().collect()).unwrap_or_default();
        for (k, p) in self.points.iter().enumerate() {
            if p.views.len() < 2 || (around.is_some() && !p.views.iter().any(|v| moving.contains(&(v.0 as usize)))) {
                continue;
            }
            pts.push(k);
            for v in &p.views {
                let i = v.0 as usize;
                if slot[i] < 0 {
                    slot[i] = cams.len() as i32;
                    cams.push(i);
                }
            }
        }
        if cams.len() < 2 || pts.len() < 8 {
            return;
        }
        let mut poses = Vec::with_capacity(cams.len() * 12);
        let mut k4 = Vec::with_capacity(cams.len() * 4);
        let mut bend = Vec::with_capacity(cams.len() * 5);
        let mut group = Vec::with_capacity(cams.len());
        let mut fixed = vec![];
        for &i in &cams {
            let p = self.poses[i].expect("only placed photos see points");
            poses.extend(p.r.iter().flatten().copied().chain(p.t));
            let l = self.lenses[i];
            k4.extend([l.f, l.f, l.cx, l.cy]);
            bend.extend([0.0, l.k[0], l.k[1], l.k[2], 0.0]);
            group.push(self.shots[i].lens as i32);
            if around.is_some() {
                fixed.push(!moving.contains(&i) as u8);
            }
        }
        // All free: hold the first pose, or the whole model drifts.
        let (mut at, mut index, mut px) = (Vec::with_capacity(pts.len() * 3), vec![], vec![]);
        for (n, &k) in pts.iter().enumerate() {
            let p = &self.points[k];
            at.extend(p.at);
            for (i, f) in &p.views {
                index.extend([slot[*i as usize] as u32, n as u32]);
                px.extend(self.shots[*i as usize].features[*f as usize]);
            }
        }
        let weight = vec![1.0f32; px.len()];
        let out = reconstruction::bundle_adjust(&poses, &k4, &at, &index, &px, &weight, &[], &[], &[], rounds, &group, terms, &[], &fixed, &bend);
        let (nc, np) = (cams.len(), pts.len());
        if out.len() < nc * 20 + np * 3 + 2 || !out[..nc * 20 + np * 3 + 2].iter().all(|v| v.is_finite()) {
            return;
        }
        for (c, &i) in cams.iter().enumerate() {
            let p = &out[c * 12..c * 12 + 12];
            self.poses[i] = Some(Pose { r: std::array::from_fn(|r| std::array::from_fn(|k| p[r * 3 + k])), t: [p[9], p[10], p[11]] });
        }
        for (n, &k) in pts.iter().enumerate() {
            let p = &out[nc * 12 + n * 3..];
            self.points[k].at = [p[0], p[1], p[2]];
        }
        if around.is_none() {
            self.error = out[nc * 20 + np * 3 + 1];
        }
        if terms != 0 {
            // One lens for all its photos, the ones still waiting included.
            let mut change: HashMap<usize, (f64, f64, f64, [f64; 3])> = HashMap::new();
            for (c, &i) in cams.iter().enumerate() {
                let k = &out[nc * 12 + np * 3 + c * 8..];
                let l = self.lenses[i];
                change.entry(self.shots[i].lens).or_insert((k[0] / l.f, k[2] - l.cx, k[3] - l.cy, [k[4], k[5], k[6]]));
            }
            let lenses: Vec<Lens> = self.shots.iter().zip(&self.lenses).map(|(s, l)| change.get(&s.lens).map_or(*l, |(f, dx, dy, k)| Lens { f: l.f * f, cx: l.cx + dx, cy: l.cy + dy, k: *k })).collect();
            if self.shots.iter().zip(&self.lenses).zip(&lenses).all(|((s, old), l)| !change.contains_key(&s.lens) || sane(old, l, s)) {
                self.lenses = lenses;
                self.straighten();
            }
        }
        self.solving += t0.elapsed().as_secs_f64();
    }

    /// The same with FlashSfM's solver, which goes on from a good start.
    fn fit(&mut self, terms: u32, rounds: usize) {
        use crate::flash::bundle::{self, Cameras, How, Tracks};
        let mut lists: Vec<(usize, Vec<(u32, u32)>)> = self.points.iter().enumerate().filter(|p| p.1.views.len() > 1).map(|(k, p)| (k, p.views.clone())).collect();
        if lists.len() < 8 {
            return;
        }
        lists.iter_mut().for_each(|l| l.1.sort_unstable());
        lists.sort_by_key(|l| (std::cmp::Reverse(l.1.len()), l.0));
        let mut tr = Tracks { start: vec![0], ..Default::default() };
        for (_, views) in &lists {
            for (i, f) in views {
                tr.photo.push(*i);
                tr.feature.push(*f);
                tr.xy.push(self.shots[*i as usize].features[*f as usize].map(|v| v as f64));
            }
            tr.start.push(tr.photo.len());
        }
        let mut names: Vec<usize> = self.shots.iter().map(|s| s.lens).collect();
        names.sort_unstable();
        names.dedup();
        let of: Vec<usize> = self.shots.iter().map(|s| names.binary_search(&s.lens).unwrap()).collect();
        // Everything about the size of 1, as the solver likes it.
        let centers: Vec<V3> = self.poses.iter().flatten().map(|p| p.center()).collect();
        let mid: V3 = std::array::from_fn(|k| median(centers.iter().map(|c| c[k]).collect()));
        let wide = median(centers.iter().map(|c| norm(&sub(c, &mid))).collect()).max(1e-12);
        let size: Vec<f64> = self.shots.iter().map(|s| s.w.max(s.h)).collect();
        let at = Cameras {
            r: self.poses.iter().map(|p| p.map_or(I3, |p| p.r)).collect(),
            c: self.poses.iter().map(|p| p.map_or([0.0; 3], |p| scale(&sub(&p.center(), &mid), 1.0 / wide))).collect(),
            lens: (0..names.len())
                .map(|l| {
                    let i = of.iter().position(|o| *o == l).unwrap();
                    let (k, s) = (self.lenses[i], &self.shots[i]);
                    [k.f / size[i], k.k[0], (k.cx - s.w / 2.0) / size[i], (k.cy - s.h / 2.0) / size[i], k.k[1], k.k[2]]
                })
                .collect(),
            of: of.clone(),
            mid: self.shots.iter().map(|s| [s.w / 2.0, s.h / 2.0]).collect(),
            size: size.clone(),
        };
        let x: Vec<V3> = lists.iter().map(|l| scale(&sub(&self.points[l.0].at, &mid), 1.0 / wide)).collect();
        let how = How { rounds, scale: 1.0, tolerance: 1e-4, damp: 1e-7, turns_fixed: false, lens: [terms & 1 != 0, terms & 4 != 0, terms & 2 != 0, terms & 2 != 0, terms & 8 != 0, terms & 16 != 0] };
        let (new, x, _) = bundle::adjust(self.gpu, &tr, &at, &x, &how);
        let lenses: Vec<Lens> = self.shots.iter().enumerate().map(|(i, s)| { let l = new.lens[of[i]]; Lens { f: l[0] * size[i], cx: s.w / 2.0 + l[2] * size[i], cy: s.h / 2.0 + l[3] * size[i], k: [l[1], l[4], l[5]] } }).collect();
        if !self.lenses.iter().zip(&lenses).zip(self.shots).all(|((old, l), s)| sane(old, l, s)) {
            return;
        }
        for (i, p) in self.poses.iter_mut().enumerate() {
            if p.is_some() {
                let c = add(&scale(&new.c[i], wide), &mid);
                *p = Some(Pose { r: new.r[i], t: scale(&mul(&new.r[i], &c), -1.0) });
            }
        }
        lists.iter().zip(&x).for_each(|(l, x)| self.points[l.0].at = add(&scale(x, wide), &mid));
        self.error = bundle::off(&tr, &new, &x);
        self.lenses = lenses;
        self.straighten();
    }
    /// Every detail where it would be without the bend of its lens.
    fn straighten(&mut self) {
        let (shots, lenses) = (self.shots, &self.lenses);
        self.straight.par_iter_mut().enumerate().for_each(|(i, s)| {
            for (x, f) in s.iter_mut().zip(&shots[i].features) {
                *x = lenses[i].straight(f[0] as f64, f[1] as f64);
            }
        });
    }

    /// Takes out what does not fit. → observations removed
    fn clean(&mut self, gate: f64) -> usize {
        let wide = MIN_ANGLE.to_radians().cos();
        let keep: Vec<Option<Vec<(u32, u32)>>> = self
            .points
            .par_iter()
            .map(|p| {
                if p.views.is_empty() {
                    return None;
                }
                let good: Vec<(u32, u32)> = p
                    .views
                    .iter()
                    .filter(|(i, f)| off_by(self.poses[*i as usize].as_ref().unwrap(), &self.lenses[*i as usize], &p.at, &self.straight[*i as usize][*f as usize]) <= gate)
                    .copied()
                    .collect();
                if good.len() < 2 || !wide_enough(&p.at, good.iter().map(|v| self.poses[v.0 as usize].unwrap().center()), wide) {
                    return Some(vec![]);
                }
                (good.len() < p.views.len()).then_some(good)
            })
            .collect();
        let mut gone = 0;
        for (k, good) in keep.into_iter().enumerate() {
            let Some(good) = good else { continue };
            if good.is_empty() {
                gone += self.points[k].views.len();
                self.drop_point(k);
                continue;
            }
            gone += self.points[k].views.len() - good.len();
            for (i, f) in std::mem::take(&mut self.points[k].views) {
                self.point_of[i as usize][f as usize] = -1;
            }
            for (i, f) in &good {
                self.point_of[*i as usize][*f as usize] = k as i32;
            }
            self.points[k].views = good;
        }
        gone
    }

    /// Two points that a match says are one, and that fit as one, become one.
    fn merge(&mut self) -> usize {
        let mut n = 0;
        for k in 0..self.points.len() {
            let views = self.points[k].views.clone();
            'views: for (i, f) in views {
                for (o, g, weak) in self.links.of(i as usize, f as usize) {
                    if *weak || self.poses[*o as usize].is_none() {
                        continue;
                    }
                    let q = self.point_of[*o as usize][*g as usize];
                    if q < 0 || q as usize == k {
                        continue;
                    }
                    let (a, b) = (&self.points[k], &self.points[q as usize]);
                    if a.views.is_empty() || a.views.iter().any(|v| b.views.iter().any(|w| w.0 == v.0)) {
                        continue;
                    }
                    let (na, nb) = (a.views.len() as f64, b.views.len() as f64);
                    let at = scale(&add(&scale(&a.at, na), &scale(&b.at, nb)), 1.0 / (na + nb));
                    let fits = a.views.iter().chain(&b.views).all(|(i, f)| off_by(self.poses[*i as usize].as_ref().unwrap(), &self.lenses[*i as usize], &at, &self.straight[*i as usize][*f as usize]) <= GATE);
                    if !fits {
                        continue;
                    }
                    let moved = std::mem::take(&mut self.points[q as usize].views);
                    self.live -= 1;
                    for (i, f) in moved {
                        self.point_of[i as usize][f as usize] = k as i32;
                        self.points[k].views.push((i, f));
                    }
                    self.points[k].at = at;
                    n += 1;
                    continue 'views;
                }
            }
        }
        n
    }

    fn take_out(&mut self, i: usize) {
        for f in 0..self.point_of[i].len() {
            let p = self.point_of[i][f];
            if p < 0 {
                continue;
            }
            self.point_of[i][f] = -1;
            self.points[p as usize].views.retain(|v| v.0 != i as u32);
            if self.points[p as usize].views.len() < 2 {
                self.drop_point(p as usize);
            }
        }
        self.poses[i] = None;
    }
    /// Photos the solved model hardly holds. They may come back with a better pose.
    fn drop_weak(&mut self) -> usize {
        let mut gone = 0;
        for i in 0..self.shots.len() {
            if self.poses[i].is_some() && self.placed() > 3 && self.point_of[i].iter().filter(|p| **p >= 0).count() < MIN_FIT / 2 {
                self.take_out(i);
                gone += 1;
            }
        }
        gone
    }

    /// Solve everything, clean up, complete the points, until it no longer changes.
    fn settle(&mut self, rounds: usize) {
        for r in 0..rounds {
            let before: usize = self.points.iter().map(|p| p.views.len()).sum();
            self.solve(None, self.lens_terms(), if r == 0 { 25 } else { 12 });
            let out = self.clean(if r == 0 { GATE * 1.5 } else { GATE });
            let merged = self.merge();
            let found: Vec<Found> = (0..self.shots.len()).into_par_iter().flat_map_iter(|i| self.look_for_points(i)).collect();
            let (joined, made) = self.take_in(found);
            let gone = self.drop_weak();
            if self.job.cancelled() || (out + merged + joined + 2 * made + gone * MIN_FIT) as f64 / (before.max(1) as f64) < 0.002 {
                break;
            }
        }
        self.settled = (self.placed(), self.live.max(1));
    }

    /// The photo that shares the most points with this one, and so on.
    fn neighbors(&self, i: usize, n: usize) -> Vec<usize> {
        let mut shared: HashMap<u32, usize> = HashMap::new();
        for p in self.point_of[i].iter().filter(|p| **p >= 0) {
            for v in &self.points[*p as usize].views {
                *shared.entry(v.0).or_default() += 1;
            }
        }
        shared.remove(&(i as u32));
        let mut list: Vec<(usize, u32)> = shared.into_iter().map(|(k, v)| (v, k)).collect();
        list.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        list.into_iter().take(n).map(|x| x.1 as usize).collect()
    }

    // ── Placing one photo ───────────────────────────────────────────────────────
    fn try_place(&mut self, i: usize, seen: &Seen, attempt: u32) -> Result<(), String> {
        let l = self.lenses[i];
        // The solver works in short numbers, so it gets the points around their middle.
        let mid = scale(&seen.points.iter().fold([0.0; 3], |s, p| add(&s, &self.points[*p as usize].at)), 1.0 / seen.points.len() as f64);
        let p3: Vec<f32> = seen.points.iter().flat_map(|p| sub(&self.points[*p as usize].at, &mid)).map(|v| v as f32).collect();
        let p2: Vec<f32> = seen.features.iter().flat_map(|f| self.straight[i][*f as usize]).map(|v| v as f32).collect();
        let out = reconstruction::solve_pnp(&p3, &p2, l.f as f32, l.f as f32, l.cx as f32, l.cy as f32, GATE as f32 * 1.5, 512, attempt);
        if out.len() < 12 {
            return Err("no pose fits".into());
        }
        let r: M3 = std::array::from_fn(|a| std::array::from_fn(|b| out[a * 3 + b] as f64));
        let t = sub(&[out[9] as f64, out[10] as f64, out[11] as f64], &mul(&r, &mid));
        let pose = Pose { r, t };
        // Only points this pose could see speak for or against it.
        let (mut fair, mut good) = (0, vec![]);
        for (k, p) in seen.points.iter().enumerate() {
            let q = add(&mul(&r, &self.points[*p as usize].at), &t);
            if q[2] <= 0.0 {
                continue;
            }
            let (u, v) = (l.f * q[0] / q[2] + l.cx, l.f * q[1] / q[2] + l.cy);
            if u < 0.0 || v < 0.0 || u > self.shots[i].w || v > self.shots[i].h {
                continue;
            }
            fair += 1;
            let x = self.straight[i][seen.features[k] as usize];
            if (u - x[0]).hypot(v - x[1]) <= GATE * 1.5 {
                good.push(k);
            }
        }
        if good.len() < MIN_FIT || (good.len() as f64) < MIN_SHARE * fair as f64 {
            return Err(format!("{} of {fair} points fit", good.len()));
        }
        self.poses[i] = Some(pose);
        for k in good {
            self.add_view(seen.points[k], i as u32, seen.features[k]);
        }
        let found = self.look_for_points(i);
        self.take_in(found);
        Ok(())
    }

    /// A photo may share plenty with its neighbors and nothing with the model, since only
    /// those neighbors saw it. Its pose then follows from two of them: each gives a
    /// direction, and together they give the distance.
    fn place_by_neighbors(&mut self, i: usize) -> bool {
        let l = self.lenses[i];
        let mut votes: Vec<(M3, V3, V3, usize)> = vec![]; // turn, neighbor's center, direction, matches
        let mut near: Vec<&Pair> = self.pairs.iter().filter(|p| !p.weak && ((p.a == i && self.poses[p.b].is_some()) || (p.b == i && self.poses[p.a].is_some()))).collect();
        near.sort_by_key(|p| std::cmp::Reverse(p.matches.len()));
        for p in near.into_iter().take(6) {
            let (o, mine) = if p.a == i { (p.b, 0) } else { (p.a, 1) };
            let lo = self.lenses[o];
            let theirs: Vec<[f64; 2]> = p.matches.iter().map(|m| { let x = self.straight[o][m[1 - mine] as usize]; [(x[0] - lo.cx) / lo.f, (x[1] - lo.cy) / lo.f] }).collect();
            let own: Vec<[f64; 2]> = p.matches.iter().map(|m| { let x = self.straight[i][m[mine] as usize]; [(x[0] - l.cx) / l.f, (x[1] - l.cy) / l.f] }).collect();
            let Some((e, _)) = essential::search(&theirs, &own, 2.0 / l.f, 200) else { continue };
            let front = |(r, t): &(M3, V3)| {
                let c = Pose { r: *r, t: *t }.center();
                (0..own.len()).filter(|k| between(&[0.0; 3], &unit(&[theirs[*k][0], theirs[*k][1], 1.0]), &c, &unit(&tmul(r, &[own[*k][0], own[*k][1], 1.0]))).is_some()).count()
            };
            let Some((r, t)) = essential::poses(&e).into_iter().max_by_key(front) else { continue };
            let other = self.poses[o].unwrap();
            let dir = tmul(&other.r, &Pose { r, t }.center());
            votes.push((matmul(&r, &other.r), other.center(), unit(&dir), p.matches.len()));
        }
        let mut best: Option<(Pose, usize)> = None;
        for a in 0..votes.len() {
            for b in a + 1..votes.len() {
                let (va, vb) = (&votes[a], &votes[b]);
                let turn = matmul(&va.0, &transpose(&vb.0));
                let apart = ((turn[0][0] + turn[1][1] + turn[2][2] - 1.0) / 2.0).clamp(-1.0, 1.0).acos().to_degrees();
                if apart > 4.0 {
                    continue;
                }
                let Some(c) = between(&va.1, &va.2, &vb.1, &vb.2) else { continue };
                let pose = Pose { r: va.0, t: scale(&mul(&va.0, &c), -1.0) };
                self.poses[i] = Some(pose);
                let n = self.look_for_points(i).len();
                self.poses[i] = None;
                if best.as_ref().is_none_or(|x| n > x.1) {
                    best = Some((pose, n));
                }
            }
        }
        let Some((pose, n)) = best.filter(|b| b.1 >= 40) else { return false };
        self.poses[i] = Some(pose);
        let found = self.look_for_points(i);
        self.take_in(found);
        self.job.log(format!("{} placed by its neighbors, {n} points", self.shots[i].name));
        true
    }

    // ── The loop ────────────────────────────────────────────────────────────────
    fn grow(&mut self) -> anyhow::Result<()> {
        let mut waiting: HashMap<usize, Waiting> = (0..self.shots.len()).filter(|i| self.poses[*i].is_none()).map(|i| (i, Waiting::new())).collect();
        let mut last = 0;
        for _ in 0..6 {
            let placed = self.sweep(&mut waiting)?;
            if waiting.is_empty() || (!placed && self.placed() == last) {
                break;
            }
            last = self.placed();
            self.settle(2);
            self.rejoin(&mut waiting);
            for w in waiting.values_mut() {
                *w = Waiting { asked: w.asked, ..Waiting::new() };
            }
            if self.sweep(&mut waiting)? {
                continue;
            }
            let mut left: Vec<usize> = waiting.keys().copied().collect();
            left.sort_unstable();
            for i in left {
                self.job.check()?;
                let known = self.links.near[i].iter().filter(|o| self.poses[**o as usize].is_some()).count();
                if waiting[&i].asked == known || known < 2 {
                    continue;
                }
                waiting.get_mut(&i).unwrap().asked = known;
                if self.place_by_neighbors(i) {
                    waiting.remove(&i);
                    let mut window = self.neighbors(i, WINDOW);
                    window.push(i);
                    self.solve(Some(&window), 0, 6);
                    waiting.values_mut().for_each(|w| w.seen = None);
                }
            }
            self.report();
        }
        self.settle(4);
        let mut left: Vec<_> = waiting.keys().map(|i| self.shots[*i].name.as_str()).collect();
        left.sort_unstable();
        if !left.is_empty() {
            self.job.log(format!("Not placed: {}", left.join(", ")));
        }
        self.job.log(format!("{:.1} s in the solver, lens {:.3} {:?}", self.solving, self.lenses[0].f / self.shots[0].w.max(self.shots[0].h), self.lenses[0].k));
        Ok(())
    }
    fn rejoin(&self, waiting: &mut HashMap<usize, Waiting>) {
        for i in 0..self.shots.len() {
            if self.poses[i].is_none() {
                waiting.entry(i).or_insert_with(Waiting::new);
            }
        }
    }
    fn sweep(&mut self, waiting: &mut HashMap<usize, Waiting>) -> anyhow::Result<bool> {
        let mut any = false;
        loop {
            self.job.check()?;
            let stale: Vec<usize> = waiting.iter().filter(|(_, w)| w.seen.is_none()).map(|(i, _)| *i).collect();
            for (i, s) in stale.into_par_iter().map(|i| (i, self.seen(i))).collect::<Vec<_>>() {
                waiting.get_mut(&i).unwrap().seen = Some(s);
            }
            let next = waiting
                .iter()
                .filter(|(_, w)| {
                    let s = w.seen.as_ref().unwrap();
                    s.points.len() >= MIN_FIT && (w.tries < TRIES || s.score >= w.tried_at * 1.1)
                })
                .max_by(|a, b| a.1.seen.as_ref().unwrap().score.total_cmp(&b.1.seen.as_ref().unwrap().score).then(b.0.cmp(a.0)))
                .map(|(i, _)| *i);
            let Some(i) = next else { return Ok(any) };
            let w = waiting.get_mut(&i).unwrap();
            let seen = w.seen.take().unwrap();
            if self.try_place(i, &seen, w.tries).is_err() {
                w.tries += 1;
                w.tried_at = seen.score;
                w.seen = Some(seen);
                continue;
            }
            waiting.remove(&i);
            any = true;
            let mut window = self.neighbors(i, WINDOW);
            window.push(i);
            self.solve(Some(&window), 0, 6);
            // Whoever could see the model anew.
            for o in &self.links.near[i] {
                let touched = std::iter::once(o).chain(if self.poses[*o as usize].is_some() { &self.links.near[*o as usize][..] } else { &[] });
                for k in touched {
                    if let Some(w) = waiting.get_mut(&(*k as usize)) {
                        w.seen = None;
                    }
                }
            }
            let grown = self.placed() as f64 >= 1.5 * self.settled.0 as f64 || self.live as f64 >= 1.95 * self.settled.1 as f64;
            // The first photos decide where all later ones go, so a small model is solved often.
            if self.placed() <= 5 || grown {
                self.settle(1);
                self.rejoin(waiting);
                waiting.values_mut().for_each(|w| w.seen = None);
            }
            self.report();
        }
    }
    fn report(&self) {
        let (n, all) = (self.placed(), self.shots.len());
        self.job.progress("cameras", n as f64 / all as f64, format!("{n} of {all} photos placed"));
        self.job.live(snapshot(&self.poses, self.points.iter().filter(|p| p.views.len() > 1).map(|p| (p.at, self.color_of(p)))));
    }
    fn color_of(&self, p: &Point) -> [u8; 3] {
        let (i, f) = p.views[0];
        self.shots[i as usize].colors.get(f as usize).copied().unwrap_or([170; 3])
    }
    fn finish(mut self) -> Model {
        // The last word is stricter: only points that most photos agree on closely.
        self.clean(GATE * 0.75);
        self.solve(None, self.lens_terms(), 20);
        self.drop_weak();
        self.points.retain(|p| p.views.len() > 1);
        let colors = self.points.iter().map(|p| self.color_of(p)).collect();
        self.report();
        Model { poses: self.poses, lenses: self.lenses, colors, points: self.points, error: self.error }
    }
}

pub fn snapshot(poses: &[Option<Pose>], points: impl Iterator<Item = (V3, [u8; 3])>) -> Snapshot {
    let f = |v: V3| v.map(|x| x as f32);
    let up = poses.iter().flatten().fold([0.0; 3], |s, p| sub(&s, &p.r[1]));
    let (points, colors) = points.map(|(p, c)| (f(p), c)).unzip();
    Snapshot { eyes: poses.iter().flatten().map(|p| f(p.center())).collect(), up: f(unit(&up)), points, colors }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Cameras on a ring around a bumpy ball, with noise and wrong matches.
    pub fn ring() -> (Vec<Shot>, Vec<Pair>, Vec<Pose>, Lens) {
        let mut rng = Rng(3);
        let pts: Vec<V3> = (0..900)
            .map(|_| {
                let d = unit(&[rng.next() - 0.5, rng.next() - 0.5, rng.next() - 0.5]);
                scale(&d, 1.0 + 0.3 * rng.next())
            })
            .collect();
        let n = 16;
        let (w, h, f) = (1200.0, 900.0, 1.1);
        let truth = Lens { f: f * w, cx: w / 2.0, cy: h / 2.0, k: [-0.08, 0.02, 0.0] };
        let poses: Vec<Pose> = (0..n)
            .map(|i| {
                let a = i as f64 / n as f64 * std::f64::consts::TAU;
                let c = [5.0 * a.cos(), 1.0 + 0.4 * (3.0 * a).sin(), 5.0 * a.sin()];
                let z = unit(&scale(&c, -1.0));
                let x = unit(&cross(&[0.0, 1.0, 0.0], &z));
                let r = [x, cross(&z, &x), z];
                Pose { r, t: scale(&mul(&r, &c), -1.0) }
            })
            .collect();
        let mut shots = vec![];
        let mut index: Vec<HashMap<usize, u32>> = vec![];
        for p in &poses {
            let mut features = vec![];
            let mut at = HashMap::new();
            for (k, q) in pts.iter().enumerate() {
                if dot(&unit(q), &unit(&sub(&p.center(), q))) < 0.2 {
                    continue; // on the far side
                }
                let c = add(&mul(&p.r, q), &p.t);
                let (x, y) = (c[0] / c[2], c[1] / c[2]);
                let b = truth.bend(x * x + y * y);
                at.insert(k, features.len() as u32);
                features.push([(truth.f * x * b + truth.cx + 0.6 * (rng.next() - 0.5)) as f32, (truth.f * y * b + truth.cy + 0.6 * (rng.next() - 0.5)) as f32]);
            }
            shots.push(Shot { name: format!("{}", shots.len()), w, h, lens: 0, focal: 1.0, focal_known: false, features, colors: vec![] });
            index.push(at);
        }
        let mut pairs = vec![];
        for a in 0..n {
            for b in a + 1..n {
                let mut matches: Vec<[u32; 2]> = index[a].iter().filter_map(|(k, i)| Some([*i, *index[b].get(k)?])).collect();
                matches.sort_unstable();
                if matches.len() < 40 {
                    continue;
                }
                let wrong = matches.len() / 12;
                for m in 0..wrong {
                    let k = m * 11 % matches.len();
                    matches[k][1] = rng.below(shots[b].features.len()) as u32;
                }
                let mut used = HashSet::new();
                matches.retain(|m| used.insert(m[1]));
                pairs.push(Pair { a, b, matches, flat: 0.2, weak: false });
            }
        }
        (shots, pairs, poses, truth)
    }
    /// The photos stand where they stood, apart from the common scale.
    pub fn as_it_was(m: &Model, poses: &[Pose], truth: &Lens) {
        let n = poses.len();
        assert_eq!(m.placed(), n);
        assert!((m.lenses[0].f / truth.f - 1.0).abs() < 0.01, "focal {} for {}", m.lenses[0].f, truth.f);
        // Distances between cameras, after taking the common scale out.
        let c: Vec<V3> = m.poses.iter().map(|p| p.unwrap().center()).collect();
        let k = norm(&sub(&poses[0].center(), &poses[8].center())) / norm(&sub(&c[0], &c[8]));
        for a in 0..n {
            let want = norm(&sub(&poses[a].center(), &poses[(a + 5) % n].center()));
            let got = k * norm(&sub(&c[a], &c[(a + 5) % n]));
            assert!((want - got).abs() < 0.05, "{a}: {got} for {want}");
        }
    }
    #[test]
    fn places_a_ring_of_photos() {
        let (shots, pairs, poses, truth) = ring();
        as_it_was(&place(&shots, &pairs, &Job::quiet()).unwrap(), &poses, &truth);
    }
}
