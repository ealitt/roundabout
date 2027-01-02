//! Clouds of points for other programs: from a finished scan, or from a file of Gaussian
//! splats (splat.rs). Each point has one plain color, or the whole cloud has one, or none.
use crate::export::write;
use crate::fuse::Cloud;
use crate::math::Rng;
use crate::model::Scan;
use crate::solid::{bounds, normals, Map, Mesh};
use anyhow::{bail, Result};
use rayon::prelude::*;
use std::path::{Path, PathBuf};

/// (ending, name, what it is good for)
pub const FORMATS: &[(&str, &str, &str)] = &[
    ("ply", "PLY", "CloudCompare, MeshLab, Blender and most others"),
    ("xyz", "XYZ", "Plain text, one point a line, for any program"),
    ("pcd", "PCD", "Point Cloud Library, ROS and Open3D"),
    ("las", "LAS", "Surveying and CAD, such as ReCap and QGIS"),
    ("glb", "GLB", "Web pages and viewers"),
];
/// The most points a cloud may have.
pub const MOST: usize = 20_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Color {
    /// What the photos show, or what the splats are colored.
    #[default]
    Own,
    One([u8; 3]),
    /// Positions and directions only: the smallest files.
    None,
}
impl Color {
    /// "own", "none" or a color such as "#d08040".
    pub fn of(text: &str) -> Result<Color> {
        let t = text.trim();
        let hex = t.trim_start_matches('#');
        match t {
            "own" | "photo" => Ok(Color::Own),
            "none" => Ok(Color::None),
            _ if hex.len() == 6 && hex.bytes().all(|c| c.is_ascii_hexdigit()) => Ok(Color::One(std::array::from_fn(|k| u8::from_str_radix(&hex[k * 2..k * 2 + 2], 16).unwrap()))),
            _ => bail!("A color is own, none, or six digits such as #d08040"),
        }
    }
}

/// Which points of a scan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum From {
    /// Spread evenly over the finished surface.
    #[default]
    Surface,
    /// What the photos measured, as it was before it became a surface.
    Measured,
}

