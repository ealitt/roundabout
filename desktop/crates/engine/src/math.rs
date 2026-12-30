//! Small vectors and matrices, just enough for cameras.

pub type V3 = [f64; 3];
pub type M3 = [[f64; 3]; 3];
pub const I3: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

#[inline(always)]
pub fn dot(a: &V3, b: &V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline(always)]
pub fn sub(a: &V3, b: &V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline(always)]
pub fn add(a: &V3, b: &V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline(always)]
pub fn scale(a: &V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
#[inline(always)]
pub fn cross(a: &V3, b: &V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
#[inline(always)]
pub fn norm(a: &V3) -> f64 {
    dot(a, a).sqrt()
}
pub fn unit(a: &V3) -> V3 {
    scale(a, 1.0 / norm(a).max(1e-300))
}
#[inline(always)]
pub fn mul(m: &M3, v: &V3) -> V3 {
    [dot(&m[0], v), dot(&m[1], v), dot(&m[2], v)]
}
/// mᵀ·v
#[inline(always)]
pub fn tmul(m: &M3, v: &V3) -> V3 {
    std::array::from_fn(|k| m[0][k] * v[0] + m[1][k] * v[1] + m[2][k] * v[2])
}
pub fn matmul(a: &M3, b: &M3) -> M3 {
    std::array::from_fn(|r| std::array::from_fn(|c| a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c]))
}
pub fn transpose(a: &M3) -> M3 {
    std::array::from_fn(|r| std::array::from_fn(|c| a[c][r]))
}
/// A·x = b, or None when A is flat.
pub fn solve3(a: &M3, b: &V3) -> Option<V3> {
    let det = dot(&a[0], &cross(&a[1], &a[2]));
    if det.abs() < 1e-300 || !det.is_finite() {
        return None;
    }
    let col = |k: usize| -> M3 { std::array::from_fn(|r| std::array::from_fn(|c| if c == k { b[r] } else { a[r][c] })) };
    Some(std::array::from_fn(|k| {
        let m = col(k);
        dot(&m[0], &cross(&m[1], &m[2])) / det
    }))
}
pub fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let k = v.len() / 2;
    *v.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1
}
/// Two unit directions across `n`.
pub fn basis(n: &V3) -> (V3, V3) {
    let pick = if n[0].abs() < 0.8 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let e1 = unit(&sub(&pick, &scale(n, dot(&pick, n))));
    (e1, cross(n, &e1))
}

/// A repeatable random source: the same photos always give the same model.
pub struct Rng(pub u32);
impl Rng {
    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = (self.0 ^ (self.0 >> 15)).wrapping_mul(1 | self.0);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        ((t ^ (t >> 14)) as f64) / 4294967296.0
    }
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() * n as f64) as usize).min(n.saturating_sub(1))
    }
}
