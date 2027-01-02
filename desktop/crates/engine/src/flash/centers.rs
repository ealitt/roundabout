//! Where the photos stand, once it is known which way they face: first from directions
//! alone, then with the lengths of the baselines that shared details reveal.
//!
//! Ported from `lud_positions`, `baseline_ratios` and `scaled_positions` in
//! `flashsfm/backend.py` of FlashSfM (Apache License 2.0). Changed: Rust in place of
//! PyTorch, long numbers, and the processor's cores in place of the graphics card.
//!
//! Ported from FlashSfM, Apache License 2.0, and changed: see the top of `mod.rs`.
use super::dense;
use super::Link;
use crate::math::*;
use std::collections::HashMap;

/// Least unsquared deviations: cᵢ − cⱼ runs along `v` and is at least one long.
pub fn by_direction(n: usize, links: &[Link], v: &[V3], w: &[f64], held: &[bool]) -> Option<Vec<V3>> {
    let m = 3 * n;
    let used: Vec<usize> = (0..links.len()).filter(|k| w[*k] > 0.0).collect();
    let mut c: Option<Vec<V3>> = None;
    let mut middle = 1.0;
    for _ in 0..16 {
        let mut a = vec![0.0; m * m];
        let mut g = vec![0.0; m];
        for &k in &used {
            let (i, j) = (links[k].a, links[k].b);
            let mut weight = w[k];
            let mut b = scale(&v[k], w[k]);
            let mut free = 0.0;
            if let Some(c) = &c {
                let u = sub(&c[i], &c[j]);
                let s = dot(&u, &v[k]);
                let e = sub(&u, &scale(&v[k], s.max(1.0)));
                weight = w[k] / (dot(&e, &e) + 1e-4 * middle * middle).sqrt();
                free = (s > 1.0) as u8 as f64;
                // A whisper of the length as it is, or the whole would have no scale.
                b = scale(&v[k], weight * if s > 1.0 { 0.001 * s } else { 1.0 });
            }
            for p in 0..3 {
                for q in 0..3 {
                    let h = weight * ((p == q) as u8 as f64 - 0.999 * free * v[k][p] * v[k][q]);
                    a[(i * 3 + p) * m + i * 3 + q] += h;
                    a[(j * 3 + p) * m + j * 3 + q] += h;
                    a[(i.max(j) * 3 + p) * m + i.min(j) * 3 + q] -= h;
                }
                g[i * 3 + p] += b[p];
                g[j * 3 + p] -= b[p];
            }
        }
        let mean = (0..m).map(|i| a[i * m + i]).sum::<f64>() / m as f64;
        (0..m).for_each(|i| a[i * m + i] += 1e-6 * mean + !held[i / 3] as u8 as f64);
        if !dense::factor(&mut a, m) {
            return c;
        }
        dense::back(&a, m, &mut g, 1);
        let now: Vec<V3> = g.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect();
        middle = used.iter().map(|k| norm(&sub(&now[links[*k].a], &now[links[*k].b]))).sum::<f64>() / used.len().max(1) as f64;
        c = Some(now);
    }
    c
}

/// One match seen from its pair: how far along each line of sight the point lies, when the
/// two photos stand one apart.
struct Depth {
    link: usize,
    node: usize,
    log: f64,
    sure: f64,
}

