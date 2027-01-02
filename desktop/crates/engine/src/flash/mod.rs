//! FlashSfM: all photos placed at once, in place of one after the other.
//!
//! This is a port of FlashSfM by Hao Xuan Zhang and Zhengbo Zou, "Subsecond Structure from
//! Motion: From Photos to Trained Gaussians in About One Second", 2026,
//! github.com/harryzhangzhx/FlashSfM, commit eefa597, under the Apache License 2.0 (see
//! LICENSE-APACHE next to this file). The original is written for NVIDIA cards on Linux;
//! this one runs wherever Roundabout does.
//!
//! What was changed, for all files of this folder: rewritten in Rust; details and matches
//! come from Roundabout's own steps on any graphics card, or the processor's cores where
//! there is none; a match has to be the nearest both ways; on a card, comparing, and through
//! Metal also the search for a pair's geometry and the fit of many photos, run as shaders (near.wgsl, pairs.wgsl and
//! fit.wgsl, which are ports too), and everything else on the processor's cores in long
//! numbers, where the search for a pair's geometry stops early; the lens search looks at the focal length first and the bend after; photos with a known
//! focal length, and more than one lens, are allowed. The Gaussian trainer, the photo
//! decoder and the settings for aspect ratio and principal point are left out.
pub mod bundle;
pub mod centers;
pub mod dense;
pub mod graph;
pub mod pair;

use crate::features::Set;
use crate::gpu::{near::Near, pairs, Gpu};
use crate::job::{trouble, Job};
use crate::matches::compare;
use crate::math::*;
use crate::sfm::{self, Lens, Model, Pair, Point, Pose, Shot};
use anyhow::Result;
use bundle::{adjust, check, triangulate, Cameras, How, Tracks};
use pair::{judge, two_view, View};
use rayon::prelude::*;
use std::collections::HashSet;

/// Matches between two photos, not checked yet, largest details first.
#[derive(Clone)]
pub struct Raw {
    pub a: usize,
    pub b: usize,
    pub matches: Vec<[u32; 2]>,
}
/// A pair whose matches agree on how the two photos stand.
pub struct Link {
    pub a: usize,
    pub b: usize,
    pub matches: Vec<[u32; 2]>,
    pub view: View,
}

const MOST: usize = 1024; // matches of a pair that are looked at
const LEAST: usize = 20; // that have to agree
const GATE: f64 = 2.0; // px
const TRIES: usize = 256;
const PARTNERS: usize = 24;
const ALWAYS: usize = 10;
const FEW_VOTES: usize = 6;

