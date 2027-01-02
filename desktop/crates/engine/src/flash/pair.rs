//! How two photos were taken relative to each other, from matches alone: the five-point
//! method inside a random search, then least squares on the best answer.
//!
//! Ported from `csrc/twoview.cu` and `csrc/mat.h` of FlashSfM (Apache License 2.0). Changed:
//! Rust in place of CUDA, long numbers, and the search stops once a better answer is unlikely.
use crate::math::*;

/// The second photo as seen from the first: x₂ = r·x₁ + t, with t of length one.
#[derive(Clone)]
pub struct View {
    pub r: M3,
    pub t: V3,
    /// Which matches agree.
    pub fits: Vec<bool>,
    pub count: usize,
    /// How well they agree: each match counts up to one, less the further off it is.
    pub score: f64,
    /// Mean angle between the two lines of sight.
    pub angle: f64,
}

// Products of x, y, z, 1 as places in xx xy xz x yy yz y zz z 1, and those times x, y, z, 1
// in Nistér's order: x³ y³ x²y xy² x²z x² y²z y² xyz xy | xz² xz x yz² yz y z³ z² z 1.
const Q2: [[usize; 4]; 4] = [[0, 1, 2, 3], [1, 4, 5, 6], [2, 5, 7, 8], [3, 6, 8, 9]];
const C3: [[usize; 4]; 10] = [[0, 2, 4, 5], [2, 3, 8, 9], [4, 8, 10, 11], [5, 9, 11, 12], [3, 1, 6, 7], [8, 6, 13, 14], [9, 7, 14, 15], [10, 13, 16, 17], [11, 14, 17, 18], [12, 15, 18, 19]];

fn square(q: &mut [f64; 10], a: &[f64; 4], b: &[f64; 4], s: f64) {
    for i in 0..4 {
        for j in 0..4 {
            q[Q2[i][j]] += s * a[i] * b[j];
        }
    }
}
fn cube(c: &mut [f64; 20], q: &[f64; 10], l: &[f64; 4]) {
    for i in 0..10 {
        for j in 0..4 {
            c[C3[i][j]] += q[i] * l[j];
        }
    }
}
fn at(p: &[f64], x: f64) -> f64 {
    p.iter().rev().fold(0.0, |v, c| v * x + c)
}

type E = [f64; 9];

