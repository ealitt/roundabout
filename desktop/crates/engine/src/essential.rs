//! How two photos of known focal length were taken relative to each other: the five-point
//! method (Nistér 2004, in the action-matrix form of Stewénius, Engels and Nistér 2006)
//! inside a random search. Unlike a fundamental matrix it also works on flat scenes.
use crate::math::*;
use nalgebra::{DMatrix, Matrix3, SMatrix};

/// The cubic monomials in x, y, z that get eliminated, then the ten that remain.
const MONO: [[u8; 3]; 20] = [
    [3, 0, 0], [2, 1, 0], [2, 0, 1], [1, 2, 0], [1, 1, 1], [1, 0, 2], [0, 3, 0], [0, 2, 1], [0, 1, 2], [0, 0, 3],
    [2, 0, 0], [1, 1, 0], [1, 0, 1], [0, 2, 0], [0, 1, 1], [0, 0, 2], [1, 0, 0], [0, 1, 0], [0, 0, 1], [0, 0, 0],
];
type Poly = [f64; 20];

const PRODUCT: [[u8; 20]; 20] = {
    let mut t = [[255u8; 20]; 20];
    let mut i = 0;
    while i < 20 {
        let mut j = 0;
        while j < 20 {
            let mut k = 0;
            while k < 20 {
                if MONO[i][0] + MONO[j][0] == MONO[k][0] && MONO[i][1] + MONO[j][1] == MONO[k][1] && MONO[i][2] + MONO[j][2] == MONO[k][2] {
                    t[i][j] = k as u8;
                }
                k += 1;
            }
            j += 1;
        }
        i += 1;
    }
    t
};
/// p·q for p of degree one or two (from index `from`) and q of degree one.
fn times(p: &Poly, q: &Poly, from: usize) -> Poly {
    let mut out = [0.0; 20];
    for i in from..20 {
        for j in 16..20 {
            out[PRODUCT[i][j] as usize] += p[i] * q[j];
        }
    }
    out
}

