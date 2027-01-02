//! Solving dense symmetric systems on all cores.
use multiversion::multiversion;
use rayon::prelude::*;

#[multiversion(targets("x86_64+avx512f", "x86_64+avx2+fma", "aarch64+neon"))]
fn dot(a: &[f64], b: &[f64]) -> f64 {
    let mut s = [0.0f64; 16];
    let (ca, cb) = (a.chunks_exact(16), b.chunks_exact(16));
    let rest: f64 = ca.remainder().iter().zip(cb.remainder()).map(|(x, y)| x * y).sum();
    for (x, y) in ca.zip(cb) {
        for k in 0..16 {
            s[k] += x[k] * y[k];
        }
    }
    s.iter().sum::<f64>() + rest
}

/// A = L·Lᵀ in place, in the lower half of `a` (rows one after another). False when A has
/// no such root.
pub fn factor(a: &mut [f64], n: usize) -> bool {
    const B: usize = 48;
    for from in (0..n).step_by(B) {
        let to = (from + B).min(n);
        let (top, below) = a.split_at_mut(to * n);
        for i in from..to {
            let (done, rest) = top.split_at_mut(i * n);
            let row = &mut rest[..n];
            for j in from..i {
                let other = &done[j * n..j * n + n];
                row[j] = (row[j] - dot(&row[..j], &other[..j])) / other[j];
            }
            let d = row[i] - dot(&row[..i], &row[..i]);
            if d.is_nan() || d <= 0.0 {
                return false;
            }
            row[i] = d.sqrt();
        }
        let top = &*top;
        below.par_chunks_mut(n).with_min_len(4).for_each(|row| {
            for j in from..to {
                let other = &top[j * n..j * n + n];
                row[j] = (row[j] - dot(&row[..j], &other[..j])) / other[j];
            }
        });
    }
    true
}

/// L·Lᵀ·x = b for `w` right-hand sides side by side.
pub fn back(l: &[f64], n: usize, b: &mut [f64], w: usize) {
    for i in 0..n {
        let row = &l[i * n..i * n + i + 1];
        for c in 0..w {
            let mut s = b[i * w + c];
            for (k, v) in row[..i].iter().enumerate() {
                s -= v * b[k * w + c];
            }
            b[i * w + c] = s / row[i];
        }
    }
    for i in (0..n).rev() {
        let row = &l[i * n..i * n + i + 1];
        for c in 0..w {
            let x = b[i * w + c] / row[i];
            b[i * w + c] = x;
            for (k, v) in row[..i].iter().enumerate() {
                b[k * w + c] -= v * x;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn solves_what_it_is_given() {
        let n = 130;
        let mut g = crate::math::Rng(3);
        let m: Vec<f64> = (0..n * n).map(|_| g.next() - 0.5).collect();
        let a: Vec<f64> = (0..n * n).map(|k| (0..n).map(|q| m[k / n * n + q] * m[k % n * n + q]).sum::<f64>() + if k / n == k % n { 0.1 } else { 0.0 }).collect();
        let want: Vec<f64> = (0..n * 2).map(|k| k as f64 - 40.0).collect();
        let mut b: Vec<f64> = (0..n * 2).map(|k| (0..n).map(|q| a[k / 2 * n + q] * want[q * 2 + k % 2]).sum()).collect();
        let mut l = a.clone();
        assert!(super::factor(&mut l, n));
        super::back(&l, n, &mut b, 2);
        assert!(b.iter().zip(&want).all(|(x, y)| (x - y).abs() < 1e-6));
        l[0] = -1.0;
        assert!(!super::factor(&mut l, n));
    }
}