/// x₂ᵀ·E·x₁ = 0 for five pairs of rays (x₁, y₁, x₂, y₂). → up to ten answers
fn five_point(v: &[[f64; 4]; 5]) -> Vec<E> {
    let mut m: [[f64; 9]; 5] = std::array::from_fn(|i| {
        let (a, b) = ([v[i][2], v[i][3], 1.0], [v[i][0], v[i][1], 1.0]);
        std::array::from_fn(|k| a[k / 3] * b[k % 3])
    });
    let mut place: [usize; 9] = std::array::from_fn(|i| i);
    for k in 0..5 {
        let (mut r0, mut c0, mut most) = (k, k, 0.0);
        for r in k..5 {
            for c in k..9 {
                if m[r][c].abs() > most {
                    (most, r0, c0) = (m[r][c].abs(), r, c);
                }
            }
        }
        if most < 1e-12 {
            return vec![];
        }
        m.swap(k, r0);
        m.iter_mut().for_each(|r| r.swap(k, c0));
        place.swap(k, c0);
        let d = 1.0 / m[k][k];
        m[k].iter_mut().for_each(|x| *x *= d);
        let own = m[k];
        for (r, row) in m.iter_mut().enumerate() {
            if r != k {
                let f = row[k];
                (0..9).for_each(|c| row[c] -= f * own[c]);
            }
        }
    }
    let mut free = [[0.0; 9]; 4];
    for n in 0..4 {
        for k in 0..5 {
            free[n][place[k]] = -m[k][5 + n];
        }
        free[n][place[5 + n]] = 1.0;
    }
    for n in 0..4 {
        for p in 0..n {
            let d: f64 = (0..9).map(|i| free[n][i] * free[p][i]).sum();
            (0..9).for_each(|i| free[n][i] -= d * free[p][i]);
        }
        let d = free[n].iter().map(|x| x * x).sum::<f64>().sqrt().recip();
        free[n].iter_mut().for_each(|x| *x *= d);
    }
    let e: [[f64; 4]; 9] = std::array::from_fn(|i| std::array::from_fn(|n| free[n][i]));
    let mut a = [[0.0; 20]; 10];
    // E·Eᵀ·E − ½·trace(E·Eᵀ)·E = 0 and det E = 0
    const G: [[usize; 3]; 3] = [[0, 1, 2], [1, 3, 4], [2, 4, 5]];
    let mut g = [[0.0; 10]; 6];
    for r in 0..3 {
        for c in r..3 {
            for k in 0..3 {
                square(&mut g[G[r][c]], &e[r * 3 + k], &e[c * 3 + k], 1.0);
            }
        }
    }
    for i in 0..10 {
        let half = 0.5 * (g[0][i] + g[3][i] + g[5][i]);
        [0, 3, 5].iter().for_each(|k| g[*k][i] -= half);
    }
    for r in 0..3 {
        for c in 0..3 {
            for k in 0..3 {
                cube(&mut a[r * 3 + c], &g[G[r][k]], &e[k * 3 + c]);
            }
        }
    }
    for k in 0..3 {
        let (i, j) = ((k + 1) % 3, (k + 2) % 3);
        let mut q = [0.0; 10];
        square(&mut q, &e[3 + i], &e[6 + j], 1.0);
        square(&mut q, &e[3 + j], &e[6 + i], -1.0);
        cube(&mut a[9], &q, &e[k]);
    }
    for k in 0..10 {
        let p = (k..10).max_by(|x, y| a[*x][k].abs().total_cmp(&a[*y][k].abs())).unwrap();
        if a[p][k].abs() < 1e-14 {
            return vec![];
        }
        a.swap(k, p);
        let d = 1.0 / a[k][k];
        a[k][k..].iter_mut().for_each(|x| *x *= d);
        let own = a[k];
        for (r, row) in a.iter_mut().enumerate().skip(if k < 4 { k + 1 } else { 0 }) {
            if r != k {
                let f = row[k];
                (k..20).for_each(|c| row[c] -= f * own[c]);
            }
        }
    }
    // Three rows that hold for (x, y, 1), each entry a polynomial in z.
    let b: [[[f64; 5]; 3]; 3] = std::array::from_fn(|i| {
        let (p, q) = (&a[4 + 2 * i], &a[5 + 2 * i]);
        let two = |o: usize| [p[o + 2], p[o + 1] - q[o + 2], p[o] - q[o + 1], -q[o], 0.0];
        [two(10), two(13), [p[19], p[18] - q[19], p[17] - q[18], p[16] - q[17], -q[16]]]
    });
    let mut p = [0.0; 11];
    for k in 0..3 {
        let (i, j) = ((k + 1) % 3, (k + 2) % 3);
        let mut q = [0.0; 7];
        for s in 0..4 {
            for t in 0..4 {
                q[s + t] += b[i][0][s] * b[j][1][t] - b[j][0][s] * b[i][1][t];
            }
        }
        for s in 0..7 {
            for t in 0..5 {
                p[s + t] += q[s] * b[k][2][t];
            }
        }
    }
    // Its real roots: where the sign changes along z = tan φ, then halving.
    let mut out = vec![];
    let (mut z0, mut f0) = (0.0, 0.0);
    for (i, (z, s, c)) in grid().iter().enumerate() {
        let mut f = 0.0;
        let (mut up, mut down) = (1.0, 1.0);
        let mut cs = [1.0; 11];
        for k in 0..11 {
            cs[k] = down;
            down *= c;
        }
        for k in 0..11 {
            f += p[k] * up * cs[10 - k];
            up *= s;
        }
        if i > 0 && (f > 0.0) != (f0 > 0.0) {
            let (mut lo, mut hi) = (z0, *z);
            let side = at(&p, lo) > 0.0;
            for _ in 0..40 {
                let mid = 0.5 * (lo + hi);
                if (at(&p, mid) > 0.0) == side { lo = mid } else { hi = mid }
            }
            let z = 0.5 * (lo + hi);
            let r: [V3; 3] = std::array::from_fn(|u| std::array::from_fn(|v| at(&b[u][v], z)));
            let c = [cross(&r[0], &r[1]), cross(&r[0], &r[2]), cross(&r[1], &r[2])].into_iter().max_by(|a, b| dot(a, a).total_cmp(&dot(b, b))).unwrap();
            if c[2].abs() > 1e-15 {
                let (x, y) = (c[0] / c[2], c[1] / c[2]);
                let m: E = std::array::from_fn(|k| x * e[k][0] + y * e[k][1] + z * e[k][2] + e[k][3]);
                let d = (2.0 / m.iter().map(|v| v * v).sum::<f64>()).sqrt();
                out.push(m.map(|v| v * d));
            }
        }
        (z0, f0) = (*z, f);
    }
    out
}
/// z = tan φ with the sine and cosine of φ, at 49 places.
fn grid() -> &'static [(f64, f64, f64); 49] {
    static ALL: std::sync::OnceLock<[(f64, f64, f64); 49]> = std::sync::OnceLock::new();
    ALL.get_or_init(|| std::array::from_fn(|i| { let a = -1.5607963 + 3.1215926 * i as f64 / 48.0; (a.tan(), a.sin(), a.cos()) }))
}