/// Points of a scan as it stands: turned, cropped and at its size. `count`: about how many,
/// and for measured points at most how many.
pub fn of_scan(scan: &Scan, from: From, count: usize) -> Result<Cloud> {
    let count = count.clamp(1, MOST);
    let f = scan.finished(true);
    if f.solid.tri.is_empty() {
        bail!("The crop box leaves nothing of the model. Make it larger.");
    }
    if from == From::Measured {
        let Some(c) = &scan.points else { bail!("This scan was built before Roundabout kept its measured points. Build it again, or take points from its surface.") };
        return Ok(thin(&scan.place_points(c, &f), count));
    }
    let mut all = Cloud::default();
    // Three times as many at random, of which an even share stays.
    let parts: Vec<(&Mesh, Option<&crate::paint::Wrapped>)> = match &f.wrapped {
        Some(w) => vec![(&f.caps, None), (&f.solid, Some(w))],
        None => vec![(&f.solid, None)],
    };
    let area = |pos: &[[f32; 3]], tri: &[[u32; 3]]| -> Vec<f64> {
        let mut s = 0.0;
        tri.iter().map(|t| { s += size(t.map(|i| pos[i as usize])); s }).collect()
    };
    let sums: Vec<Vec<f64>> = parts.iter().map(|(m, w)| w.map_or_else(|| area(&m.pos, &m.tri), |w| area(&w.pos, &w.tri))).collect();
    let total: f64 = sums.iter().filter_map(|s| s.last()).sum();
    let mut rng = Rng(5);
    for ((m, w), sums) in parts.iter().zip(&sums) {
        let Some(own) = sums.last() else { continue };
        let n = (count as f64 * 3.0 * own / total).round() as usize;
        let (pos, tri) = w.map_or((&m.pos, &m.tri), |w| (&w.pos, &w.tri));
        // Corners along the seams of the picture stand twice; they share one direction.
        let nrm = welded(pos, tri);
        let at: Vec<(f64, f64, f64)> = (0..n).map(|k| ((k as f64 + rng.next()) / n as f64 * own, rng.next(), rng.next())).collect();
        let found: Vec<([f32; 3], [f32; 3], [u8; 3])> = at
            .par_iter()
            .map(|(s, u, v)| {
                let t = tri[sums.partition_point(|x| x < s).min(tri.len() - 1)].map(|i| i as usize);
                let r = u.sqrt();
                let k = [1.0 - r, r * (1.0 - v), r * v].map(|x| x as f32);
                let mix = |of: &dyn Fn(usize) -> [f32; 3]| -> [f32; 3] { let p = t.map(of); std::array::from_fn(|a| p[0][a] * k[0] + p[1][a] * k[1] + p[2][a] * k[2]) };
                let c = match w {
                    Some(w) => {
                        let uv = mix(&|i| [w.uv[i][0], w.uv[i][1], 0.0]);
                        let (x, y) = ((uv[0] * w.picture.width() as f32) as u32, (uv[1] * w.picture.height() as f32) as u32);
                        w.picture.get_pixel(x.min(w.picture.width() - 1), y.min(w.picture.height() - 1)).0
                    }
                    None => mix(&|i| m.col[i].map(|v| v as f32)).map(|v| v.round() as u8),
                };
                (mix(&|i| pos[i]), unit(mix(&|i| nrm[i])), c)
            })
            .collect();
        for (p, n, c) in found {
            all.pos.push(p);
            all.nrm.push(n);
            all.col.push(c);
        }
    }
    Ok(thin(&all, count))
}
fn size(t: [[f32; 3]; 3]) -> f64 {
    let d = |a: usize| -> [f64; 3] { std::array::from_fn(|k| (t[a][k] - t[0][k]) as f64) };
    crate::math::norm(&crate::math::cross(&d(1), &d(2))) / 2.0
}
fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-20);
    v.map(|x| x / l)
}
fn welded(pos: &[[f32; 3]], tri: &[[u32; 3]]) -> Vec<[f32; 3]> {
    let mut first: Map<u128, u32> = Map::default();
    let to: Vec<u32> = pos.iter().enumerate().map(|(i, p)| *first.entry(p.iter().fold(0, |k, v| k << 32 | v.to_bits() as u128)).or_insert(i as u32)).collect();
    let n = normals(&Mesh { pos: pos.to_vec(), col: vec![], tri: tri.iter().map(|t| t.map(|i| to[i as usize])).collect() });
    to.iter().map(|i| n[*i as usize]).collect()
}