/// Compares details of photos: only each one's largest, which are the ones most likely to
/// be found again.
pub struct Matcher<'a> {
    set: &'a Set,
    gpu: Option<&'a Gpu>,
    job: &'a Job,
}
impl<'a> Matcher<'a> {
    pub fn new(set: &'a Set, gpu: Option<&'a Gpu>, job: &'a Job) -> Self {
        Matcher { set, gpu, job }
    }
    /// The matches of each pair among the `few` largest details of both photos.
    fn run(&self, pairs: &[(usize, usize)], few: usize, tell: &(dyn Fn(f64) + Sync)) -> Result<Vec<Vec<[u32; 2]>>> {
        let set = self.set;
        let mut used = vec![false; set.shots.len()];
        pairs.iter().for_each(|(a, b)| (used[*a], used[*b]) = (true, true));
        let d: Vec<Vec<[u8; 128]>> = (0..set.shots.len()).into_par_iter().map(|i| if used[i] { self.largest(i, few) } else { vec![] }).collect();
        let done = std::sync::atomic::AtomicUsize::new(0);
        let more = |k: usize| tell((done.fetch_add(k, std::sync::atomic::Ordering::Relaxed) + k) as f64 / pairs.len() as f64);
        // Back to the photo's own numbers.
        let own = |(a, b): &(usize, usize), m: Vec<[u32; 2]>| -> Vec<[u32; 2]> { m.into_iter().take(MOST).map(|[i, j]| [set.by_size[*a][i as usize], set.by_size[*b][j as usize]]).collect() };
        if let Some(l) = self.gpu.filter(|g| g.alive()).and_then(|g| Near::new(g, &d).ok()) {
            let got: Result<Vec<_>> = l
                .jobs(pairs)
                .into_par_iter()
                .with_max_len(1)
                .map(|r| {
                    self.job.check()?;
                    let list = &pairs[r];
                    let m = l.matches(list, 0.8)?;
                    more(list.len());
                    Ok(list.iter().zip(m).map(|(p, m)| own(p, m)).collect::<Vec<_>>())
                })
                .collect();
            if let Ok(got) = got {
                return Ok(got.into_iter().flatten().collect());
            }
            self.job.check()?;
        }
        pairs
            .par_iter()
            .with_max_len(1)
            .map(|p| {
                self.job.check()?;
                more(1);
                Ok(own(p, compare(&d[p.0], &d[p.1], 0.8)))
            })
            .collect()
    }
    /// How many of the 512 largest details each pair shares.
    fn votes(&self, pairs: &[(usize, usize)]) -> Result<Vec<u32>> {
        let tell = |f: f64| self.job.progress("matching", 0.4 * f, "choosing which photos to compare".to_string());
        if let Some(g) = self.gpu.filter(|g| g.alive()) {
            let d: Vec<Vec<[u8; 128]>> = (0..self.set.shots.len()).map(|i| self.largest(i, 512)).collect();
            if let Ok(n) = Near::new(g, &d) {
                let done = std::sync::atomic::AtomicUsize::new(0);
                let got: Result<Vec<Vec<u32>>> = n
                    .jobs(pairs)
                    .into_par_iter()
                    .with_max_len(1)
                    .map(|r| {
                        self.job.check()?;
                        let v = n.votes(&pairs[r.clone()], 0.8)?;
                        tell((done.fetch_add(r.len(), std::sync::atomic::Ordering::Relaxed) + r.len()) as f64 / pairs.len() as f64);
                        Ok(v)
                    })
                    .collect();
                if let Ok(v) = got {
                    return Ok(v.concat());
                }
                self.job.check()?;
            }
        }
        Ok(self.run(pairs, 512, &tell)?.iter().map(|m| m.len() as u32).collect())
    }
    fn largest(&self, i: usize, few: usize) -> Vec<[u8; 128]> {
        self.set.by_size[i].iter().take(few).map(|k| self.set.descriptors[i][*k as usize]).collect()
    }
    fn few(&self) -> usize {
        // The fewer photos, the more details can be afforded.
        let n = self.set.shots.len();
        match n * (n - 1) / 2 {
            0..=500 => 8192,
            501..=1000 => 4096,
            _ => 2048,
        }
    }
    /// Votes of the 512 largest details choose the pairs; 2048 to 8192 are compared there.
    pub fn first(&self) -> Result<Vec<Raw>> {
        let n = self.set.shots.len();
        let mut clock = Clock::new(self.job);
        let every: Vec<(usize, usize)> = (0..n).flat_map(|i| (i + 1..n).map(move |j| (i, j))).collect();
        let small = every.len() <= 1000;
        let pairs = if small {
            every
        } else {
            let votes = self.votes(&every)?;
            let mut lists: Vec<Vec<(usize, usize)>> = vec![vec![]; n];
            for ((a, b), m) in every.iter().zip(&votes).filter(|x| *x.1 > 0) {
                lists[*a].push((*m as usize, *b));
                lists[*b].push((*m as usize, *a));
            }
            let mut out: HashSet<(usize, usize)> = HashSet::new();
            for (i, l) in lists.iter_mut().enumerate() {
                l.sort_by(|x, y| y.0.cmp(&x.0).then(x.1.cmp(&y.1)));
                out.extend(l.iter().take(PARTNERS).enumerate().filter(|(k, x)| *k < ALWAYS || x.0 >= FEW_VOTES).map(|(_, x)| (i.min(x.1), i.max(x.1))));
            }
            let mut out: Vec<_> = out.into_iter().collect();
            out.sort_unstable();
            self.job.log(format!("{} of {} pairs chosen by vote", out.len(), every.len()));
            clock.lap("choosing pairs");
            out
        };
        let from = if small { 0.0 } else { 0.4 };
        let m = self.run(&pairs, self.few(), &|f| self.job.progress("matching", from + (1.0 - from) * f, format!("{} pairs", pairs.len())))?;
        clock.lap("comparing details");
        Ok(pairs.into_iter().zip(m).map(|((a, b), matches)| Raw { a, b, matches }).collect())
    }
    fn more(&self, pairs: &[(usize, usize)], few: usize) -> Result<Vec<Raw>> {
        Ok(pairs.iter().zip(self.run(pairs, few, &|_| {})?).map(|((a, b), matches)| Raw { a: *a, b: *b, matches }).collect())
    }
}