/// Every essential matrix through five pairs of rays (x, y in units of the focal length).
pub fn five_point(a: &[[f64; 2]; 5], b: &[[f64; 2]; 5]) -> Vec<M3> {
    let mut q = SMatrix::<f64, 9, 9>::zeros();
    for i in 0..5 {
        let (u, v) = ([a[i][0], a[i][1], 1.0], [b[i][0], b[i][1], 1.0]);
        let row: [f64; 9] = std::array::from_fn(|k| v[k / 3] * u[k % 3]);
        for r in 0..9 {
            for c in 0..9 {
                q[(r, c)] += row[r] * row[c];
            }
        }
    }
    // The four directions the five rows leave free.
    let eig = q.symmetric_eigen();
    let mut order: Vec<usize> = (0..9).collect();
    order.sort_by(|x, y| eig.eigenvalues[*x].total_cmp(&eig.eigenvalues[*y]));
    // E = x·N0 + y·N1 + z·N2 + N3, each entry a polynomial.
    let e: [[Poly; 3]; 3] = std::array::from_fn(|r| {
        std::array::from_fn(|c| {
            let mut p = [0.0; 20];
            for k in 0..4 {
                p[16 + k] = eig.eigenvectors[(r * 3 + c, order[k])];
            }
            p
        })
    });
    let mut rows = DMatrix::<f64>::zeros(10, 20);
    let mut put = |at: usize, p: &Poly| (0..20).for_each(|c| rows[(at, c)] = p[c]);
    let minus = |a: Poly, b: &Poly| -> Poly { std::array::from_fn(|i| a[i] - b[i]) };
    let plus = |a: Poly, b: &Poly| -> Poly { std::array::from_fn(|i| a[i] + b[i]) };
    // det E = 0
    let minor = |r1: usize, r2: usize, c1: usize, c2: usize| minus(times(&e[r1][c1], &e[r2][c2], 16), &times(&e[r1][c2], &e[r2][c1], 16));
    let det = plus(minus(times(&minor(1, 2, 1, 2), &e[0][0], 10), &times(&minor(1, 2, 0, 2), &e[0][1], 10)), &times(&minor(1, 2, 0, 1), &e[0][2], 10));
    put(0, &det);
    // E·Eᵀ·E − ½·trace(E·Eᵀ)·E = 0
    let eet: [[Poly; 3]; 3] = std::array::from_fn(|r| std::array::from_fn(|c| (0..3).fold([0.0; 20], |s, k| plus(s, &times(&e[r][k], &e[c][k], 16)))));
    let half: Poly = std::array::from_fn(|i| 0.5 * (eet[0][0][i] + eet[1][1][i] + eet[2][2][i]));
    for r in 0..3 {
        for c in 0..3 {
            let sum = (0..3).fold([0.0; 20], |s, k| plus(s, &times(&eet[r][k], &e[k][c], 10)));
            put(1 + r * 3 + c, &minus(sum, &times(&half, &e[r][c], 10)));
        }
    }
    // The cubics in terms of the ten smaller monomials.
    let Some(b10) = rows.columns(0, 10).into_owned().lu().solve(&rows.columns(10, 10).into_owned()) else { return vec![] };
    // Multiplying by x, as a matrix on those ten: its eigenvalues are the solutions' x.
    let mut act = SMatrix::<f64, 10, 10>::zeros();
    for (r, k) in [(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)] {
        for c in 0..10 {
            act[(r, c)] = -b10[(k, c)];
        }
    }
    act[(6, 0)] = 1.0; // x·x
    act[(7, 1)] = 1.0; // x·y
    act[(8, 2)] = 1.0; // x·z
    act[(9, 6)] = 1.0; // x·1
    let Some(schur) = nalgebra::Schur::try_new(act, 1e-14, 300) else { return vec![] };
    let mut out = vec![];
    for x in schur.complex_eigenvalues().iter() {
        if x.im.abs() > 1e-6 * (1.0 + x.re.abs()) {
            continue;
        }
        // Its vector, by two steps of inverse iteration.
        let mut m = act;
        let shift = x.re + 1e-10 * (1.0 + x.re.abs());
        (0..10).for_each(|i| m[(i, i)] -= shift);
        let lu = m.lu();
        let mut v = SMatrix::<f64, 10, 1>::repeat(1.0);
        let mut ok = true;
        for _ in 0..2 {
            match lu.solve(&v) {
                Some(s) if s.norm().is_finite() && s.norm() > 0.0 => v = s / s.norm(),
                _ => ok = false,
            }
        }
        if !ok || v[9].abs() < 1e-12 {
            continue;
        }
        let w = [v[6] / v[9], v[7] / v[9], v[8] / v[9], 1.0];
        out.push(std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|k| w[k] * e[r][c][16 + k]).sum())));
    }
    out
}

/// Squared distance of a pair from its epipolar lines, to first order.
#[inline(always)]
fn sampson(e: &M3, a: &[f64; 2], b: &[f64; 2]) -> f64 {
    let (u, v) = ([a[0], a[1], 1.0], [b[0], b[1], 1.0]);
    let l = mul(e, &u);
    let m = tmul(e, &v);
    let d = dot(&v, &l);
    d * d / (l[0] * l[0] + l[1] * l[1] + m[0] * m[0] + m[1] * m[1]).max(1e-300)
}