/// About `count` of the points, as evenly spread as they allow: no two closer than a distance
/// that is found by trying.
pub fn thin(all: &Cloud, count: usize) -> Cloud {
    if all.len() <= count {
        return all.clone();
    }
    let (lo, hi) = bounds(&all.pos);
    let long = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f32::max).max(1e-20);
    // In an order without a pattern, so that no direction shows.
    let mut order: Vec<u32> = (0..all.len() as u32).collect();
    let mut rng = Rng(9);
    for i in (1..order.len()).rev() {
        order.swap(i, (rng.next() * (i + 1) as f64) as usize);
    }
    // The distance is looked for on a part of the blocks of space alone when there are many.
    let part = |p: &[f32; 3]| p.iter().zip(&lo).fold(7u32, |h, (v, l)| (h ^ ((v - l) / long * 24.0) as u32).wrapping_mul(0x9E37_79B1).rotate_left(13)) % 8 == 0;
    let some: Vec<u32> = if all.len() > 400_000 { order.iter().copied().filter(|i| part(&all.pos[*i as usize])).collect() } else { vec![] };
    let (try_on, want) = if some.len() > 50_000 { (&some, count as f32 * some.len() as f32 / all.len() as f32) } else { (&order, count as f32) };
    // On a surface the number falls with the square of the distance.
    let mut r = long * (1.5 / count as f32).sqrt();
    let (mut low, mut high) = (0.0f32, f32::MAX);
    let mut best = vec![];
    for _ in 0..12 {
        best = spaced(&all.pos, try_on, lo, r);
        let n = best.len() as f32 / want;
        if (0.97..=1.03).contains(&n) {
            break;
        }
        if n > 1.0 { low = low.max(r) } else { high = high.min(r) }
        let next = r * n.sqrt().clamp(0.1, 10.0);
        r = if next > low && next < high { next } else { (low + high) / 2.0 };
    }
    if try_on.len() < order.len() {
        best = spaced(&all.pos, &order, lo, r);
        // The part may have been a little more crowded than the whole.
        let n = best.len() as f32 / count as f32;
        if !(0.97..=1.03).contains(&n) {
            best = spaced(&all.pos, &order, lo, r * n.sqrt());
        }
    }
    best.truncate((count as f64 * 1.05) as usize + 1);
    best.sort_unstable();
    pick(all, &best)
}
pub fn pick(all: &Cloud, which: &[u32]) -> Cloud {
    let at = |i: &u32| *i as usize;
    Cloud { pos: which.iter().map(|i| all.pos[at(i)]).collect(), nrm: if all.nrm.is_empty() { vec![] } else { which.iter().map(|i| all.nrm[at(i)]).collect() }, col: which.iter().map(|i| all.col[at(i)]).collect() }
}
/// Points no two of which are closer than `r`.
fn spaced(pos: &[[f32; 3]], order: &[u32], lo: [f32; 3], r: f32) -> Vec<u32> {
    let cell = r.max(1e-12);
    // The last point taken in each cell, and for each point the one taken before it there.
    let mut last: Map<u64, u32> = Map::default();
    let mut before: Vec<u32> = vec![];
    let mut out: Vec<u32> = vec![];
    let key = |c: [i64; 3]| ((c[0] as u64) << 42) | ((c[1] as u64) << 21) | c[2] as u64;
    'next: for &i in order {
        let p = pos[i as usize];
        // One more, so that the cells around are never below 0.
        let c: [i64; 3] = std::array::from_fn(|a| ((p[a] - lo[a]) / cell) as i64 + 1);
        for k in 0..27 {
            // Its own cell first: most are turned away there.
            let d = [k % 3, k / 3 % 3, k / 9].map(|v| [0, -1, 1][v]);
            let mut at = last.get(&key([c[0] + d[0], c[1] + d[1], c[2] + d[2]])).copied().unwrap_or(u32::MAX);
            while at != u32::MAX {
                let q = pos[out[at as usize] as usize];
                if (0..3).map(|a| (p[a] - q[a]).powi(2)).sum::<f32>() < r * r {
                    continue 'next;
                }
                at = before[at as usize];
            }
        }
        before.push(last.insert(key(c), out.len() as u32).unwrap_or(u32::MAX));
        out.push(i);
    }
    out
}