/// Has the card's programs made, so that they are ready when their step comes.
pub fn warm(gpu: &Gpu, photos: usize) {
    std::thread::scope(|s| {
        s.spawn(|| crate::gpu::near::warm(gpu));
        if gpu.metal() {
            s.spawn(|| crate::gpu::pairs::warm(gpu));
            if photos >= bundle::MANY {
                s.spawn(|| crate::gpu::fit::warm(gpu));
            }
        }
    });
}

/// The photos as the solver needs them.
struct Scene<'a> {
    shots: &'a [Shot],
    mid: Vec<[f64; 2]>,
    /// Lens of each photo, numbered from 0.
    of: Vec<usize>,
    /// The focal length to start from, in each photo's own pixels. Photos of one lens may
    /// come in different sizes.
    guess: Vec<f64>,
    known: bool,
    /// Half of each photo's long side: the bend is counted over it while the focal length is open.
    half: Vec<f64>,
    gpu: Option<&'a Gpu>,
}
impl<'a> Scene<'a> {
    fn new(shots: &'a [Shot], gpu: Option<&'a Gpu>) -> Self {
        let mut names: Vec<usize> = shots.iter().map(|s| s.lens).collect();
        names.sort_unstable();
        names.dedup();
        let of: Vec<usize> = shots.iter().map(|s| names.binary_search(&s.lens).unwrap()).collect();
        let known = shots.iter().all(|s| s.focal_known);
        // With any of them open, all start from the same share of their size.
        let guess = shots.iter().map(|s| s.w.max(s.h) * if known { s.focal } else { 1.0 }).collect();
        Scene { shots, mid: shots.iter().map(|s| [s.w / 2.0, s.h / 2.0]).collect(), of, guess, known, half: shots.iter().map(|s| s.w.max(s.h) / 2.0).collect(), gpu }
    }
    /// Matches as the graphics card takes them: from the middles, over each photo's guess.
    fn points(&self, raws: &[&Raw]) -> Vec<[f32; 4]> {
        let one = |p: usize, k: u32| { let x = self.shots[p].features[k as usize]; [0, 1].map(|i| ((x[i] as f64 - self.mid[p][i]) / self.guess[p]) as f32) };
        raws.iter().flat_map(|r| r.matches.iter().map(|m| { let (a, b) = (one(r.a, m[0]), one(r.b, m[1])); [a[0], a[1], b[0], b[1]] })).collect()
    }
    fn job(&self, r: &Raw, first: usize, f: f64, bend: f64, (tries, rounds): (u32, u32), seed: u32) -> pairs::Job {
        let over = |p: usize| bend * (self.guess[p] / self.half[p]).powi(2);
        let px = 2.0 / (f * (self.guess[r.a] + self.guess[r.b]));
        pairs::Job::new(first, r.matches.len(), seed, tries, rounds, f, [over(r.a), over(r.b)], (GATE * px).powi(2))
    }
    /// Looks at all pairs: on the graphics card where there is one, on the cores otherwise.
    fn verify_all(&self, raws: &[Raw], f: f64, bend: f64, job: &Job) -> Result<Vec<Link>> {
        let good: Vec<&Raw> = raws.iter().filter(|r| r.matches.len() >= 16).collect();
        if let Some(g) = self.gpu.filter(|g| g.alive()) {
            let mut at = 0;
            let jobs: Vec<_> = good.iter().map(|r| { at += r.matches.len(); self.job(r, at - r.matches.len(), f, bend, (TRIES as u32, 12), (r.a * 7919 + r.b) as u32) }).collect();
            if let Ok(stands) = pairs::search(g, &self.points(&good), &jobs) {
                job.check()?;
                // The chip says how the photos stand; which matches agree is settled in long numbers.
                let all: Vec<Option<Link>> = good.par_iter().zip(&stands).map(|(r, s)| if s.count < LEAST / 2 { None } else { let (v, px) = self.rays(r, f, bend); self.link((*r).clone(), judge(&v, (GATE * px).powi(2), s.r, s.t)) }).collect();
                return Ok(all.into_iter().flatten().collect());
            }
        }
        let all: Vec<Option<Link>> = good.par_iter().map(|r| { job.check()?; Ok(self.verify((*r).clone(), f, bend)) }).collect::<Result<_>>()?;
        Ok(all.into_iter().flatten().collect())
    }
    fn link(&self, raw: Raw, view: View) -> Option<Link> {
        (view.count >= LEAST && view.count * 4 > raw.matches.len()).then_some(Link { a: raw.a, b: raw.b, matches: raw.matches, view })
    }
    /// One ray of a photo, over its focal length.
    fn ray(&self, p: usize, k: u32, f: f64, bend: f64) -> [f64; 2] {
        let x = self.shots[p].features[k as usize];
        let (u, v) = (x[0] as f64 - self.mid[p][0], x[1] as f64 - self.mid[p][1]);
        let s = 1.0 / (1.0 + bend * (u * u + v * v) / self.half[p].powi(2)) / (f * self.guess[p]);
        [u * s, v * s]
    }
    /// Lines of sight over the focal length. `bend`: over half the photo's size.
    fn rays(&self, raw: &Raw, f: f64, bend: f64) -> (Vec<[f64; 4]>, f64) {
        let v = raw.matches.iter().map(|m| { let (a, b) = (self.ray(raw.a, m[0], f, bend), self.ray(raw.b, m[1], f, bend)); [a[0], a[1], b[0], b[1]] }).collect();
        (v, 2.0 / (f * (self.guess[raw.a] + self.guess[raw.b])))
    }
    fn verify(&self, raw: Raw, f: f64, bend: f64) -> Option<Link> {
        let (v, px) = self.rays(&raw, f, bend);
        let view = two_view(&v, (GATE * px).powi(2), TRIES, (raw.a * 7919 + raw.b) as u32)?;
        self.link(raw, view)
    }
    /// The focal length, as a share of each photo's guess, and the bend for which most
    /// matches find an explanation.
    fn lens(&self, raws: &[Raw], job: &Job) -> Result<(f64, f64)> {
        const BENDS: [f64; 6] = [-0.12, -0.09, -0.06, -0.03, 0.0, 0.03];
        let mut order: Vec<&Raw> = raws.iter().filter(|r| r.matches.len() >= 50).collect();
        order.sort_by_key(|r| (std::cmp::Reverse(r.matches.len()), r.a, r.b));
        if order.len() < 8 {
            order = raws.iter().filter(|r| r.matches.len() >= 16).collect();
            order.sort_by_key(|r| (std::cmp::Reverse(r.matches.len()), r.a, r.b));
            order.truncate(8);
        }
        order.truncate(512);
        if order.is_empty() {
            return Err(trouble("no-matches", "no two photos share enough details"));
        }
        let some = |n: usize| -> Vec<&Raw> { let n = n.min(order.len()); (0..n).map(|k| order[k * (order.len() - 1) / (n - 1).max(1)]).collect() };
        let score = |ways: &[(f64, f64)], n: usize| -> Result<Vec<f64>> {
            let list = some(n);
            if let Some(g) = self.gpu.filter(|g| g.alive()) {
                let first: Vec<usize> = list.iter().scan(0, |at, r| { *at += r.matches.len(); Some(*at - r.matches.len()) }).collect();
                let jobs: Vec<_> = ways.iter().flat_map(|w| list.iter().zip(&first).enumerate().map(move |(k, (r, at))| self.job(r, *at, w.0, w.1, (48, 8), k as u32 + 1))).collect();
                if let Ok(s) = pairs::search(g, &self.points(&list), &jobs) {
                    return Ok(s.chunks(list.len()).map(|s| s.iter().zip(&list).map(|(s, r)| s.score / r.matches.len() as f64).sum()).collect());
                }
                job.check()?;
            }
            let jobs: Vec<(usize, usize)> = (0..ways.len()).flat_map(|w| (0..list.len()).map(move |k| (w, k))).collect();
            let got: Vec<(usize, f64)> = jobs
                .into_par_iter()
                .map(|(w, k)| {
                    job.check()?;
                    let (v, px) = self.rays(list[k], ways[w].0, ways[w].1);
                    Ok((w, two_view(&v, (GATE * px).powi(2), 48, k as u32 + 1).map_or(0.0, |x| x.score / v.len() as f64)))
                })
                .collect::<Result<_>>()?;
            let mut out = vec![0.0; ways.len()];
            got.into_iter().for_each(|(w, s)| out[w] += s);
            Ok(out)
        };
        let top = |s: &[f64]| (0..s.len()).max_by(|a, b| s[*a].total_cmp(&s[*b])).unwrap();
        let mut f = 1.0;
        let mut around = vec![1.0];
        if !self.known {
            let all: Vec<f64> = (0..28).map(|i| 10f64.powf(0.35f64.log10() + (2.8f64 / 0.35).log10() * i as f64 / 27.0)).collect();
            let i = top(&score(&all.iter().map(|f| (*f, 0.0)).collect::<Vec<_>>(), 48)?);
            f = all[i];
            around = all[i.saturating_sub(2)..(i + 3).min(all.len())].to_vec();
        }
        let ways: Vec<(f64, f64)> = around.iter().flat_map(|f| BENDS.iter().map(move |k| (*f, *k))).collect();
        let (g, mut k) = ways[top(&score(&ways, 64)?)];
        if !self.known {
            let fine: Vec<(f64, f64)> = [k - 0.015, k, k + 0.015].iter().flat_map(|k| (0..7).map(move |i| (g * 1.08f64.powf((i as f64 - 3.0) / 3.0), *k))).collect();
            (f, k) = fine[top(&score(&fine, 96)?)];
        }
        Ok((f, k))
    }
}