/// Logarithms of the baselines' lengths. A detail matched in two pairs has one distance
/// from its photo, so the distances each pair gives tell the ratio of the two baselines.
/// → the lengths, and how many details each rests on
pub fn lengths(n: usize, links: &[Link], rays: &[Vec<[f64; 2]>], w: &[f64], x0: &[f64]) -> (Vec<f64>, Vec<usize>) {
    const PER: usize = 64;
    let mut of: HashMap<(usize, u32), usize> = HashMap::new();
    let mut all: Vec<Depth> = vec![];
    let mut count = vec![0; links.len()];
    for (k, l) in links.iter().enumerate().filter(|(k, _)| w[*k] > 0.0) {
        for (m, _) in l.matches.iter().zip(&l.view.fits).filter(|x| *x.1).take(PER) {
            let ray = |p: usize, f: u32| { let r = rays[p][f as usize]; unit(&[r[0], r[1], 1.0]) };
            let (di, dj, v) = (mul(&l.view.r, &ray(l.a, m[0])), ray(l.b, m[1]), l.view.t);
            let (g, vi, vj) = (dot(&di, &dj), dot(&v, &di), dot(&v, &dj));
            let c = cross(&di, &dj);
            let s2 = dot(&c, &c).max(1e-9);
            let (zj, zi) = ((vj - g * vi) / s2, (g * vj - vi) / s2);
            if zj <= 0.0 || zi <= 0.0 || s2 <= 1e-4 {
                continue;
            }
            count[k] += 1;
            for (p, f, z) in [(l.a, m[0], zi), (l.b, m[1], zj)] {
                let next = of.len();
                all.push(Depth { link: k, node: *of.entry((p, f)).or_insert(next), log: z.ln(), sure: (s2 / 0.01).min(1.0) });
            }
        }
    }
    let nodes = of.len();
    if nodes == 0 {
        return (x0.to_vec(), count);
    }
    // The details of each node, side by side.
    let mut start = vec![0usize; nodes + 1];
    all.iter().for_each(|d| start[d.node + 1] += 1);
    (0..nodes).for_each(|i| start[i + 1] += start[i]);
    all.sort_by_key(|d| d.node);
    let mut x = x0.to_vec();
    let mut off: Option<Vec<f64>> = None;
    for _ in 0..2 {
        let h: Vec<f64> = all.iter().enumerate().map(|(i, d)| off.as_ref().map_or(d.sure, |r| d.sure / (r[i] * r[i] + 0.0025).sqrt())).collect();
        let sum: Vec<f64> = (0..nodes).map(|q| h[start[q]..start[q + 1]].iter().sum::<f64>().max(1e-12)).collect();
        let mut he = vec![0.0; links.len()];
        all.iter().zip(&h).for_each(|(d, h)| he[d.link] += h);
        let mean = he.iter().sum::<f64>() / he.len() as f64;
        // A weak pull to where they were: without it the common scale is anybody's guess.
        let pull: Vec<f64> = he.iter().map(|v| 1e-6 * (v + mean) + 1e-6).collect();
        let own: Vec<f64> = he.iter().zip(&pull).map(|(a, b)| a + b).collect();
        // Σ over a node's details, given back to each link that has one.
        let spread = |y: &dyn Fn(&Depth) -> f64| -> Vec<f64> {
            let mut out = vec![0.0; links.len()];
            for q in 0..nodes {
                let r = start[q]..start[q + 1];
                let s: f64 = r.clone().map(|i| h[i] * y(&all[i])).sum::<f64>() / sum[q];
                r.for_each(|i| out[all[i].link] += h[i] * s);
            }
            out
        };
        let apply = |y: &[f64]| -> Vec<f64> { let s = spread(&|d| y[d.link]); (0..y.len()).map(|k| own[k] * y[k] - s[k]).collect() };
        let s = spread(&|d| x[d.link] + d.log);
        let mut hl = vec![0.0; links.len()];
        all.iter().zip(&h).for_each(|(d, h)| hl[d.link] += h * d.log);
        let mut res: Vec<f64> = (0..links.len()).map(|k| s[k] - hl[k] - he[k] * x[k] - pull[k] * (x[k] - x0[k])).collect();
        // A second level with one unknown for each photo carries scale over long chains.
        let mut coarse = vec![0.0; n * n];
        for (k, l) in links.iter().enumerate() {
            let p = own[k] / 4.0;
            coarse[l.a * n + l.a] += p;
            coarse[l.b * n + l.b] += p;
            coarse[l.a.max(l.b) * n + l.a.min(l.b)] += p;
        }
        for q in 0..nodes {
            let r = start[q]..start[q + 1];
            let mut g: Vec<(usize, f64)> = vec![];
            for i in r {
                let v = h[i] / sum[q].sqrt() / 2.0;
                for p in [links[all[i].link].a, links[all[i].link].b] {
                    match g.iter_mut().find(|e| e.0 == p) {
                        Some(e) => e.1 += v,
                        None => g.push((p, v)),
                    }
                }
            }
            for (i, a) in &g {
                for (j, b) in g.iter().filter(|e| e.0 <= *i) {
                    coarse[i * n + j] -= a * b;
                }
            }
        }
        let mean = (0..n).map(|i| coarse[i * n + i]).sum::<f64>() / n as f64;
        (0..n).for_each(|i| coarse[i * n + i] += 1e-5 * mean + 1e-9);
        let two = dense::factor(&mut coarse, n);
        let better = |y: &[f64]| -> Vec<f64> {
            let mut z: Vec<f64> = y.iter().zip(&own).map(|(a, b)| a / b).collect();
            if two {
                let mut u = vec![0.0; n];
                links.iter().zip(y).for_each(|(l, y)| { u[l.a] += y / 4.0; u[l.b] += y / 4.0; });
                dense::back(&coarse, n, &mut u, 1);
                links.iter().zip(&mut z).for_each(|(l, z)| *z += u[l.a] + u[l.b]);
            }
            z
        };
        let inner = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        let mut z = better(&res);
        let mut p = z.clone();
        let mut rz = inner(&res, &z);
        let stop = 1e-10 * rz + 1e-14;
        for _ in 0..25 {
            if rz.is_nan() || rz <= stop {
                break;
            }
            let ap = apply(&p);
            let al = rz / inner(&p, &ap).max(1e-20);
            x.iter_mut().zip(&p).for_each(|(x, p)| *x += al * p);
            res.iter_mut().zip(&ap).for_each(|(r, a)| *r -= al * a);
            z = better(&res);
            let next = inner(&res, &z);
            p = z.iter().zip(&p).map(|(z, p)| z + next / rz * p).collect();
            rz = next;
        }
        let mut r = vec![0.0; all.len()];
        for q in 0..nodes {
            let w = start[q]..start[q + 1];
            let d = w.clone().map(|i| h[i] * (x[all[i].link] + all[i].log)).sum::<f64>() / sum[q];
            w.for_each(|i| r[i] = x[all[i].link] + all[i].log - d);
        }
        off = Some(r);
    }
    let x = x.iter().zip(x0).map(|(x, a)| if x.is_finite() { x.clamp(a - 5.0, a + 5.0) } else { *a }).collect();
    (x, count)
}