/// Writes a cloud. The ending of `path` says which kind. `mm`: its numbers are millimeters.
pub fn save(cloud: &Cloud, path: &Path, color: Color, mm: bool) -> Result<PathBuf> {
    let kind = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !FORMATS.iter().any(|f| f.0 == kind) {
        bail!("Name the file with one of these endings: {}", FORMATS.iter().map(|f| f.0).collect::<Vec<_>>().join(", "));
    }
    if cloud.is_empty() {
        bail!("There are no points to write");
    }
    let own = match color {
        Color::Own => Some(cloud.col.clone()),
        Color::One(c) => Some(vec![c; cloud.len()]),
        Color::None => None,
    };
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    let col = own.as_deref();
    let bytes = match kind.as_str() {
        "ply" => ply(cloud, col),
        "xyz" => xyz(cloud, col),
        "pcd" => pcd(cloud, col),
        "las" => las(cloud, col),
        _ => glb(cloud, col, path.file_stem().and_then(|s| s.to_str()).unwrap_or("points"), mm)?,
    };
    write(path, &bytes)?;
    Ok(path.into())
}
fn ply(c: &Cloud, col: Option<&[[u8; 3]]>) -> Vec<u8> {
    let has = !c.nrm.is_empty();
    let mut o = format!(
        "ply\nformat binary_little_endian 1.0\ncomment Roundabout\nelement vertex {}\nproperty float x\nproperty float y\nproperty float z\n{}{}end_header\n",
        c.len(),
        if has { "property float nx\nproperty float ny\nproperty float nz\n" } else { "" },
        if col.is_some() { "property uchar red\nproperty uchar green\nproperty uchar blue\n" } else { "" }
    )
    .into_bytes();
    o.reserve(c.len() * 27);
    for i in 0..c.len() {
        c.pos[i].iter().chain(c.nrm.get(i).into_iter().flatten()).for_each(|v| o.extend(v.to_le_bytes()));
        o.extend(col.map_or(&[][..], |c| &c[i]));
    }
    o
}
fn xyz(c: &Cloud, col: Option<&[[u8; 3]]>) -> Vec<u8> {
    use std::io::Write;
    let mut o = Vec::with_capacity(c.len() * 40);
    for (i, p) in c.pos.iter().enumerate() {
        let _ = write!(o, "{} {} {}", p[0], p[1], p[2]);
        if let Some(c) = col {
            let _ = write!(o, " {} {} {}", c[i][0], c[i][1], c[i][2]);
        }
        o.push(b'\n');
    }
    o
}
fn pcd(c: &Cloud, col: Option<&[[u8; 3]]>) -> Vec<u8> {
    let (has, n) = (!c.nrm.is_empty(), c.len());
    let count = 3 + if has { 3 } else { 0 } + usize::from(col.is_some());
    let words = |w: &str| vec![w; count].join(" ");
    let mut kinds = vec!["F"; count];
    if col.is_some() {
        kinds[count - 1] = "U";
    }
    let mut o = format!(
        "# .PCD v0.7 - Point Cloud Data file format\nVERSION 0.7\nFIELDS x y z{}{}\nSIZE {}\nTYPE {}\nCOUNT {}\nWIDTH {n}\nHEIGHT 1\nVIEWPOINT 0 0 0 1 0 0 0\nPOINTS {n}\nDATA binary\n",
        if has { " normal_x normal_y normal_z" } else { "" },
        if col.is_some() { " rgb" } else { "" },
        words("4"),
        kinds.join(" "),
        words("1")
    )
    .into_bytes();
    for i in 0..n {
        c.pos[i].iter().chain(c.nrm.get(i).into_iter().flatten()).for_each(|v| o.extend(v.to_le_bytes()));
        if let Some(c) = col {
            o.extend([c[i][2], c[i][1], c[i][0], 0]);
        }
    }
    o
}
/// LAS 1.2. Whole numbers of a step that is fine enough for the size of the cloud.
fn las(c: &Cloud, col: Option<&[[u8; 3]]>) -> Vec<u8> {
    let (lo, hi) = bounds(&c.pos);
    let long = (0..3).map(|a| (hi[a] - lo[a]) as f64).fold(0.0, f64::max).max(1e-9);
    let step = 10f64.powf((long / 1e9).log10().ceil());
    let (format, size) = if col.is_some() { (2u8, 26u16) } else { (0, 20) };
    let mut o = b"LASF".to_vec();
    o.extend([0; 20]);
    o.extend([1, 2]);
    let word = |t: &str| { let mut b = [0u8; 32]; b[..t.len()].copy_from_slice(t.as_bytes()); b };
    o.extend(word("Roundabout"));
    o.extend(word("Roundabout"));
    o.extend([0; 4]);
    o.extend(227u16.to_le_bytes());
    o.extend(227u32.to_le_bytes());
    o.extend(0u32.to_le_bytes());
    o.push(format);
    o.extend(size.to_le_bytes());
    o.extend((c.len() as u32).to_le_bytes());
    o.extend((c.len() as u32).to_le_bytes());
    o.extend([0; 16]);
    (0..3).for_each(|_| o.extend(step.to_le_bytes()));
    (0..3).for_each(|a| o.extend((lo[a] as f64).to_le_bytes()));
    for a in 0..3 {
        // As the whole numbers say, so that no point lies outside.
        let top = ((hi[a] as f64 - lo[a] as f64) / step).round() * step + lo[a] as f64;
        o.extend(top.to_le_bytes());
        o.extend((lo[a] as f64).to_le_bytes());
    }
    debug_assert_eq!(o.len(), 227);
    for (i, p) in c.pos.iter().enumerate() {
        (0..3).for_each(|a| o.extend((((p[a] - lo[a]) as f64 / step).round() as i32).to_le_bytes()));
        // No strength, the first of one return, never sorted into a class.
        o.extend([0, 0, 0b0000_1001, 0, 0, 0, 0, 0]);
        if let Some(c) = col {
            c[i].iter().for_each(|v| o.extend((*v as u16 * 257).to_le_bytes()));
        }
    }
    o
}
fn glb(c: &Cloud, col: Option<&[[u8; 3]]>, name: &str, mm: bool) -> Result<Vec<u8>> {
    use serde_json::json;
    let k = if mm { 0.001 } else { 1.0 };
    let up = |p: &[f32; 3], k: f32| [p[0] * k, p[2] * k, -p[1] * k];
    let pos: Vec<[f32; 3]> = c.pos.iter().map(|p| up(p, k)).collect();
    let (lo, hi) = bounds(&pos);
    let mut bin: Vec<u8> = bytemuck::cast_slice(&pos).to_vec();
    let (mut views, mut access, mut at) = (vec![], vec![], json!({"POSITION": 0}));
    let part = |from: usize, bin: &[u8]| json!({"buffer": 0, "byteOffset": from, "byteLength": bin.len() - from, "target": 34962});
    views.push(part(0, &bin));
    access.push(json!({"bufferView": 0, "componentType": 5126, "count": c.len(), "type": "VEC3", "min": lo, "max": hi}));
    if !c.nrm.is_empty() {
        let from = bin.len();
        c.nrm.iter().flat_map(|n| up(n, 1.0)).for_each(|v| bin.extend(v.to_le_bytes()));
        at["NORMAL"] = json!(access.len());
        access.push(json!({"bufferView": views.len(), "componentType": 5126, "count": c.len(), "type": "VEC3"}));
        views.push(part(from, &bin));
    }
    if let Some(col) = col {
        let from = bin.len();
        let light = crate::export::linear();
        col.iter().for_each(|c| bin.extend([light[c[0] as usize], light[c[1] as usize], light[c[2] as usize], 255]));
        at["COLOR_0"] = json!(access.len());
        access.push(json!({"bufferView": views.len(), "componentType": 5121, "normalized": true, "count": c.len(), "type": "VEC4"}));
        views.push(part(from, &bin));
    }
    let head = json!({
        "asset": {"version": "2.0", "generator": "Roundabout"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0, "name": name}],
        "meshes": [{"primitives": [{"attributes": at, "mode": 0, "material": 0}]}],
        // Points have no light side, so they show their colors as they are.
        "materials": [{"pbrMetallicRoughness": {"metallicFactor": 0, "roughnessFactor": 1}, "extensions": {"KHR_materials_unlit": {}}}], "extensionsUsed": ["KHR_materials_unlit"],
        "accessors": access, "bufferViews": views, "buffers": [{"byteLength": bin.len()}]
    });
    crate::export::pack_glb(&head, bin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::scan;

    #[test]
    fn points_lie_evenly_on_the_surface() {
        let s = scan();
        let f = s.finished(true);
        let c = of_scan(&s, From::Surface, 5000).unwrap();
        assert!((4600..5300).contains(&c.len()), "{}", c.len());
        let (lo, hi) = bounds(&f.solid.pos);
        let (a, b) = bounds(&c.pos);
        let long = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f32::max);
        assert!((0..3).all(|k| (a[k] - lo[k]).abs() < long * 0.03 && (b[k] - hi[k]).abs() < long * 0.03), "{a:?} {b:?} {lo:?} {hi:?}");
        // No two closer than most are apart.
        let near: Vec<f32> = c.pos.iter().map(|p| c.pos.iter().filter(|q| *q != p).map(|q| (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f32>()).fold(f32::MAX, f32::min).sqrt()).collect();
        let (least, most) = near.iter().fold((f32::MAX, 0f32), |m, d| (m.0.min(*d), m.1.max(*d)));
        assert!(most < least * 2.2, "{least} {most}");
        assert!(c.nrm.iter().all(|n| (n.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 1e-3));
        assert!(of_scan(&s, From::Measured, 10).is_err());
    }
    #[test]
    fn measured_points_follow_the_model() {
        let mut s = scan();
        let c = Cloud { nrm: vec![[0.0, 0.0, 1.0]; s.solid.pos.len()], col: vec![[9; 3]; s.solid.pos.len()], pos: s.solid.pos.clone() };
        s.points = Some(std::sync::Arc::new(c));
        s.edits.quarter(0);
        assert!(s.set_length(2, 50.0));
        let m = of_scan(&s, From::Measured, MOST).unwrap();
        let want = bounds(&s.finished(false).solid.pos);
        let got = bounds(&m.pos);
        assert!((0..3).all(|a| (got.0[a] - want.0[a]).abs() < 1e-3 && (got.1[a] - want.1[a]).abs() < 1e-3), "{got:?} {want:?}");
        assert!((got.1[2] - 50.0).abs() < 1e-3);
        // A crop takes its share of them.
        let (lo, mut hi) = s.turned();
        hi[2] = (lo[2] + hi[2]) / 2.0;
        s.edits.crop = Some((lo, hi));
        let half = of_scan(&s, From::Measured, MOST).unwrap();
        assert!(half.len() * 5 < m.len() * 4 && half.len() * 4 > m.len(), "{} {}", half.len(), m.len());
    }
    #[test]
    fn every_kind_has_all_the_points() {
        let d = std::env::temp_dir().join(format!("roundabout-points-{}", std::process::id()));
        let c = Cloud { pos: (0..100).map(|i| [i as f32 * 0.5, (i % 7) as f32, -(i as f32)]).collect(), nrm: vec![[0.0, 1.0, 0.0]; 100], col: (0..100).map(|i| [i as u8, 200, 30]).collect() };
        let bytes = |kind: &str, color| std::fs::read(save(&c, &d.join(format!("p.{kind}")), color, true).unwrap()).unwrap();
        let after = |b: &[u8], end: &str| b.windows(end.len()).position(|w| w == end.as_bytes()).unwrap() + end.len();
        for (color, more) in [(Color::Own, 1), (Color::One([1, 2, 3]), 1), (Color::None, 0)] {
            let p = bytes("ply", color);
            assert_eq!(p.len() - after(&p, "end_header\n"), 100 * (24 + 3 * more));
            let p = bytes("pcd", color);
            assert_eq!(p.len() - after(&p, "DATA binary\n"), 100 * (24 + 4 * more));
            let t = String::from_utf8(bytes("xyz", color)).unwrap();
            assert_eq!((t.lines().count(), t.lines().nth(3).unwrap().split(' ').count()), (100, 3 + 3 * more));
            let l = bytes("las", color);
            assert_eq!((l.len(), &l[..4]), (227 + 100 * (20 + 6 * more), &b"LASF"[..]));
            let step = f64::from_le_bytes(l[131..139].try_into().unwrap());
            let z = i32::from_le_bytes(l[227 + 8..227 + 12].try_into().unwrap()) as f64 * step + f64::from_le_bytes(l[171..179].try_into().unwrap());
            assert!(z.abs() < 1e-5, "{z}");
            let g = bytes("glb", color);
            assert_eq!((&g[..4], u32::from_le_bytes(g[8..12].try_into().unwrap()) as usize), (&b"glTF"[..], g.len()));
        }
        assert_eq!(Color::of("#0A14ff").unwrap(), Color::One([10, 20, 255]));
        assert!(Color::of("red").is_err() && save(&c, &d.join("p.doc"), Color::Own, true).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
}