/// The best essential matrix for the pairs. `gate`: how far off a pair may be, over the
/// focal length. → (E, how many fit)
pub fn search(a: &[[f64; 2]], b: &[[f64; 2]], gate: f64, tries: usize) -> Option<(M3, usize)> {
    let n = a.len();
    if n < 8 {
        return None;
    }
    let g2 = gate * gate;
    let mut rng = Rng(n as u32 * 31 + 7);
    let mut best: Option<(M3, f64, usize)> = None;
    let mut limit = tries;
    let mut t = 0;
    while t < limit {
        t += 1;
        let mut pick = [0usize; 5];
        for k in 0..5 {
            loop {
                let i = rng.below(n);
                if !pick[..k].contains(&i) {
                    pick[k] = i;
                    break;
                }
            }
        }
        for e in five_point(&pick.map(|i| a[i]), &pick.map(|i| b[i])) {
            let (mut cost, mut fit) = (0.0, 0);
            for i in 0..n {
                let d = sampson(&e, &a[i], &b[i]);
                cost += d.min(g2);
                fit += (d < g2) as usize;
            }
            if best.as_ref().is_none_or(|x| cost < x.1) {
                best = Some((e, cost, fit));
                let share = fit as f64 / n as f64;
                let need = (0.001f64).ln() / (1.0 - share.powi(5)).max(1e-12).ln();
                limit = limit.min((need.ceil() as usize).max(12));
            }
        }
    }
    best.map(|(e, _, n)| (e, n))
}

/// The four ways to read an essential matrix as a turn and a direction.
pub fn poses(e: &M3) -> Vec<(M3, V3)> {
    let m = Matrix3::from_fn(|r, c| e[r][c]);
    let svd = m.svd(true, true);
    let (Some(mut u), Some(mut vt)) = (svd.u, svd.v_t) else { return vec![] };
    // The smallest singular value last.
    let s = svd.singular_values;
    let least = (0..3).min_by(|a, b| s[*a].total_cmp(&s[*b])).unwrap();
    if least != 2 {
        u.swap_columns(least, 2);
        vt.swap_rows(least, 2);
    }
    if u.determinant() < 0.0 {
        u = -u;
    }
    if vt.determinant() < 0.0 {
        vt = -vt;
    }
    let w = Matrix3::new(0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0);
    let t = [u[(0, 2)], u[(1, 2)], u[(2, 2)]];
    let mut out = vec![];
    for r in [u * w * vt, u * w.transpose() * vt] {
        let r: M3 = std::array::from_fn(|i| std::array::from_fn(|j| r[(i, j)]));
        out.push((r, t));
        out.push((r, scale(&t, -1.0)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_how_two_cameras_stand() {
        let mut rng = Rng(5);
        let (s, c) = (0.3f64.sin(), 0.3f64.cos());
        let r: M3 = [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]];
        let t = unit(&[-0.9, 0.1, 0.2]);
        let (mut a, mut b) = (vec![], vec![]);
        for i in 0..120 {
            // A third of the pairs are wrong.
            let p = [rng.next() * 4.0 - 2.0, rng.next() * 4.0 - 2.0, 5.0 + 2.0 * rng.next()];
            let q = add(&mul(&r, &p), &t);
            a.push([p[0] / p[2], p[1] / p[2]]);
            b.push(if i % 3 == 0 { [rng.next() - 0.5, rng.next() - 0.5] } else { [q[0] / q[2], q[1] / q[2]] });
        }
        let (e, n) = search(&a, &b, 1e-3, 500).unwrap();
        assert!(n >= 80, "{n} fit");
        let best = poses(&e).into_iter().map(|(rr, tt)| (0..3).map(|i| norm(&sub(&rr[i], &r[i]))).sum::<f64>() + norm(&sub(&tt, &t))).fold(9.0, f64::min);
        assert!(best < 1e-4, "off by {best}");
    }

    #[test]
    fn works_on_a_flat_scene() {
        let mut rng = Rng(9);
        let (s, c) = (0.4f64.sin(), 0.4f64.cos());
        let r: M3 = [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]];
        let t = unit(&[0.2, 1.0, 0.1]);
        let (mut a, mut b) = (vec![], vec![]);
        for _ in 0..60 {
            let (x, y) = (rng.next() * 4.0 - 2.0, rng.next() * 4.0 - 2.0);
            let p = [x, y, 6.0 + 0.2 * x - 0.1 * y];
            let q = add(&mul(&r, &p), &t);
            a.push([p[0] / p[2], p[1] / p[2]]);
            b.push([q[0] / q[2], q[1] / q[2]]);
        }
        let (_, n) = search(&a, &b, 1e-3, 300).unwrap();
        assert_eq!(n, 60);
    }
}