/// The centers again, now that direction and length of every baseline are known.
pub fn by_length(n: usize, links: &[Link], v: &[V3], w: &[f64], held: &[bool], len: &[f64]) -> Option<Vec<V3>> {
    let used: Vec<usize> = (0..links.len()).filter(|k| w[*k] > 0.0).collect();
    let mut a: Vec<f64> = (0..links.len()).map(|k| w[k] / (len[k] * len[k])).collect();
    let mut c = None;
    for _ in 0..10 {
        let mut m = vec![0.0; n * n];
        let mut g = vec![0.0; n * 3];
        for &k in &used {
            let (i, j) = (links[k].a, links[k].b);
            m[i * n + i] += a[k];
            m[j * n + j] += a[k];
            m[i.max(j) * n + i.min(j)] -= a[k];
            for p in 0..3 {
                g[i * 3 + p] += a[k] * len[k] * v[k][p];
                g[j * 3 + p] -= a[k] * len[k] * v[k][p];
            }
        }
        let mean = (0..n).map(|i| m[i * n + i]).sum::<f64>() / n as f64;
        (0..n).for_each(|i| m[i * n + i] += 1e-6 * mean + !held[i] as u8 as f64);
        if !dense::factor(&mut m, n) {
            return c;
        }
        dense::back(&m, n, &mut g, 3);
        let now: Vec<V3> = g.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect();
        for &k in &used {
            let e = norm(&sub(&sub(&now[links[k].a], &now[links[k].b]), &scale(&v[k], len[k]))) / len[k];
            a[k] = w[k] / (len[k] * len[k]) / (e * e + 0.01).sqrt();
        }
        c = Some(now);
    }
    c
}
