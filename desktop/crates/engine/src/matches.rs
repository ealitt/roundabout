//! Which photos show the same details: a quick look at every pair, a full comparison of the
//! promising ones, and a check that each pair's matches agree on one view.
//!
//! The quick look compares a handful of each photo's largest features, then more of them for
//! the pairs that did well, and every photo keeps its best partners. The idea is in Spirula
//! Studio's design notes ("prefilter"); the code is ours.
use crate::features::Set;
use crate::gpu::{matcher::Loaded, Gpu};
use crate::job::{trouble, Job};
use crate::sfm::Pair;
use anyhow::Result;
use multiversion::multiversion;
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Best and second-best partner of each row, as squared distances.
pub struct Nearest {
    pub best: Vec<u32>,
    pub d1: Vec<f32>,
    pub d2: Vec<f32>,
}

/// Pairs that are each other's nearest, and clearly nearer than the runner-up.
pub fn choose(a: &Nearest, b: &Nearest, ratio: f32) -> Vec<[u32; 2]> {
    let r2 = ratio * ratio;
    (0..a.best.len())
        .filter_map(|i| {
            let j = a.best[i] as usize;
            (j < b.best.len() && a.d1[i] < r2 * a.d2[i] && b.best[j] as usize == i && b.d1[j] < r2 * b.d2[j]).then_some([i as u32, j as u32])
        })
        .collect()
}

#[inline(always)]
fn product(a: &[u8; 128], b: &[u8; 128]) -> i32 {
    // Bytes multiplied as 16-bit numbers and added in pairs: one instruction on every chip.
    let mut s = 0i32;
    for k in 0..128 {
        s += (a[k] as i16 as i32) * (b[k] as i16 as i32);
    }
    s
}

#[multiversion(targets("x86_64+avx512f+avx512bw+avx512vl", "x86_64+avx2+fma", "aarch64+neon"))]
fn block(a: &[[u8; 128]], na: &[i32], a0: usize, b: &[[u8; 128]], nb: &[i32], b0: usize, rows: &mut [(u32, i32, i32)], cols: &mut [(u32, i32, i32)]) {
    for (i, x) in a.iter().enumerate() {
        let r = &mut rows[i];
        for (j, y) in b.iter().enumerate() {
            let d = na[i] + nb[j] - 2 * product(x, y);
            if d < r.1 {
                *r = ((b0 + j) as u32, d, r.1);
            } else if d < r.2 {
                r.2 = d;
            }
            let c = &mut cols[j];
            if d < c.1 {
                *c = ((a0 + i) as u32, d, c.1);
            } else if d < c.2 {
                c.2 = d;
            }
        }
    }
}

