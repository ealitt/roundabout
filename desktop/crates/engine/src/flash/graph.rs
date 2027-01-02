//! What the pairs say together: how well they hold, which photos face which way, and where
//! they contradict each other.
//!
//! Ported from `csrc/ra.cpp` and from `cohesion`, `weak_link_candidates`,
//! `coherent_conflicts` and `unbiased_pairs` in `flashsfm/pipeline.py` of FlashSfM (Apache
//! License 2.0). Changed: Rust in place of C++ and PyTorch, and sparse lists for matrices.
//!
//! Ported from FlashSfM, Apache License 2.0, and changed: see the top of `mod.rs`.
use super::dense;
use super::pair::rodrigues;
use super::Link;
use crate::math::*;
use std::collections::{HashMap, HashSet};

type List = Vec<Vec<usize>>;
fn joined(n: usize, links: &[Link], ok: impl Fn(usize) -> bool) -> List {
    let mut a: List = vec![vec![]; n];
    for (k, l) in links.iter().enumerate().filter(|(k, _)| ok(*k)) {
        let _ = k;
        a[l.a].push(l.b);
        a[l.b].push(l.a);
    }
    a
}

/// How firmly the verified pairs hang together: the second smallest eigenvalue of the
/// graph's Laplacian. 0: it falls apart.
pub fn cohesion(n: usize, links: &[Link], ok: &[bool]) -> f64 {
    let a = joined(n, links, |k| ok[k]);
    let root: Vec<f64> = a.iter().map(|l| (l.len() as f64).max(1e-9).sqrt()).collect();
    let all = root.iter().map(|v| v * v).sum::<f64>().sqrt();
    let flat: Vec<f64> = root.iter().map(|v| v / all).collect();
    let times = |x: &[f64]| -> Vec<f64> { (0..n).map(|i| a[i].iter().map(|j| x[*j] / root[*j]).sum::<f64>() / root[i]).collect() };
    let level = |x: &mut [f64]| {
        let d: f64 = x.iter().zip(&flat).map(|(a, b)| a * b).sum();
        x.iter_mut().zip(&flat).for_each(|(v, f)| *v -= d * f);
        let s = x.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-300);
        x.iter_mut().for_each(|v| *v /= s);
    };
    let mut rng = Rng(1);
    (0..3)
        .map(|_| {
            let mut x: Vec<f64> = (0..n).map(|_| rng.next() - 0.5).collect();
            level(&mut x);
            for _ in 0..600 {
                let y = times(&x);
                x.iter_mut().zip(y).for_each(|(v, y)| *v = (*v + y) / 2.0);
                level(&mut x);
            }
            1.0 - x.iter().zip(times(&x)).map(|(a, b)| a * b).sum::<f64>()
        })
        .fold(f64::INFINITY, f64::min)
}

pub fn angles(r: &M3) -> V3 {
    let v = [r[2][1] - r[1][2], r[0][2] - r[2][0], r[1][0] - r[0][1]];
    let (s, c) = (norm(&v) / 2.0, (r[0][0] + r[1][1] + r[2][2] - 1.0) / 2.0);
    if s < 1e-6 && c < 0.0 {
        // Half a turn: the axis is in the symmetric part.
        let k = (0..3).max_by(|a, b| r[*a][*a].total_cmp(&r[*b][*b])).unwrap();
        let a: V3 = std::array::from_fn(|i| r[k][i] + (i == k) as u8 as f64);
        return scale(&unit(&a), std::f64::consts::PI);
    }
    scale(&v, if s < 1e-9 { 0.5 } else { s.atan2(c) / (2.0 * s) })
}

pub struct Turns {
    pub r: Vec<M3>,
    /// Photos in the largest connected part.
    pub held: Vec<bool>,
    /// Degrees between each pair's own turn and the answer. Far off where the pair is unused.
    pub off: Vec<f64>,
}