/// How long each part takes, for the log.
struct Clock<'a> {
    job: &'a Job,
    last: std::time::Instant,
}
impl<'a> Clock<'a> {
    fn new(job: &'a Job) -> Self {
        Clock { job, last: std::time::Instant::now() }
    }
    fn lap(&mut self, what: &str) {
        self.job.log(format!("FlashSfM: {what} took {:.2} s", self.last.elapsed().as_secs_f64()));
        self.last = std::time::Instant::now();
    }
}

/// Middle 0 and typical distance 1, over the photos that are held.
fn level(c: &mut [V3], held: &[bool]) {
    let some: Vec<V3> = c.iter().zip(held).filter(|x| *x.1).map(|x| *x.0).collect();
    let mid: V3 = std::array::from_fn(|k| median(some.iter().map(|v| v[k]).collect()));
    let s = median(some.iter().map(|v| norm(&sub(v, &mid))).collect()).max(1e-12);
    c.iter_mut().for_each(|v| *v = scale(&sub(v, &mid), 1.0 / s));
}

/// Where each photo was taken and the points they share, from all pairs at once.
pub fn place(set: &Set, raws: Vec<Raw>, m: &Matcher, job: &Job) -> Result<Model> {
    // These shaders are long. Metal gets them ready in time and was measured to gain by them;
    // Windows' own software card needed minutes, and no other card has shown it can do better.
    let card = m.gpu.filter(|g| g.metal());
    let scene = Scene::new(&set.shots, card);
    let t = std::time::Instant::now();
    let tell = |f: f64, what: &str| job.progress("cameras", f, what.to_string());
    tell(0.05, "finding the lens");
    let mut clock = Clock::new(job);
    let mut raws = raws;
    raws.retain(|r| r.matches.len() >= 16);
    let (mut f, mut bend) = scene.lens(&raws, job)?;
    clock.lap("finding the lens");
    job.log(format!("FlashSfM: focal length {:.3} of the long side, bend {bend:.3}, after {:.1} s", f * if scene.known { set.shots[0].focal } else { 1.0 }, t.elapsed().as_secs_f64()));
    let mut out = None;
    for again in 0..3 {
        let g = geometry(&scene, &mut raws, m, f, bend, again, job)?;
        match g {
            Found::Lens(x, k) => {
                job.log(format!("The lens turned out at {x:.3} in place of {f:.3}, so the pairs are checked again"));
                (f, bend) = (x, k);
            }
            Found::Model(x) => {
                out = Some(x);
                break;
            }
        }
    }
    let (at, tr, pts, links, held) = *out.expect("the last round always answers");
    let n = set.shots.len();
    let poses: Vec<Option<Pose>> = (0..n).map(|i| held[i].then(|| Pose { r: at.r[i], t: scale(&mul(&at.r[i], &at.c[i]), -1.0) })).collect();
    let lenses: Vec<Lens> = (0..n).map(|i| { let [f, k, ..] = at.lens[at.of[i]]; Lens { f: f * at.size[i], cx: at.mid[i][0], cy: at.mid[i][1], k: [k, 0.0, 0.0] } }).collect();
    let points: Vec<Point> = (0..tr.len()).map(|t| Point { at: pts[t], views: tr.of(t).filter(|o| held[tr.photo[*o] as usize]).map(|o| (tr.photo[o], tr.feature[o])).collect() }).filter(|p| p.views.len() > 1).collect();
    let count = poses.iter().flatten().count();
    job.log(format!("FlashSfM: {count} of {n} photos placed, {} points, after {:.1} s", points.len(), t.elapsed().as_secs_f64()));
    job.log(format!("FlashSfM: lens {:.3} of the long side, bend {:.3}", lenses[0].f / set.shots[0].w.max(set.shots[0].h), lenses[0].k[0]));
    if count < 3 {
        return Err(trouble("no-cameras", format!("{count} of {n} photos")));
    }
    let pairs: Vec<Pair> = links
        .into_iter()
        .map(|l| {
            let mut matches: Vec<[u32; 2]> = l.matches.iter().zip(&l.view.fits).filter(|x| *x.1).map(|x| *x.0).collect();
            matches.sort_unstable();
            Pair { a: l.a, b: l.b, matches, flat: 0.0, weak: false }
        })
        .collect();
    clock.last = std::time::Instant::now();
    let out = sfm::go_on(card, &set.shots, &pairs, poses, lenses, points, job)?;
    clock.lap("the finish");
    job.log(format!("{} of {n} photos placed in {:.1} s, {} points, {:.2} px off", out.placed(), t.elapsed().as_secs_f64(), out.points.len(), out.error));
    Ok(out)
}

