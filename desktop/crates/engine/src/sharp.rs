//! How sharp a picture is, and which video frames and photos are worth using.
//!
//! The measure follows what Spirula Studio documents for its frame filter: the picture
//! shrunk to 512 × 512 gray, its mean taken off, and the variance of a 3 × 3 Laplacian. The
//! choice is by moment, not by a fixed limit: of the frames around each moment the sharpest
//! stays. Written from the documentation; no code of theirs is in here.

pub const SIDE: usize = 512;

/// Variance of the Laplacian of a `w` × `h` gray picture, over its own contrast, so a dim
/// frame isn't taken for a blurry one.
pub fn sharpness(gray: &[u8], w: usize, h: usize) -> f64 {
    if w < 3 || h < 3 {
        return 0.0;
    }
    let (mut sum, mut square, mut lap, mut lap2) = (0u64, 0u64, 0i64, 0u64);
    for &v in gray {
        sum += v as u64;
        square += (v as u64) * v as u64;
    }
    for y in 1..h - 1 {
        let (up, row, down) = (&gray[(y - 1) * w..y * w], &gray[y * w..(y + 1) * w], &gray[(y + 1) * w..(y + 2) * w]);
        for x in 1..w - 1 {
            let l = 4 * row[x] as i32 - row[x - 1] as i32 - row[x + 1] as i32 - up[x] as i32 - down[x] as i32;
            lap += l as i64;
            lap2 += (l * l) as u64;
        }
    }
    let n = gray.len() as f64;
    let m = ((w - 2) * (h - 2)) as f64;
    let var = square as f64 / n - (sum as f64 / n).powi(2);
    let edge = lap2 as f64 / m - (lap as f64 / m).powi(2);
    edge / var.max(25.0).sqrt()
}

/// Mean brightness, and the share of pixels burnt out or black.
pub fn exposure(gray: &[u8]) -> (f64, f64) {
    let (mut sum, mut lost) = (0u64, 0u64);
    for &v in gray {
        sum += v as u64;
        lost += (v < 6 || v > 249) as u64;
    }
    (sum as f64 / gray.len().max(1) as f64, lost as f64 / gray.len().max(1) as f64)
}

/// A 32 × 32 thumbnail with its mean taken off, to tell how far the view moved.
pub fn thumb(gray: &[u8], w: usize, h: usize) -> Vec<f32> {
    const N: usize = 32;
    let mut sum = [0f32; N * N];
    let mut n = [0f32; N * N];
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let k = (y * N / h) * N + x * N / w;
            sum[k] += gray[y * w + x] as f32;
            n[k] += 1.0;
        }
    }
    let mut out: Vec<f32> = sum.iter().zip(&n).map(|(s, n)| s / n.max(1.0)).collect();
    let mean = out.iter().sum::<f32>() / out.len() as f32;
    out.iter_mut().for_each(|v| *v -= mean);
    out
}
pub fn moved(a: &[f32], b: &[f32]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs() as f64).sum::<f64>() / a.len() as f64
}

