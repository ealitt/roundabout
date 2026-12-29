//! Brute-force matching of RootSIFT descriptors stored as bytes (value × 512).
//!
//! WebSfM widens the bytes to 32-bit floats and multiplies those. Every product and sum of
//! 128 of them is a whole number below 2^24, which such a float holds exactly, so whole
//! numbers give the same distances and the same matches. They are widened to 16 bits once,
//! and then one instruction multiplies eight and adds them up in pairs.
use core::arch::wasm32::*;

const DIM: usize = 128;
/// Rows of `b` compared in one go: they stay in the fastest cache.
const BLOCK: usize = 64;
const FAR: i32 = 1 << 30;

fn norms(d: &[u8], n: usize) -> Vec<i32> {
    (0..n).map(|i| d[i * DIM..(i + 1) * DIM].iter().map(|&v| v as i32 * v as i32).sum()).collect()
}

/// Best and second-best partner of each row: `best`, and the two scores ‖partner‖² − 2·dot.
struct Nearest {
    best: Vec<i32>,
    s1: Vec<i32>,
    s2: Vec<i32>,
}
impl Nearest {
    fn new(n: usize) -> Self {
        Nearest { best: vec![0; n], s1: vec![FAR; n], s2: vec![FAR; n] }
    }
    /// The distance of the best partner where it passes the ratio test. The comparison is
    /// made in 32-bit floats, as the engine makes it.
    fn passes(&self, i: usize, norm: i32, ratio_sq: f32) -> Option<f32> {
        let d1 = (norm + self.s1[i]).max(0) as f32;
        let d2 = (norm as i64 + self.s2[i] as i64).max(0) as f32;
        (d1 < ratio_sq * d2).then_some(d1)
    }
}

/// The dot products of four rows of `a` with one row of `b`.
#[inline(always)]
unsafe fn dots4(a: *const i16, b: *const i16) -> v128 {
    let mut acc = [i32x4_splat(0); 4];
    let mut k = 0;
    while k < DIM {
        let vb = v128_load(b.add(k) as *const v128);
        for (r, s) in acc.iter_mut().enumerate() {
            *s = i32x4_add(*s, i32x4_dot_i16x8(v128_load(a.add(r * DIM + k) as *const v128), vb));
        }
        k += 8;
    }
    let [p, q, r, s] = acc;
    let pq = i32x4_add(i32x4_shuffle::<0, 4, 1, 5>(p, q), i32x4_shuffle::<2, 6, 3, 7>(p, q)); // p02 q02 p13 q13
    let rs = i32x4_add(i32x4_shuffle::<0, 4, 1, 5>(r, s), i32x4_shuffle::<2, 6, 3, 7>(r, s));
    i32x4_add(i32x4_shuffle::<0, 1, 4, 5>(pq, rs), i32x4_shuffle::<2, 3, 6, 7>(pq, rs))
}

/// Matches `na` descriptors with `nb`, writes (index in a, index in b, distance) to `out`
/// (3 floats each, room for `na`) and returns how many. `mutual`: both must be each
/// other's best.
#[no_mangle]
pub unsafe extern "C" fn match_bytes(a: *const u8, na: usize, b: *const u8, nb: usize, ratio: f32, mutual: u32, out: *mut f32) -> usize {
    let da = core::slice::from_raw_parts(a, na * DIM);
    let db = core::slice::from_raw_parts(b, nb * DIM);
    let (norm_a, norm_b) = (norms(da, na), norms(db, nb));
    let ratio_sq = ratio * ratio;
    let mut rows = Nearest::new(na.div_ceil(4) * 4);
    let mut cols = Nearest::new(nb);

    // Rows of `a` go in groups of four. The last group is filled up; the filling never scores.
    let groups = na.div_ceil(4) * 4;
    let mut wide_a: Vec<i16> = da.iter().map(|&v| v as i16).collect();
    wide_a.resize(groups * DIM, 0);
    let wide_b: Vec<i16> = db.iter().map(|&v| v as i16).collect();
    let mut padded = norm_a.clone();
    padded.resize(groups, FAR);

    let mut j0 = 0;
    while j0 < nb {
        let j1 = (j0 + BLOCK).min(nb);
        let mut q = 0;
        while q < na {
            let pa = wide_a.as_ptr().add(q * DIM);
            let na4 = v128_load(padded.as_ptr().add(q) as *const v128);
            let mut s1 = v128_load(rows.s1.as_ptr().add(q) as *const v128);
            let mut s2 = v128_load(rows.s2.as_ptr().add(q) as *const v128);
            let mut best = v128_load(rows.best.as_ptr().add(q) as *const v128);
            for j in j0..j1 {
                let twice = i32x4_shl(dots4(pa, wide_b.as_ptr().add(j * DIM)), 1);
                let s = i32x4_sub(i32x4_splat(*norm_b.get_unchecked(j)), twice);
                let first = i32x4_lt(s, s1);
                s2 = v128_bitselect(s1, i32x4_min(s, s2), first);
                s1 = i32x4_min(s, s1);
                best = v128_bitselect(i32x4_splat(j as i32), best, first);
                if mutual != 0 {
                    let c = i32x4_sub(na4, twice);
                    if v128_any_true(i32x4_lt(c, i32x4_splat(*cols.s2.get_unchecked(j)))) {
                        let c = [i32x4_extract_lane::<0>(c), i32x4_extract_lane::<1>(c), i32x4_extract_lane::<2>(c), i32x4_extract_lane::<3>(c)];
                        for (t, &v) in c.iter().enumerate() {
                            if v < cols.s1[j] {
                                cols.s2[j] = cols.s1[j];
                                cols.s1[j] = v;
                                cols.best[j] = (q + t) as i32;
                            } else if v < cols.s2[j] {
                                cols.s2[j] = v;
                            }
                        }
                    }
                }
            }
            v128_store(rows.s1.as_mut_ptr().add(q) as *mut v128, s1);
            v128_store(rows.s2.as_mut_ptr().add(q) as *mut v128, s2);
            v128_store(rows.best.as_mut_ptr().add(q) as *mut v128, best);
            q += 4;
        }
        j0 = j1;
    }

    let mut n = 0;
    for i in 0..na {
        let Some(d) = rows.passes(i, norm_a[i], ratio_sq) else { continue };
        let j = rows.best[i] as usize;
        if mutual != 0 && (cols.best[j] as usize != i || cols.passes(j, norm_b[j], ratio_sq).is_none()) {
            continue;
        }
        *out.add(3 * n) = i as f32;
        *out.add(3 * n + 1) = j as f32;
        *out.add(3 * n + 2) = d.sqrt() / 512.0;
        n += 1;
    }
    n
}