/// The matches between two sets of descriptors, on one core.
pub fn compare(a: &[[u8; 128]], b: &[[u8; 128]], ratio: f32) -> Vec<[u32; 2]> {
    let norms = |d: &[[u8; 128]]| -> Vec<i32> { d.iter().map(|r| product(r, r)).collect() };
    let (na, nb) = (norms(a), norms(b));
    let far = (u32::MAX, i32::MAX, i32::MAX);
    let mut rows = vec![far; a.len()];
    let mut cols = vec![far; b.len()];
    const N: usize = 64; // rows that stay in the fastest cache together
    for (p, x) in a.chunks(N).enumerate() {
        for (q, y) in b.chunks(N).enumerate() {
            let (i, j) = (p * N, q * N);
            block(x, &na[i..], i, y, &nb[j..], j, &mut rows[i..i + x.len()], &mut cols[j..j + y.len()]);
        }
    }
    let read = |v: Vec<(u32, i32, i32)>| Nearest { best: v.iter().map(|x| x.0).collect(), d1: v.iter().map(|x| x.1 as f32).collect(), d2: v.iter().map(|x| x.2 as f32).collect() };
    choose(&read(rows), &read(cols), ratio)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Compare {
    /// Every photo keeps its best partners.
    Auto,
    Every,
    /// Neighbors in the order taken, and a few further away to close the ring.
    InOrder,
}

const PARTNERS: usize = 28;
const RATIO: f32 = 0.8;
const LEAST: usize = 15;

fn subset(set: &Set, i: usize, n: usize) -> Vec<[u8; 128]> {
    set.by_size[i].iter().take(n).map(|k| set.descriptors[i][*k as usize]).collect()
}

/// The pairs worth a full comparison.
fn shortlist(set: &Set, how: Compare, partners: usize, gpu: Option<&Gpu>, job: &Job) -> Result<Vec<(usize, usize)>> {
    let n = set.shots.len();
    let every: Vec<(usize, usize)> = (0..n).flat_map(|i| (i + 1..n).map(move |j| (i, j))).collect();
    if how == Compare::Every || n <= partners + 1 {
        return Ok(every);
    }
    let sizes = |few: usize| -> Vec<Vec<[u8; 128]>> { (0..n).into_par_iter().map(|i| subset(set, i, few)).collect() };
    let score = |pairs: Vec<(usize, usize)>, few: usize, from: f64, to: f64| -> Result<Vec<(usize, usize, usize)>> {
        let d = sizes(few);
        let done = AtomicUsize::new(0);
        let tell = |k: usize| {
            let k = done.fetch_add(k, Ordering::Relaxed) + k;
            job.progress("matching", from + (to - from) * k as f64 / pairs.len() as f64, "choosing which photos to compare".to_string());
        };
        if let Some(l) = gpu.filter(|g| g.alive()).and_then(|g| Loaded::new(g, &d).ok()) {
            let got: Result<Vec<Vec<usize>>> = l
                .jobs(&pairs)
                .into_par_iter()
                .map(|r| {
                    job.check()?;
                    tell(r.len());
                    Ok(l.run(&pairs[r], 0.85)?.iter().map(Vec::len).collect())
                })
                .collect();
            if let Ok(got) = got {
                return Ok(pairs.iter().zip(got.into_iter().flatten()).map(|((a, b), s)| (*a, *b, s)).collect());
            }
            job.check()?;
        }
        pairs
            .par_iter()
            .map(|(a, b)| {
                job.check()?;
                tell(1);
                Ok((*a, *b, compare(&d[*a], &d[*b], 0.85).len()))
            })
            .collect()
    };
    // What two photos with nothing in common score by chance: most pairs show other sides.
    let chance = |s: &[(usize, usize, usize)]| {
        let mut v: Vec<usize> = s.iter().map(|x| x.2).collect();
        v.sort_unstable();
        v.get(v.len() * 2 / 5).copied().unwrap_or(0)
    };
    let best = |s: &[(usize, usize, usize)], keep: usize, sure: usize, floor: usize| -> Vec<(usize, usize)> {
        let mut lists: Vec<Vec<(usize, usize)>> = vec![vec![]; n];
        for (a, b, v) in s.iter().filter(|x| x.2 > 0) {
            lists[*a].push((*v, *b));
            lists[*b].push((*v, *a));
        }
        let mut out = vec![];
        for (i, l) in lists.iter_mut().enumerate() {
            l.sort_by(|x, y| y.0.cmp(&x.0).then(x.1.cmp(&y.1)));
            out.extend(l.iter().take(keep).enumerate().filter(|(rank, x)| *rank < sure || x.0 > floor).map(|(_, x)| (i.min(x.1), i.max(x.1))));
            if i + 1 < n {
                out.push((i, i + 1));
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    };
    let pairs = if how == Compare::InOrder {
        // Every frame with the next ones; of the rest, whatever looks alike.
        let near = 6;
        let far: Vec<_> = every.iter().copied().filter(|(a, b)| b - a > near).collect();
        let s = score(far, 192, 0.0, 0.1)?;
        let floor = 2 * chance(&s) + 6;
        let mut out: Vec<(usize, usize)> = every.iter().copied().filter(|(a, b)| b - a <= near).collect();
        out.extend(best(&s, partners / 3, 0, floor));
        out.sort_unstable();
        out.dedup();
        out
    } else {
        let some = if n > 48 {
            let s = score(every.clone(), 192, 0.0, 0.05)?;
            best(&s, 48, 12, chance(&s))
        } else {
            every.clone()
        };
        let s = score(some, 768, 0.05, 0.15)?;
        best(&s, partners, 8, chance(&s) * 3 / 2 + 2)
    };
    job.log(format!("{} of {} pairs chosen for a full comparison", pairs.len(), every.len()));
    Ok(pairs)
}

/// Keeps the matches that agree on one view geometry.
fn verify(set: &Set, a: usize, b: usize, m: Vec<[u32; 2]>) -> Option<Pair> {
    if m.len() < 8 {
        return None;
    }
    let (fa, fb) = (&set.shots[a].features, &set.shots[b].features);
    let pa: Vec<f32> = m.iter().flat_map(|x| fa[x[0] as usize]).collect();
    let pb: Vec<f32> = m.iter().flat_map(|x| fb[x[1] as usize]).collect();
    let out = matching::verify_matches_hf(&pa, &pb, 3.0, 1000, LEAST as u32, 1, &[]);
    if out.len() < 10 + m.len() {
        return None;
    }
    let good: Vec<[u32; 2]> = m.iter().zip(&out[10..]).filter(|(_, f)| **f > 0.5).map(|(x, _)| *x).collect();
    // By chance alone a wrong geometry collects a share of wrong matches.
    if good.len() < 10 || (good.len() as f64) < 0.2 * m.len() as f64 {
        return None;
    }
    let flat = (out[9] as f64 / good.len() as f64).min(1.0);
    Some(Pair { a, b, flat, weak: good.len() < LEAST, matches: good })
}

pub fn match_all(set: &Set, how: Compare, partners: Option<usize>, gpu: Option<&Gpu>, job: &Job) -> Result<Vec<Pair>> {
    let pairs = shortlist(set, how, partners.unwrap_or(PARTNERS), gpu, job)?;
    let done = AtomicUsize::new(0);
    let tell = |k: usize| {
        let k = done.fetch_add(k, Ordering::Relaxed) + k;
        job.progress("matching", 0.15 + 0.85 * k as f64 / pairs.len() as f64, format!("{k} of {} pairs", pairs.len()));
    };
    let failed = AtomicBool::new(false);
    let mut out: Option<Vec<Option<Pair>>> = None;
    if let Some(l) = gpu.filter(|g| g.alive()).and_then(|g| Loaded::new(g, &set.descriptors).ok()) {
        let got: Result<Vec<Vec<Option<Pair>>>> = l
            .jobs(&pairs)
            .into_par_iter()
            .with_max_len(1)
            .map(|r| {
                job.check()?;
                let list = &pairs[r];
                let m = if failed.load(Ordering::Relaxed) { None } else { l.run(list, RATIO).ok() };
                if m.is_none() {
                    failed.store(true, Ordering::Relaxed);
                }
                let m = m.unwrap_or_else(|| list.par_iter().map(|(a, b)| compare(&set.descriptors[*a], &set.descriptors[*b], RATIO)).collect());
                let v = list.par_iter().zip(m).map(|((a, b), m)| verify(set, *a, *b, m)).collect();
                tell(list.len());
                Ok(v)
            })
            .collect();
        out = Some(got?.into_iter().flatten().collect());
        if failed.load(Ordering::Relaxed) {
            job.log("The processor compared some of the photos: the graphics card failed");
        }
    }
    let out = match out {
        Some(v) => v,
        None => pairs
            .par_iter()
            .map(|(a, b)| {
                job.check()?;
                let p = verify(set, *a, *b, compare(&set.descriptors[*a], &set.descriptors[*b], RATIO));
                tell(1);
                Ok(p)
            })
            .collect::<Result<_>>()?,
    };
    let good: Vec<Pair> = out.into_iter().flatten().collect();
    job.log(format!("{} pairs agree, {} matches", good.len(), good.iter().map(|p| p.matches.len()).sum::<usize>()));
    if good.iter().filter(|p| !p.weak).count() < 2 {
        return Err(trouble("no-matches", ""));
    }
    Ok(good)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Rng;

    fn made_up(n: usize, seed: u32) -> Vec<[u8; 128]> {
        let mut r = Rng(seed);
        (0..n).map(|_| { let d: [f32; 128] = std::array::from_fn(|_| (r.next() as f32).powi(4)); crate::features::root(&d) }).collect()
    }

    #[test]
    fn card_and_processor_choose_the_same_pairs() {
        let a = made_up(700, 1);
        let mut b = made_up(500, 2);
        let mut r = Rng(3);
        for k in 0..300 {
            b[k] = a[k * 2];
            for v in &mut b[k] {
                *v = (*v as f64 + 12.0 * (r.next() - 0.5)).clamp(0.0, 255.0) as u8;
            }
        }
        let own = compare(&a, &b, 0.8);
        assert!(own.len() >= 295 && own.iter().filter(|m| m[0] == m[1] * 2).count() >= 295, "{}", own.len());
        let Some(g) = Gpu::open(true) else { return };
        // Windows' stand-in for a card takes four minutes to prepare this one, then never answers.
        if g.info.device_type == crate::gpu::wgpu::DeviceType::Cpu && g.info.backend == crate::gpu::wgpu::Backend::Dx12 {
            println!("skipped: no graphics card, only Windows' stand-in");
            return;
        }
        let all = vec![a, b, made_up(90, 4)];
        let l = Loaded::new(&g, &all).unwrap();
        let got = l.run(&[(0, 1), (1, 2), (0, 2)], 0.8).unwrap();
        assert_eq!(got[0], own);
        assert_eq!(got[1], compare(&all[1], &all[2], 0.8));
        assert_eq!(got[2], compare(&all[0], &all[2], 0.8));
    }
}