/// One candidate frame of a video.
#[derive(Clone, Debug)]
pub struct Sample {
    pub t: f64,
    pub sharp: f64,
    /// How far the view has moved since the start, in the units of `moved`.
    pub travel: f64,
    pub lost: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Why {
    Kept,
    /// A sharper frame of the same moment was taken.
    Sharper,
    Blurry,
    /// The view hardly moved since the last one.
    Still,
    /// Mostly black or burnt out.
    Exposure,
}

/// Which frames to use, one reason per sample. The clip is cut into `count` moments, half by
/// time and half by how far the view moved, so that a pause doesn't use up the frames. The
/// sharpest frame of each moment stays, unless it is blurry next to its surroundings.
/// `strict`: 0 keeps everything, 1 is usual, 2 is picky.
pub fn pick(samples: &[Sample], count: usize, strict: f64) -> Vec<Why> {
    let n = samples.len();
    let mut why = vec![Why::Sharper; n];
    if n == 0 || count == 0 {
        return why;
    }
    let (first, last) = (&samples[0], &samples[n - 1]);
    let time = (last.t - first.t).max(1e-9);
    let way = last.travel - first.travel;
    let along = |s: &Sample| {
        let t = (s.t - first.t) / time;
        if way > 1.0 { 0.5 * t + 0.5 * (s.travel - first.travel) / way } else { t }
    };
    let window = (n / 8).max(8);
    let typical = |i: usize| crate::math::median(samples[i.saturating_sub(window)..(i + window + 1).min(n)].iter().map(|s| s.sharp).collect());
    let mut best: Vec<Option<usize>> = vec![None; count.min(n)];
    let m = best.len();
    for (i, s) in samples.iter().enumerate() {
        if strict > 0.0 && s.lost > 0.85 {
            why[i] = Why::Exposure;
            continue;
        }
        let w = ((along(s) * m as f64) as usize).min(m - 1);
        if best[w].is_none_or(|b| s.sharp > samples[b].sharp) {
            best[w] = Some(i);
        }
    }
    let step = way / m as f64;
    let mut before: Option<f64> = None;
    for i in best.into_iter().flatten() {
        if strict > 0.0 && samples[i].sharp < 0.6 * strict.min(1.6) * typical(i) {
            why[i] = Why::Blurry;
        } else if strict > 0.0 && before.is_some_and(|t| samples[i].travel - t < (0.08 * step).min(0.6)) {
            why[i] = Why::Still;
        } else {
            why[i] = Why::Kept;
            before = Some(samples[i].travel);
        }
    }
    why
}

/// Photos have no spares, so only clear failures go: under a quarter of the usual sharpness
/// at `strict` 1.
pub fn pick_photos(sharp: &[f64], strict: f64) -> Vec<bool> {
    let usual = crate::math::median(sharp.iter().copied().filter(|v| *v > 0.0).collect());
    sharp.iter().map(|v| strict <= 0.0 || usual <= 0.0 || v / usual >= 0.25 * strict).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blurred_picture_is_less_sharp() {
        let (w, h) = (64usize, 64usize);
        let sharp: Vec<u8> = (0..w * h).map(|i| if (i % w / 4 + i / w / 4) % 2 == 0 { 40 } else { 200 }).collect();
        let blurred: Vec<u8> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let mut s = 0u32;
                for dy in 0..5 {
                    for dx in 0..5 {
                        s += sharp[(y + dy).saturating_sub(2).min(h - 1) * w + (x + dx).saturating_sub(2).min(w - 1)] as u32;
                    }
                }
                (s / 25) as u8
            })
            .collect();
        assert!(sharpness(&sharp, w, h) > 3.0 * sharpness(&blurred, w, h));
    }

    #[test]
    fn the_sharpest_of_each_moment_stays_and_pauses_do_not_count() {
        // Ten seconds, the camera still for the middle four; every third frame is sharp.
        let samples: Vec<Sample> = (0..100)
            .map(|i| {
                let t = i as f64 / 10.0;
                let travel = if t < 3.0 { t * 10.0 } else if t < 7.0 { 30.0 } else { 30.0 + (t - 7.0) * 10.0 };
                Sample { t, sharp: if i % 3 == 0 { 10.0 } else { 7.0 }, travel, lost: 0.0 }
            })
            .collect();
        let why = pick(&samples, 20, 1.0);
        let kept: Vec<usize> = (0..100).filter(|i| why[*i] == Why::Kept).collect();
        assert!(kept.iter().filter(|i| samples[**i].sharp == 10.0).count() * 10 >= kept.len() * 9);
        let still = kept.iter().filter(|i| (32..68).contains(*i)).count();
        assert!(still <= 2, "{still} frames of a view that stood still");
        assert!(kept.len() >= 12);
    }

    #[test]
    fn a_blurry_stretch_is_left_out() {
        let samples: Vec<Sample> = (0..60).map(|i| Sample { t: i as f64, sharp: if (20..26).contains(&i) { 1.0 } else { 10.0 }, travel: i as f64 * 5.0, lost: 0.0 }).collect();
        let why = pick(&samples, 30, 1.0);
        assert!((20..26).all(|i| why[i] != Why::Kept));
        assert!(pick(&samples, 30, 0.0).iter().filter(|w| **w == Why::Kept).count() == 30);
    }
}