enum Found {
    /// The lens was so far off that the pairs need another look with this one.
    Lens(f64, f64),
    Model(Box<(Cameras, Tracks, Vec<V3>, Vec<Link>, Vec<bool>)>),
}

fn geometry(scene: &Scene, raws: &mut Vec<Raw>, m: &Matcher, f: f64, bend: f64, again: usize, job: &Job) -> Result<Found> {
    let n = scene.shots.len();
    let tell = |f: f64, what: &str| job.progress("cameras", f, what.to_string());
    let verify = |r: &[Raw]| scene.verify_all(r, f, bend, job);
    tell(0.2, "checking the pairs");
    let mut clock = Clock::new(job);
    let mut links = verify(raws)?;
    if links.len() < 2 {
        return Err(trouble("no-cameras", "no two photos show the object from different sides"));
    }
    let good = |l: &[Link]| vec![true; l.len()];
    let firm = graph::cohesion(n, &links, &good(&links));
    let loose = firm < 0.005;
    job.log(format!("{} of {} pairs hold, cohesion {firm:.4}", links.len(), raws.len()));
    clock.lap("checking the pairs");
    let strength = |l: &Link| (l.view.count as f64).min(1000.0) / 1000.0;
    if loose {
        // Hardly connected: more pairs around the weak links, while that still brings any.
        let key = |r: &Raw| (r.a.min(r.b), r.a.max(r.b));
        let mut tried: HashSet<(usize, usize)> = raws.iter().map(key).collect();
        let more = |list: &[(usize, usize)], few: usize, links: &mut Vec<Link>, raws: &mut Vec<Raw>, tried: &mut HashSet<(usize, usize)>| -> Result<f64> {
            let new = m.more(list, few)?;
            tried.extend(list);
            let l = verify(&new)?;
            let have: HashSet<(usize, usize)> = l.iter().map(|l| (l.a, l.b)).collect();
            raws.extend(new.into_iter().filter(|r| have.contains(&(r.a, r.b))));
            let share = l.len() as f64 / list.len().max(1) as f64;
            links.extend(l);
            Ok(share)
        };
        if again == 0 {
            for it in 0..12 {
                let mut new = graph::around_weak_links(n, &links, &good(&links), &tried, 15.0, 2 * n);
                if new.is_empty() {
                    break;
                }
                if it == 0 && new.len() > n / 2 {
                    // A sample tells whether matches were missed or there is nothing to find.
                    let mut g = Rng(1);
                    (0..new.len()).for_each(|k| { let q = k + g.below(new.len() - k); new.swap(k, q) });
                    let rest = new.split_off(n / 2);
                    if more(&new, 4096, &mut links, raws, &mut tried)? < 0.1 {
                        break;
                    }
                    new = rest;
                }
                if more(&new, 4096, &mut links, raws, &mut tried)? < 0.03 {
                    break;
                }
            }
        }
        let w: Vec<f64> = links.iter().map(strength).collect();
        let first = graph::turns(n, &links, &w);
        let bad = graph::conflicts(n, &links, &good(&links), &first.off);
        if bad.len() as f64 >= (0.1 * n as f64).max(10.0) {
            let new = graph::fair_sample(n, &links, &good(&links), &first.off, &bad, &tried, 4 * n);
            job.log(format!("{} pairs contradict the rest; {} more at random to settle it", bad.len(), new.len()));
            if !new.is_empty() {
                more(&new, m.few(), &mut links, raws, &mut tried)?;
            }
        }
    }
    if loose {
        clock.lap("looking for more pairs");
    }
    job.check()?;
    tell(0.5, "turning all photos at once");
    let mut w: Vec<f64> = links.iter().map(strength).collect();
    let first = graph::turns(n, &links, &w);
    w.iter_mut().zip(&first.off).filter(|x| *x.1 > 5.0).for_each(|x| *x.0 = 0.0);
    let turns = graph::turns(n, &links, &w);
    let used: Vec<bool> = (0..links.len()).map(|k| w[k] > 0.0 && turns.off[k] < 5.0).collect();
    let held = turns.held;
    if held.iter().filter(|h| **h).count() < 3 {
        return Err(trouble("no-cameras", "the pairs don't hang together"));
    }
    let features: Vec<&[[f32; 2]]> = scene.shots.iter().map(|s| &s.features[..]).collect();
    let all = Tracks::follow(&features, &links, &used).some(|_| true);
    let least: Vec<bool> = (0..all.len()).map(|t| all.of(t).len() >= 3).collect();
    let three = all.some(|t| least[t]);
    let sub_ = three.longest(n, 100);
    clock.lap("turning and following");
    job.check()?;
    tell(0.6, "finding where they stand");
    let v: Vec<V3> = links.iter().map(|l| tmul(&turns.r[l.b], &l.view.t)).collect();
    let wt: Vec<f64> = links.iter().zip(&used).map(|(l, u)| if *u { (l.view.count as f64).min(300.0) / 300.0 * (l.view.angle / 0.05).clamp(0.02, 1.0) } else { 0.0 }).collect();
    let none = || trouble("no-cameras", "the photos' places don't follow from the pairs");
    let mut c0 = centers::by_direction(n, &links, &v, &wt, &held).ok_or_else(none)?;
    // Lines of sight by photo, for the details that matches use.
    let rays: Vec<Vec<[f64; 2]>> = (0..n).into_par_iter().map(|p| (0..scene.shots[p].features.len() as u32).map(|k| scene.ray(p, k, f, bend)).collect()).collect();
    let x0: Vec<f64> = links.iter().map(|l| norm(&sub(&c0[l.a], &c0[l.b])).max(1e-6).ln()).collect();
    let (x, count) = centers::lengths(n, &links, &rays, &wt, &x0);
    let w2: Vec<f64> = wt.iter().zip(&count).map(|(w, c)| if *c >= 10 { *w } else { w * 1e-3 }).collect();
    let mut c = centers::by_length(n, &links, &v, &w2, &held, &x.iter().map(|x| x.exp()).collect::<Vec<_>>()).ok_or_else(none)?;
    level(&mut c, &held);
    // Any one photo of each lens.
    let first: Vec<usize> = (0..=*scene.of.iter().max().unwrap()).map(|l| scene.of.iter().position(|o| *o == l).unwrap()).collect();
    let start = |c: Vec<V3>| Cameras { r: turns.r.clone(), c, lens: first.iter().map(|p| [f, bend * (f * scene.guess[*p] / scene.half[*p]).powi(2), 0.0, 0.0, 0.0, 0.0]).collect(), of: scene.of.clone(), size: scene.guess.clone(), mid: scene.mid.clone() };
    clock.lap("finding places");
    tell(0.7, "fitting all photos together");
    let coarse = |scale: f64, fixed: bool| How { rounds: 8, scale, tolerance: 1e-2, damp: 1e-4, turns_fixed: fixed, lens: bundle::PLAIN };
    let mut at = start(c);
    let mut x;
    let pts = triangulate(&sub_, &at, 32.0);
    let first = adjust(scene.gpu, &sub_, &at, &pts, &coarse(32.0, true));
    (at, x) = (first.0, first.1);
    if loose {
        // The layout without the baselines' lengths as well; the one that fits better stays.
        level(&mut c0, &held);
        let other = start(c0);
        let pts = triangulate(&sub_, &other, 32.0);
        let second = adjust(scene.gpu, &sub_, &other, &pts, &coarse(32.0, true));
        if second.2 < 0.9 * first.2 {
            (at, x) = (second.0, second.1);
        }
    }
    (at, x, _) = adjust(scene.gpu, &sub_, &at, &x, &coarse(8.0, true));
    (at, _, _) = adjust(scene.gpu, &sub_, &at, &x, &coarse(2.0, false));
    job.check()?;
    clock.lap("the coarse fit");
    // The lens the photos agree on, against the one the pairs were checked with.
    let ratio = median(scene.of.iter().map(|l| at.lens[*l][0] / f).collect());
    if again < 2 && !scene.known && (0.3..3.0).contains(&ratio) && (ratio - 1.0).abs() > 0.05 {
        let l = at.lens[scene.of[0]];
        return Ok(Found::Lens(f * ratio, l[1] * (scene.half[0] / (l[0] * scene.guess[0])).powi(2)));
    }
    tell(0.85, "fitting all points");
    let mut full = three;
    let mut x = triangulate(&full, &at, 4.0);
    for (gate, scale, tolerance) in [(8.0, 2.0, 3e-3), (4.0, 1.0, 1e-3)] {
        let (keep, wide) = check(&full, &at, &x, gate);
        let (next, kept) = full.keep(&keep, |t| wide[t] > 1.0, 3);
        x = kept.iter().map(|t| x[*t]).collect();
        full = next;
        if full.len() < 10 {
            return Err(none());
        }
        (at, x, _) = adjust(scene.gpu, &full, &at, &x, &How { rounds: 8, scale, tolerance, damp: 1e-7, turns_fixed: false, lens: bundle::PLAIN });
        job.check()?;
    }
    clock.lap("the full fit");
    let mut seen = vec![0; n];
    full.photo.iter().for_each(|p| seen[*p as usize] += 1);
    let held: Vec<bool> = (0..n).map(|i| held[i] && seen[i] >= 15).collect();
    let links: Vec<Link> = links.into_iter().zip(used).filter(|x| x.1).map(|x| x.0).collect();
    Ok(Found::Model(Box::new((at, full, x, links, held))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sfm::tests::{as_it_was, ring};

    fn set_of(shots: Vec<Shot>) -> Set {
        let by_size = shots.iter().map(|s| (0..s.features.len() as u32).collect()).collect();
        let descriptors = shots.iter().map(|s| vec![[0; 128]; s.features.len()]).collect();
        Set { sharp: vec![1.0; shots.len()], shots, descriptors, by_size }
    }

    #[test]
    fn places_a_ring_of_photos_at_once() {
        let (shots, pairs, poses, truth) = ring();
        let set = set_of(shots);
        let job = Job::new(|e| if let crate::job::Event::Log(t) = e { println!("{t}") });
        let raws: Vec<Raw> = pairs.into_iter().map(|p| Raw { a: p.a, b: p.b, matches: p.matches }).collect();
        as_it_was(&place(&set, raws.clone(), &Matcher::new(&set, None, &job), &job).unwrap(), &poses, &truth);
        // The same with two lenses, photos of two sizes and a known focal length.
        let mut shots = set.shots.clone();
        for (i, s) in shots.iter_mut().enumerate() {
            (s.lens, s.focal, s.focal_known) = (i % 2 * 5, 1.1, true);
            if i % 4 > 1 {
                (s.w, s.h) = (s.w / 2.0, s.h / 2.0);
                s.features.iter_mut().for_each(|f| *f = f.map(|v| v / 2.0));
            }
        }
        let set = set_of(shots);
        let m = place(&set, raws, &Matcher::new(&set, None, &job), &job).unwrap();
        assert_eq!(m.placed(), 16);
        as_it_was(&m, &poses, &truth);
    }

    #[test]
    fn wrong_turns_are_outvoted() {
        let n = 12;
        let truth: Vec<M3> = (0..n).map(|i| pair::rodrigues(&[0.1 * i as f64, 0.5 * i as f64, 0.0])).collect();
        let links: Vec<Link> = (0..n)
            .flat_map(|a| (1..5).map(move |k| (a, (a + k) % n)))
            .enumerate()
            .map(|(k, (a, b))| {
                let mut r = matmul(&truth[b], &transpose(&truth[a]));
                if k % 9 == 4 {
                    r = matmul(&pair::rodrigues(&[0.0, 1.2, 0.3]), &r);
                }
                Link { a, b, matches: vec![], view: View { r, t: [1.0, 0.0, 0.0], fits: vec![], count: 100, score: 90.0, angle: 0.1 } }
            })
            .collect();
        let t = graph::turns(n, &links, &vec![1.0; links.len()]);
        assert!(t.held.iter().all(|h| *h));
        for (k, off) in t.off.iter().enumerate() {
            assert!(if k % 9 == 4 { *off > 30.0 } else { *off < 0.5 }, "{k}: {off}");
        }
        assert!(graph::cohesion(n, &links, &vec![true; links.len()]) > 0.1);
    }
}