/// Squared distance of a match from its epipolar lines, to first order.
#[inline(always)]
fn sampson(e: &E, v: &[f64; 4]) -> f64 {
    let l = [e[0] * v[0] + e[1] * v[1] + e[2], e[3] * v[0] + e[4] * v[1] + e[5], e[6] * v[0] + e[7] * v[1] + e[8]];
    let (m0, m1) = (e[0] * v[2] + e[3] * v[3] + e[6], e[1] * v[2] + e[4] * v[3] + e[7]);
    let r = v[2] * l[0] + v[3] * l[1] + l[2];
    r * r / (l[0] * l[0] + l[1] * l[1] + m0 * m0 + m1 * m1 + 1e-30)
}
fn essential(r: &M3, t: &V3) -> E {
    let c: [V3; 3] = std::array::from_fn(|c| cross(t, &[r[0][c], r[1][c], r[2][c]]));
    std::array::from_fn(|k| c[k % 3][k / 3])
}
/// Horn's closed form: two turns and a direction.
fn split(e: &E) -> ([M3; 2], V3) {
    let c: [V3; 3] = std::array::from_fn(|i| [e[i], e[3 + i], e[6 + i]]);
    let k = [cross(&c[0], &c[1]), cross(&c[1], &c[2]), cross(&c[2], &c[0])];
    let b = k.iter().max_by(|a, b| dot(a, a).total_cmp(&dot(b, b))).unwrap();
    let t = scale(&unit(b), (0.5 * e.iter().map(|v| v * v).sum::<f64>()).sqrt());
    let d = dot(&t, &t);
    let minors = [k[1], k[2], k[0]];
    let turn = |s: f64| -> M3 {
        let u = scale(&t, s);
        let q: [V3; 3] = std::array::from_fn(|i| scale(&sub(&minors[i], &cross(&u, &c[i])), 1.0 / d));
        upright(&std::array::from_fn(|r| std::array::from_fn(|i| q[i][r])))
    };
    ([turn(1.0), turn(-1.0)], unit(&t))
}
/// The nearest true turn, near enough for one that is almost one.
pub fn upright(m: &M3) -> M3 {
    let a = unit(&m[0]);
    let b = unit(&sub(&m[1], &scale(&a, dot(&a, &m[1]))));
    [a, b, cross(&a, &b)]
}
pub fn rodrigues(w: &V3) -> M3 {
    let t2 = dot(w, w);
    let t = t2.sqrt();
    let (a, b) = if t < 1e-6 { (1.0 - t2 / 6.0, 0.5 - t2 / 24.0) } else { (t.sin() / t, (1.0 - t.cos()) / t2) };
    let [x, y, z] = *w;
    [[1.0 - b * (y * y + z * z), b * x * y - a * z, b * x * z + a * y], [b * x * y + a * z, 1.0 - b * (x * x + z * z), b * y * z - a * x], [b * x * z - a * y, b * y * z + a * x, 1.0 - b * (x * x + y * y)]]
}
/// A·x = b by LDLᵀ for a small symmetric A.
fn small<const N: usize>(mut a: [[f64; N]; N], mut b: [f64; N]) -> Option<[f64; N]> {
    for j in 0..N {
        let d = a[j][j] - (0..j).map(|k| a[j][k] * a[j][k] * a[k][k]).sum::<f64>();
        if d.is_nan() || d <= 1e-30 {
            return None;
        }
        a[j][j] = d;
        for i in j + 1..N {
            a[i][j] = (a[i][j] - (0..j).map(|k| a[i][k] * a[j][k] * a[k][k]).sum::<f64>()) / d;
        }
    }
    for i in 0..N {
        b[i] -= (0..i).map(|k| a[i][k] * b[k]).sum::<f64>();
    }
    (0..N).for_each(|i| b[i] /= a[i][i]);
    for i in (0..N).rev() {
        b[i] -= (i + 1..N).map(|k| a[k][i] * b[k]).sum::<f64>();
    }
    Some(b)
}