/// Which way every photo faces, from the turns between pairs: a tree of the strongest
/// pairs, then least squares that gives in to wrong ones.
pub fn turns(n: usize, links: &[Link], weight: &[f64]) -> Turns {
    let mut order: Vec<usize> = (0..links.len()).filter(|k| weight[*k] > 0.0).collect();
    order.sort_by(|a, b| weight[*b].total_cmp(&weight[*a]).then(a.cmp(b)));
    let mut up: Vec<usize> = (0..n).collect();
    fn top(up: &mut [usize], mut x: usize) -> usize {
        while up[x] != x {
            up[x] = up[up[x]];
            x = up[x];
        }
        x
    }
    let mut tree: Vec<Vec<(usize, usize)>> = vec![vec![]; n];
    for &k in &order {
        let (a, b) = (links[k].a, links[k].b);
        let (x, y) = (top(&mut up, a), top(&mut up, b));
        if x != y {
            up[x] = y;
            tree[a].push((b, k));
            tree[b].push((a, k));
        }
    }
    let mut size = vec![0; n];
    (0..n).for_each(|i| size[top(&mut up, i)] += 1);
    let root = (0..n).max_by_key(|i| (size[*i], n - i)).unwrap();
    let held: Vec<bool> = (0..n).map(|i| top(&mut up, i) == root).collect();
    let first = (0..n).filter(|i| held[*i]).max_by_key(|i| (tree[*i].len(), n - i)).unwrap();
    let mut r = vec![I3; n];
    let mut at = vec![usize::MAX; n];
    let mut list = vec![first];
    at[first] = 0;
    let mut h = 0;
    while h < list.len() {
        let a = list[h];
        h += 1;
        for &(b, k) in &tree[a] {
            if at[b] == usize::MAX {
                let q = &links[k].view.r;
                r[b] = if links[k].a == a { matmul(q, &r[a]) } else { matmul(&transpose(q), &r[a]) };
                at[b] = list.len();
                list.push(b);
            }
        }
    }
    let m = list.len();
    let mut edges: Vec<usize> = order.into_iter().filter(|k| held[links[*k].a]).collect();
    edges.sort_unstable();
    let off = |r: &[M3]| -> Vec<V3> { edges.iter().map(|k| { let l = &links[*k]; angles(&matmul(&transpose(&r[l.b]), &matmul(&l.view.r, &r[l.a]))) }).collect() };
    let mut e = off(&r);
    let s2 = 5f64.to_radians().powi(2);
    const FIRST: usize = 8;
    let mut it = 0;
    while it < FIRST + 20 && m > 1 {
        let mut a = vec![0.0; m * m];
        let mut b = vec![0.0; m * 3];
        for (k, v) in edges.iter().zip(&e) {
            let q = dot(v, v);
            let u = weight[*k] * if it < FIRST { 1.0 / (q + 1e-6).sqrt() } else { 100.0 * s2 * s2 / ((q + s2) * (q + s2)) };
            let (i, j) = (at[links[*k].a], at[links[*k].b]);
            a[i * m + i] += u;
            a[j * m + j] += u;
            a[i.max(j) * m + i.min(j)] -= u;
            for c in 0..3 {
                b[j * 3 + c] += u * v[c];
                b[i * 3 + c] -= u * v[c];
            }
        }
        let mean = (0..m).map(|i| a[i * m + i]).sum::<f64>() / m as f64;
        (0..m).for_each(|i| a[i * m + i] += 1e-9 * mean);
        a[0] *= 2.0;
        if !dense::factor(&mut a, m) {
            break;
        }
        dense::back(&a, m, &mut b, 3);
        let mut moved = 0.0;
        for (i, p) in list.iter().enumerate() {
            let w = [b[i * 3], b[i * 3 + 1], b[i * 3 + 2]];
            moved += w.iter().map(|v| v.abs()).sum::<f64>();
            r[*p] = matmul(&r[*p], &rodrigues(&w));
        }
        e = off(&r);
        it += 1;
        if moved / (m as f64) < 2e-5 {
            if it > FIRST {
                break;
            }
            it = FIRST;
        }
    }
    let mut far = vec![1e3; links.len()];
    edges.iter().zip(&e).for_each(|(k, v)| far[*k] = norm(v).to_degrees());
    Turns { r, held, off: far }
}