/// `v`: pairs of rays (x₁, y₁, x₂, y₂) over the focal length. `gate`: how far off a match
/// may be, squared, in the same units.
pub fn two_view(v: &[[f64; 4]], gate: f64, tries: usize, seed: u32) -> Option<View> {
    let n = v.len();
    if n < 16 {
        return None;
    }
    let some: Vec<[f64; 4]> = if n <= 256 { v.to_vec() } else { (0..256).map(|j| v[j * n / 256]).collect() };
    let mut rng = Rng(seed);
    let mut best: (f64, E) = (0.0, [0.0; 9]);
    let mut limit = tries;
    let mut k = 0;
    while k < limit {
        k += 1;
        let mut ix = [usize::MAX; 5];
        for i in 0..5 {
            ix[i] = loop {
                let c = rng.below(n);
                if !ix[..i].contains(&c) {
                    break c;
                }
            };
        }
        for e in five_point(&ix.map(|i| v[i])) {
            let (mut score, mut fit) = (0.0, 0);
            for p in &some {
                let s = 1.0 - sampson(&e, p) / gate;
                if s > 0.0 {
                    score += s;
                    fit += 1;
                }
            }
            if score > best.0 {
                best = (score, e);
                let share = fit as f64 / some.len() as f64;
                let need = 1e-4f64.ln() / (1.0 - share.powi(5)).max(1e-12).ln();
                limit = limit.min((need.ceil() as usize).max(16));
            }
        }
    }
    if best.0 <= 0.0 {
        return None;
    }
    let (turns, dir) = split(&best.1);
    let ways: [(M3, V3); 4] = std::array::from_fn(|c| (turns[c >> 1], scale(&dir, if c & 1 == 1 { -1.0 } else { 1.0 })));
    let mut front = [0; 4];
    for p in v.iter().filter(|p| sampson(&best.1, p) <= gate) {
        for (c, (r, t)) in ways.iter().enumerate() {
            let (a, b) = (mul(r, &[p[0], p[1], 1.0]), [p[2], p[3], 1.0]);
            let ab = cross(&a, &b);
            front[c] += (dot(&cross(&b, t), &ab) > 0.0 && dot(&cross(&a, t), &ab) > 0.0) as usize;
        }
    }
    let (mut r, mut t) = ways[(0..4).max_by_key(|c| (front[*c], 4 - c)).unwrap()];
    // Least squares on the turn and the direction; matches far off count less and less.
    for it in 0..12 {
        let u = unit(&cross(&t, &if t[0].abs() < 0.6 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
        let w = cross(&t, &u);
        let e = essential(&r, &t);
        let de: [E; 5] = std::array::from_fn(|k| match k {
            3 => essential(&r, &u),
            4 => essential(&r, &w),
            k => {
                let g: V3 = std::array::from_fn(|i| (i == k) as u8 as f64);
                let c: [V3; 3] = std::array::from_fn(|c| cross(&g, &[r[0][c], r[1][c], r[2][c]]));
                essential(&std::array::from_fn(|i| std::array::from_fn(|j| c[j][i])), &t)
            }
        });
        let (mut a, mut b) = ([[0.0; 5]; 5], [0.0; 5]);
        let far = gate * if it < 6 { 16.0 } else { 4.0 };
        for p in v {
            let line = |e: &E| (e[0] * p[0] + e[1] * p[1] + e[2], e[3] * p[0] + e[4] * p[1] + e[5], e[6] * p[0] + e[7] * p[1] + e[8], e[0] * p[2] + e[3] * p[3] + e[6], e[1] * p[2] + e[4] * p[3] + e[7]);
            let (l0, l1, l2, m0, m1) = line(&e);
            let d = (l0 * l0 + l1 * l1 + m0 * m0 + m1 * m1 + 1e-30).sqrt().recip();
            let x = (p[2] * l0 + p[3] * l1 + l2) * d;
            if x * x > far {
                continue;
            }
            let wt = 1.0 / (1.0 + x * x / (gate * 0.25)) / gate;
            let j: [f64; 5] = std::array::from_fn(|k| {
                let (a0, a1, a2, b0, b1) = line(&de[k]);
                (p[2] * a0 + p[3] * a1 + a2) * d - x * d * d * (l0 * a0 + l1 * a1 + m0 * b0 + m1 * b1)
            });
            for q in 0..5 {
                for s in 0..=q {
                    a[q][s] += wt * j[q] * j[s];
                }
                b[q] -= wt * j[q] * x;
            }
        }
        for q in 0..5 {
            a[q][q] = a[q][q] * 1.0001 + 1e-6;
        }
        let Some(s) = small(a, b) else { break };
        let size = s.iter().map(|v| v * v).sum::<f64>();
        let k = if size > 0.04 { 0.2 / size.sqrt() } else { 1.0 };
        r = upright(&matmul(&rodrigues(&[s[0] * k, s[1] * k, s[2] * k]), &r));
        t = unit(&add(&t, &add(&scale(&u, s[3] * k), &scale(&w, s[4] * k))));
        if size < 1e-16 {
            break;
        }
    }
    Some(judge(v, gate, r, t))
}

/// Which matches agree with this turn and direction, and how well.
pub fn judge(v: &[[f64; 4]], gate: f64, r: M3, t: V3) -> View {
    let e = essential(&r, &t);
    let (mut count, mut angle, mut score) = (0, 0.0, 0.0);
    let fits: Vec<bool> = v
        .iter()
        .map(|p| {
            let s = sampson(&e, p);
            if s >= gate {
                return false;
            }
            let (a, b) = (unit(&mul(&r, &[p[0], p[1], 1.0])), unit(&[p[2], p[3], 1.0]));
            let ab = cross(&a, &b);
            let an = norm(&ab).min(1.0).asin();
            let ok = (dot(&cross(&b, &t), &ab) > 0.0 && dot(&cross(&a, &t), &ab) > 0.0) || an <= 0.003;
            if ok {
                count += 1;
                angle += an;
                score += 1.0 - s / gate;
            }
            ok
        })
        .collect();
    View { r, t, fits, count, score, angle: angle / count.max(1) as f64 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu;

    #[test]
    fn finds_the_second_photo_among_wrong_matches() {
        // Windows' software card takes minutes over this shader, which runs through Metal alone.
        let card = gpu::Gpu::open(true).filter(|g| !(cfg!(windows) && g.card().software));
        let mut g = Rng(5);
        for turn in [0.1, 0.5, 1.0] {
            let r = rodrigues(&[0.1, turn, -0.05]);
            let c = [5.0 * turn.sin(), 0.3, 5.0 - 5.0 * turn.cos()];
            let t = scale(&mul(&r, &c), -1.0);
            let v: Vec<[f64; 4]> = (0..300)
                .map(|i| {
                    let p = [g.next() * 2.0 - 1.0, g.next() * 2.0 - 1.0, 4.0 + 2.0 * g.next()];
                    let q = add(&mul(&r, &p), &t);
                    let bad = i % 3 == 0;
                    let off = |g: &mut Rng| if bad { g.next() - 0.5 } else { (g.next() - 0.5) * 5e-4 };
                    [p[0] / p[2], p[1] / p[2], q[0] / q[2] + off(&mut g), q[1] / q[2] + off(&mut g)]
                })
                .collect();
            let mut all = vec![two_view(&v, 1e-6, 256, 7).unwrap()];
            if let Some(g) = &card {
                // The same pair four times, as seen through a bent lens of half the length.
                let bend = |x: f64, y: f64| { let s = (0..30).fold(1.0, |s, _| 1.0 - 0.08 * (x * x + y * y) * s * s); [x * s * 0.5, y * s * 0.5] };
                let points: Vec<[f32; 4]> = v.iter().map(|p| { let (a, b) = (bend(p[0], p[1]), bend(p[2], p[3])); [a[0], a[1], b[0], b[1]].map(|x| x as f32) }).collect();
                let jobs: Vec<_> = (0..4).map(|k| gpu::pairs::Job::new(0, 300, k, 256, 12, 0.5, [-0.32; 2], 1e-6)).collect();
                all.extend(gpu::pairs::search(g, &points, &jobs).unwrap().into_iter().map(|s| judge(&v, 1e-6, s.r, s.t)));
            }
            for f in all {
            let way = unit(&t);
            assert!((190..215).contains(&f.count) && dot(&f.t, &way) > 0.9995, "{turn}: {} {:?} {way:?}", f.count, f.t);
            assert!((0..3).all(|i| norm(&sub(&f.r[i], &r[i])) < 2e-3), "{turn}");
            }
        }
    }
}