fn key(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

/// Pairs not compared yet, around the links that are all that holds two parts together:
/// the neighbors of their two photos probably see the same place.
pub fn around_weak_links(n: usize, links: &[Link], ok: &[bool], tried: &HashSet<(usize, usize)>, strong: f64, most: usize) -> Vec<(usize, usize)> {
    let a = joined(n, links, |k| ok[k]);
    // Ways of two and of three links between two photos.
    let mut two = vec![0f32; n * n];
    for i in 0..n {
        for &k in &a[i] {
            for &j in &a[k] {
                two[i * n + j] += 1.0;
            }
        }
    }
    let mut weak: List = vec![vec![]; n];
    for (k, l) in links.iter().enumerate().filter(|(k, _)| ok[*k]) {
        let _ = k;
        let three: f32 = a[l.b].iter().map(|k| two[l.a * n + k]).sum();
        if ((two[l.a * n + l.b] + three) as f64 - (a[l.a].len() + a[l.b].len()) as f64 + 1.0) < strong {
            weak[l.a].push(l.b);
            weak[l.b].push(l.a);
        }
    }
    let mut score: HashMap<(usize, usize), f64> = HashMap::new();
    for i in 0..n {
        for &k in &a[i] {
            for &j in &weak[k] {
                if i != j {
                    *score.entry(key(i, j)).or_default() += 2.0;
                }
                for &q in &a[j] {
                    if i != q {
                        *score.entry(key(i, q)).or_default() += 0.1;
                    }
                }
            }
        }
    }
    let have: HashSet<(usize, usize)> = links.iter().zip(ok).filter(|x| *x.1).map(|(l, _)| key(l.a, l.b)).collect();
    let mut out: Vec<(f64, (usize, usize))> = score.into_iter().filter(|(k, _)| !tried.contains(k) && !have.contains(k)).map(|(k, v)| (v, k)).collect();
    out.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
    out.truncate(most);
    out.into_iter().map(|x| x.1).collect()
}

/// Verified pairs that contradict the answer and yet agree with each other in triangles:
/// signs of two versions of the object, as when two of its sides look alike.
pub fn conflicts(n: usize, links: &[Link], ok: &[bool], off: &[f64]) -> Vec<usize> {
    let bad: Vec<usize> = (0..links.len()).filter(|k| ok[*k] && off[*k] > 10.0 && off[*k] < 999.0).collect();
    if bad.len() < 2 {
        return vec![];
    }
    let mut of: Vec<HashMap<usize, M3>> = vec![HashMap::new(); n];
    for (l, _) in links.iter().zip(ok).filter(|x| *x.1) {
        of[l.a].insert(l.b, l.view.r);
        of[l.b].insert(l.a, transpose(&l.view.r));
    }
    let near = 3f64.to_radians().cos();
    bad.into_iter()
        .filter(|k| {
            let l = &links[*k];
            let closed = of[l.a]
                .iter()
                .filter(|(c, ac)| {
                    let Some(bc) = of[l.b].get(c) else { return false };
                    // b → c by way of a, against b → c itself.
                    let p = matmul(ac, &transpose(&l.view.r));
                    let t: f64 = (0..3).map(|i| dot(&p[i], &bc[i])).sum();
                    (t - 1.0) / 2.0 > near
                })
                .count();
            closed >= 2
        })
        .collect()
}

/// Pairs at random between the parts that the contradicting links join. The pairs so far
/// were chosen because they look alike, which favors the wrong version; these don't.
pub fn fair_sample(n: usize, links: &[Link], ok: &[bool], off: &[f64], bad: &[usize], tried: &HashSet<(usize, usize)>, most: usize) -> Vec<(usize, usize)> {
    let a = joined(n, links, |k| ok[k] && off[k] < 5.0);
    let close: Vec<HashSet<usize>> = (0..n).map(|i| std::iter::once(i).chain(a[i].iter().copied()).chain(a[i].iter().flat_map(|k| a[*k].iter().copied())).collect()).collect();
    let mut all: HashSet<(usize, usize)> = HashSet::new();
    for k in bad {
        for &i in &close[links[*k].a] {
            for &j in &close[links[*k].b] {
                if i != j && !close[i].contains(&j) && !tried.contains(&key(i, j)) {
                    all.insert(key(i, j));
                }
            }
        }
    }
    let mut all: Vec<_> = all.into_iter().collect();
    all.sort_unstable();
    let mut g = Rng(1);
    for k in 0..all.len().min(most) {
        let q = k + g.below(all.len() - k);
        all.swap(k, q);
    }
    all.truncate(most);
    all
}
