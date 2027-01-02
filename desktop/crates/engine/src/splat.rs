//! Files of Gaussian splats: reading them, and finding the surface they show as a cloud of
//! points. The layouts follow PlayCanvas' splat-transform and Niantic's spz, both MIT.
use crate::fuse::Cloud;
use crate::job::Job;
use crate::math::Rng;
use crate::object::Nearby;
use crate::points::{pick, thin, MOST};
use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

/// (ending, where such files come from)
pub const KINDS: &[(&str, &str)] = &[
    ("ply", "the usual kind from any trainer, and the compressed one from SuperSplat"),
    ("sog", "PlayCanvas and SuperSplat, also unpacked as a folder with meta.json"),
    ("splat", "antimatter15's web viewer and Polycam"),
    ("ksplat", "mkkellogg's web viewer"),
    ("spz", "Niantic and Scaniverse"),
];

/// Soft colored discs and blobs.
#[derive(Clone, Default)]
pub struct Splats {
    pub pos: Vec<[f32; 3]>,
    /// How far each reaches along its own three axes: one standard deviation.
    pub size: Vec<[f32; 3]>,
    /// w, x, y, z
    pub turn: Vec<[f32; 4]>,
    /// The color without what depends on the side it is seen from.
    pub col: Vec<[u8; 3]>,
    pub alpha: Vec<f32>,
}
impl Splats {
    pub fn len(&self) -> usize {
        self.pos.len()
    }
    pub fn is_empty(&self) -> bool {
        self.pos.is_empty()
    }
    fn room(n: usize) -> Self {
        Splats { pos: Vec::with_capacity(n), size: Vec::with_capacity(n), turn: Vec::with_capacity(n), col: Vec::with_capacity(n), alpha: Vec::with_capacity(n) }
    }
    /// Broken ones are left out.
    fn add(&mut self, pos: [f32; 3], size: [f32; 3], turn: [f32; 4], col: [f32; 3], alpha: f32) {
        let l = turn.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !(pos.iter().chain(&size).all(|v| v.is_finite()) && alpha.is_finite() && l.is_finite() && l > 1e-9) {
            return;
        }
        self.pos.push(pos);
        self.size.push(size);
        self.turn.push(turn.map(|v| v / l));
        self.col.push(col.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
        self.alpha.push(alpha.clamp(0.0, 1.0));
    }
    /// The three axes of a splat, one a row.
    fn axes(&self, i: usize) -> [[f32; 3]; 3] {
        let [w, x, y, z] = self.turn[i];
        [
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)],
            [2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)],
            [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)],
        ]
    }
}

/// Splats keep their color as the first term of a series.
const C0: f32 = 0.282_094_8;
fn sigmoid(v: f32) -> f32 {
    1.0 / (1.0 + (-v).exp())
}
fn bits(v: u32, from: u32, n: u32) -> f32 {
    let top = (1u32 << n) - 1;
    (v >> from & top) as f32 / top as f32
}
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
/// Reads from a slice without running past its end.
struct Bytes<'a>(&'a [u8]);
impl Bytes<'_> {
    fn get<const N: usize>(&self, at: usize) -> Result<[u8; N]> {
        at.checked_add(N).and_then(|end| self.0.get(at..end)).map(|b| b.try_into().unwrap()).context("The file is cut short")
    }
    fn u8(&self, at: usize) -> Result<u8> {
        Ok(self.get::<1>(at)?[0])
    }
    fn u16(&self, at: usize) -> Result<u16> {
        self.get(at).map(u16::from_le_bytes)
    }
    fn u32(&self, at: usize) -> Result<u32> {
        self.get(at).map(u32::from_le_bytes)
    }
    fn u64(&self, at: usize) -> Result<u64> {
        self.get(at).map(u64::from_le_bytes)
    }
    fn f32(&self, at: usize) -> Result<f32> {
        self.get(at).map(f32::from_le_bytes)
    }
}

/// Reads any of `KINDS`. What is in the file decides, and its ending only where that says
/// nothing.
pub fn read(path: &Path) -> Result<Splats> {
    let path = if path.is_dir() { path.join("meta.json") } else { path.to_path_buf() };
    let b = std::fs::read(&path).with_context(|| format!("{} could not be opened", path.display()))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let s = if b.starts_with(b"ply") {
        ply(&b)
    } else if b.starts_with(&[0x1f, 0x8b]) {
        let mut all = vec![];
        flate2::read::MultiGzDecoder::new(&b[..]).read_to_end(&mut all).context("The file is damaged")?;
        spz(&all)
    } else if b.starts_with(b"NGSP") {
        spz(&b)
    } else if b.starts_with(b"PK") {
        sog_zip(b)
    } else if name.ends_with(".json") {
        let d = path.parent().unwrap_or(Path::new("")).to_path_buf();
        sog(&b, &mut |f| {
            // Only files beside it.
            let f = Path::new(f).file_name().context("The list of files is damaged")?;
            std::fs::read(d.join(f)).with_context(|| format!("{} is missing beside it", f.to_string_lossy()))
        })
    } else if name.ends_with(".ksplat") {
        ksplat(&b)
    } else if b.len() % 32 == 0 && !b.is_empty() {
        splat(&b)
    } else {
        bail!("{name} is not a file of splats that Roundabout knows. It reads {}.", KINDS.iter().map(|k| format!(".{}", k.0)).collect::<Vec<_>>().join(", "));
    }
    .with_context(|| format!("{name} could not be read as splats"))?;
    if s.is_empty() {
        bail!("{name} holds no splats");
    }
    Ok(s)
}

// ── PLY ─────────────────────────────────────────────────────────────────────────
struct Element {
    name: String,
    count: usize,
    /// Where each value of a record is, and what it is.
    at: HashMap<String, (usize, char)>,
    record: usize,
    /// Of its first record.
    start: usize,
}
fn ply(b: &[u8]) -> Result<Splats> {
    let end = b.windows(10).take(1 << 20).position(|w| w == b"end_header").context("The PLY file has no end to its header")?;
    let start = end + b[end..].iter().position(|c| *c == b'\n').context("The PLY file is empty")? + 1;
    let head = std::str::from_utf8(&b[..end])?;
    let mut all: Vec<Element> = vec![];
    for l in head.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        match w[..] {
            ["format", f, ..] if f != "binary_little_endian" => bail!("It is a PLY file of the kind {f}, and only binary_little_endian ones hold splats here"),
            ["element", name, n] => all.push(Element { name: name.into(), count: n.parse()?, at: HashMap::new(), record: 0, start: 0 }),
            ["property", "list", ..] if all.last().is_some_and(|e| e.name == "face") => {}
            ["property", "list", ..] => bail!("It has lists in place of splats"),
            ["property", kind, name] => {
                let e = all.last_mut().context("The PLY header is damaged")?;
                let (size, k) = match kind {
                    "float" | "float32" => (4, 'f'),
                    "double" | "float64" => (8, 'd'),
                    "uint" | "uint32" => (4, 'u'),
                    "int" | "int32" => (4, 'i'),
                    "ushort" | "uint16" => (2, 's'),
                    "short" | "int16" => (2, 'z'),
                    "uchar" | "uint8" => (1, 'b'),
                    "char" | "int8" => (1, 'c'),
                    _ => bail!("The PLY file has values of an unknown kind: {kind}"),
                };
                e.at.insert(name.into(), (e.record, k));
                e.record += size;
            }
            _ => {}
        }
    }
    let mut at = start;
    for e in &mut all {
        e.start = at;
        at = e.count.checked_mul(e.record).and_then(|n| n.checked_add(at)).context("The PLY header is damaged")?;
        if e.name != "face" && at > b.len() {
            bail!("The file is cut short");
        }
    }
    let of = |n: &str| all.iter().find(|e| e.name == n);
    let v = of("vertex").context("The PLY file has no points")?;
    if v.at.contains_key("packed_position") {
        return ply_packed(b, v, of("chunk").context("The compressed PLY file has no chunks")?);
    }
    let b = Bytes(b);
    let need = |e: &Element, n: &str| e.at.get(n).copied().with_context(|| format!("It is an ordinary point cloud or mesh, not splats: it has no {n}"));
    let value = |row: usize, (at, k): (usize, char)| -> Result<f32> {
        let at = v.start + row * v.record + at;
        Ok(match k {
            'f' => b.f32(at)?,
            'd' => f64::from_le_bytes(b.get(at)?) as f32,
            'u' => b.u32(at)? as f32,
            'i' => b.u32(at)? as i32 as f32,
            's' => b.u16(at)? as f32,
            'z' => b.u16(at)? as i16 as f32,
            'b' => b.u8(at)? as f32,
            _ => b.u8(at)? as i8 as f32,
        })
    };
    let place = [need(v, "x")?, need(v, "y")?, need(v, "z")?];
    let size = [need(v, "scale_0")?, need(v, "scale_1")?];
    // 2D splats have no thickness.
    let third = v.at.get("scale_2").copied();
    let turn = [need(v, "rot_0")?, need(v, "rot_1")?, need(v, "rot_2")?, need(v, "rot_3")?];
    let alpha = need(v, "opacity")?;
    let dc = ["f_dc_0", "f_dc_1", "f_dc_2"].map(|n| v.at.get(n).copied());
    let rgb = ["red", "green", "blue"].map(|n| v.at.get(n).copied());
    let mut out = Splats::room(v.count);
    for i in 0..v.count {
        let get = |p| value(i, p);
        let col = match (dc, rgb) {
            ([Some(r), Some(g), Some(b)], _) => [get(r)?, get(g)?, get(b)?].map(|c| 0.5 + C0 * c),
            (_, [Some(r), Some(g), Some(b)]) => [get(r)?, get(g)?, get(b)?].map(|c| c / 255.0),
            _ => [0.5; 3],
        };
        out.add([get(place[0])?, get(place[1])?, get(place[2])?], [get(size[0])?.exp(), get(size[1])?.exp(), third.map_or(Ok(0.0), |t| get(t).map(f32::exp))?], [get(turn[0])?, get(turn[1])?, get(turn[2])?, get(turn[3])?], col, sigmoid(get(alpha)?));
    }
    Ok(out)
}
fn ply_packed(b: &[u8], v: &Element, c: &Element) -> Result<Splats> {
    let b = Bytes(b);
    let chunk = |i: usize, n: &str| -> Result<f32> { b.f32(c.start + i * c.record + c.at.get(n).with_context(|| format!("The compressed PLY file has no {n}"))?.0) };
    let word = |i: usize, n: &str| -> Result<u32> { b.u32(v.start + i * v.record + v.at.get(n).with_context(|| format!("The compressed PLY file has no {n}"))?.0) };
    let colored = c.at.contains_key("min_r");
    if v.count > c.count * 256 {
        bail!("The compressed PLY file has too few chunks");
    }
    let mut out = Splats::room(v.count);
    for k in 0..c.count {
        let range = |a: &str, b: &str| -> Result<(f32, f32)> { Ok((chunk(k, a)?, chunk(k, b)?)) };
        let p = [range("min_x", "max_x")?, range("min_y", "max_y")?, range("min_z", "max_z")?];
        let s = [range("min_scale_x", "max_scale_x")?, range("min_scale_y", "max_scale_y")?, range("min_scale_z", "max_scale_z")?];
        let t = if colored { [range("min_r", "max_r")?, range("min_g", "max_g")?, range("min_b", "max_b")?] } else { [(0.0, 1.0); 3] };
        for i in k * 256..((k + 1) * 256).min(v.count) {
            let (pw, rw, sw, cw) = (word(i, "packed_position")?, word(i, "packed_rotation")?, word(i, "packed_scale")?, word(i, "packed_color")?);
            let three = |w: u32, r: &[(f32, f32); 3]| [mix(r[0].0, r[0].1, bits(w, 21, 11)), mix(r[1].0, r[1].1, bits(w, 11, 10)), mix(r[2].0, r[2].1, bits(w, 0, 11))];
            let small = [20, 10, 0].map(|f| (bits(rw, f, 10) - 0.5) * 2f32.sqrt());
            let col = [mix(t[0].0, t[0].1, bits(cw, 24, 8)), mix(t[1].0, t[1].1, bits(cw, 16, 8)), mix(t[2].0, t[2].1, bits(cw, 8, 8))];
            out.add(three(pw, &p), three(sw, &s).map(f32::exp), whole((rw >> 30) as usize, small), col, bits(cw, 0, 8));
        }
    }
    Ok(out)
}
/// A turn from its three smaller parts and the place of the largest.
fn whole(largest: usize, small: [f32; 3]) -> [f32; 4] {
    let mut q = [0.0; 4];
    let rest = (0..4).filter(|k| *k != largest);
    rest.zip(small).for_each(|(k, v)| q[k] = v);
    q[largest] = (1.0 - small.iter().map(|v| v * v).sum::<f32>()).max(0.0).sqrt();
    q
}

// ── .splat and .ksplat ──────────────────────────────────────────────────────────
fn splat(b: &[u8]) -> Result<Splats> {
    let mut out = Splats::room(b.len() / 32);
    for r in b.chunks_exact(32) {
        let r = Bytes(r);
        let three = |at| -> Result<[f32; 3]> { Ok([r.f32(at)?, r.f32(at + 4)?, r.f32(at + 8)?]) };
        let (c, q) = (r.get::<4>(24)?, r.get::<4>(28)?);
        out.add(three(0)?, three(12)?, q.map(|v| (v as f32 - 128.0) / 128.0), [c[0], c[1], c[2]].map(|v| v as f32 / 255.0), c[3] as f32 / 255.0);
    }
    // Any file could have this length. Real splats have sizes of 0 and more.
    if out.len() * 10 < b.len() / 32 * 9 || out.size.iter().flatten().any(|v| *v < 0.0) {
        bail!("It does not hold splats");
    }
    Ok(out)
}
fn half(v: u16) -> f32 {
    let (sign, e, m) = (if v >> 15 == 1 { -1.0 } else { 1.0 }, (v >> 10 & 31) as i32, (v & 1023) as f32);
    sign * match e {
        0 => m / 1024.0 * 2f32.powi(-14),
        31 => f32::NAN,
        _ => (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    }
}
fn ksplat(b: &[u8]) -> Result<Splats> {
    let b = Bytes(b);
    if (b.u8(0)?, b.u8(1)? >= 1) != (0, true) {
        bail!("It is of a version that Roundabout doesn't know");
    }
    let (sections, level) = (b.u32(4)? as usize, b.u16(20)?);
    if level > 2 {
        bail!("It is compressed in a way that Roundabout doesn't know");
    }
    // Bytes of the place, size and turn of one splat.
    let (pb, sb, rb) = if level == 0 { (12, 12, 16) } else { (6, 6, 8) };
    let mut data = 4096 + sections.checked_mul(1024).context("The file is damaged")?;
    let mut out = Splats::default();
    for s in 0..sections {
        let h = 4096 + s * 1024;
        let word = |at: usize| b.u32(h + at).map(|v| v as usize);
        let (count, room, each, buckets) = (word(0)?, word(4)?, word(8)?, word(12)?);
        let (block, store) = (b.f32(h + 16)?, b.u16(h + 20)? as usize);
        let range = match word(24)? { 0 => 32767, r => r } as f32;
        let (full, partial) = (word(32)?, word(36)?);
        let more = [0, 9, 24, 45].get(b.u16(h + 40)? as usize).context("The file is damaged")? * [4, 2, 1][level as usize];
        let one = pb + sb + rb + 4 + more;
        let centers = data + partial * 4;
        let first = centers + store * buckets;
        if count > room || first + room * one > b.0.len() {
            bail!("The file is cut short");
        }
        let (mut bucket, mut until) = (0, if full > 0 { each } else { 0 });
        for i in 0..count {
            while level > 0 && i >= until {
                if until > 0 {
                    bucket += 1;
                }
                until += if bucket < full { each } else { b.u32(data + (bucket - full) * 4)? as usize }.max(1);
            }
            let at = first + i * one;
            let num = |from: usize, k: usize| -> Result<f32> { if level == 0 { b.f32(at + from + k * 4) } else { b.u16(at + from + k * 2).map(half) } };
            let mut p = [0.0; 3];
            for (k, p) in p.iter_mut().enumerate() {
                *p = if level == 0 { b.f32(at + k * 4)? } else { (b.u16(at + k * 2)? as f32 - range) * (block / 2.0 / range) + b.f32(centers + bucket * 12 + k * 4)? };
            }
            let c = b.get::<4>(at + pb + sb + rb)?;
            out.add(p, [num(pb, 0)?, num(pb, 1)?, num(pb, 2)?], [num(pb + sb, 0)?, num(pb + sb, 1)?, num(pb + sb, 2)?, num(pb + sb, 3)?], [c[0], c[1], c[2]].map(|v| v as f32 / 255.0), c[3] as f32 / 255.0);
        }
        data = first + room * one;
    }
    Ok(out)
}

// ── SPZ ─────────────────────────────────────────────────────────────────────────
fn spz(b: &[u8]) -> Result<Splats> {
    let h = Bytes(b);
    if h.get::<4>(0)? != *b"NGSP" {
        bail!("It is packed like an SPZ file but isn't one");
    }
    let (version, n, degree, fine) = (h.u32(4)?, h.u32(8)? as usize, h.u8(12)? as usize, h.u8(13)?);
    if !(2..=4).contains(&version) || degree > 4 || fine > 30 {
        bail!("It is an SPZ file of a version that Roundabout doesn't know");
    }
    let turns = if version == 2 { 3 } else { 4 };
    let sizes = [9, 1, 3, 3, turns].map(|k| n.saturating_mul(k));
    let mut parts: Vec<std::borrow::Cow<[u8]>> = vec![];
    if version < 4 {
        let mut at = 16;
        for s in sizes {
            parts.push(b.get(at..at + s).context("The file is cut short")?.into());
            at += s;
        }
    } else {
        let list = h.u32(16)? as usize;
        let streams = h.u8(15)? as usize;
        let mut at = list + streams * 16;
        for (k, s) in sizes.into_iter().enumerate() {
            let (packed, plain) = (h.u64(list + k * 16)? as usize, h.u64(list + k * 16 + 8)? as usize);
            let from = at.checked_add(packed).and_then(|end| b.get(at..end)).context("The file is cut short")?;
            if plain != s {
                bail!("The file is damaged");
            }
            let mut out = Vec::new();
            ruzstd::decoding::StreamingDecoder::new(from)?.take(s as u64).read_to_end(&mut out)?;
            if out.len() != s {
                bail!("The file is damaged");
            }
            parts.push(out.into());
            at += packed;
        }
    }
    let [p, a, c, s, r] = [0, 1, 2, 3, 4].map(|k| &parts[k][..]);
    let unit = 1.0 / (1u32 << fine) as f32;
    let mut out = Splats::room(n);
    for i in 0..n {
        let fixed = |k: usize| { let o = i * 9 + k * 3; (i32::from_le_bytes([0, p[o], p[o + 1], p[o + 2]]) >> 8) as f32 * unit };
        let turn = if version == 2 {
            let v: [f32; 3] = std::array::from_fn(|k| r[i * 3 + k] as f32 / 127.5 - 1.0);
            whole(0, v)
        } else {
            let mut w = u32::from_le_bytes(r[i * 4..i * 4 + 4].try_into().unwrap());
            let largest = (w >> 30) as usize;
            let mut q = [0f32; 4]; // x, y, z, w
            for k in (0..4).rev().filter(|k| *k != largest) {
                q[k] = (w & 511) as f32 / 511.0 * std::f32::consts::FRAC_1_SQRT_2 * if w >> 9 & 1 == 1 { -1.0 } else { 1.0 };
                w >>= 10;
            }
            q[largest] = (1.0 - q.iter().map(|v| v * v).sum::<f32>()).max(0.0).sqrt();
            [q[3], q[0], q[1], q[2]]
        };
        out.add(
            [fixed(0), fixed(1), fixed(2)],
            std::array::from_fn(|k| (s[i * 3 + k] as f32 / 16.0 - 10.0).exp()),
            turn,
            std::array::from_fn(|k| 0.5 + C0 * (c[i * 3 + k] as f32 / 255.0 - 0.5) / 0.15),
            a[i] as f32 / 255.0,
        );
    }
    Ok(out)
}

// ── SOG ─────────────────────────────────────────────────────────────────────────
fn sog_zip(b: Vec<u8>) -> Result<Splats> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(b))?;
    let meta = z.file_names().find(|n| n.ends_with("meta.json")).context("It is a zip file without splats in it")?.to_string();
    let folder = meta.trim_end_matches("meta.json").to_string();
    let mut get = |name: &str| -> Result<Vec<u8>> {
        let mut out = vec![];
        z.by_name(name).with_context(|| format!("{name} is missing in it"))?.take(1 << 30).read_to_end(&mut out)?;
        Ok(out)
    };
    let text = get(&meta)?;
    sog(&text, &mut |f| get(&format!("{folder}{f}")))
}
fn sog(meta: &[u8], get: &mut dyn FnMut(&str) -> Result<Vec<u8>>) -> Result<Splats> {
    let m: serde_json::Value = serde_json::from_slice(meta).context("meta.json is damaged")?;
    let version = m["version"].as_u64().unwrap_or(1);
    let n = if version == 1 { &m["means"]["shape"][0] } else { &m["count"] }.as_u64().context("meta.json does not describe splats")? as usize;
    if version > 3 {
        bail!("It is a SOG file of a version that Roundabout doesn't know");
    }
    let mut picture = |part: &str, k: usize| -> Result<Vec<u8>> {
        let name = m[part]["files"][k].as_str().with_context(|| format!("meta.json names no file for {part}"))?;
        let img = image::load_from_memory(&get(name)?).with_context(|| format!("{name} is damaged"))?.into_rgba8();
        if (img.width() as usize * img.height() as usize) < n {
            bail!("{name} is too small");
        }
        Ok(img.into_raw())
    };
    let (lo, hi, q, s, c) = (picture("means", 0)?, picture("means", 1)?, picture("quats", 0)?, picture("scales", 0)?, picture("sh0", 0)?);
    let list = |part: &str, what: &str| -> Vec<f32> { m[part][what].as_array().map_or(vec![], |a| a.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect()) };
    // A byte of a picture → its value: along a range in version 1, by a list after that.
    let values = |part: &str, k: usize| -> Result<Vec<f32>> {
        if version == 1 {
            let (a, b) = (list(part, "mins"), list(part, "maxs"));
            let (a, b) = (a.get(k).context("meta.json is damaged")?, b.get(k).context("meta.json is damaged")?);
            return Ok((0..256).map(|v| mix(*a, *b, v as f32 / 255.0)).collect());
        }
        Some(list(part, "codebook")).filter(|l| l.len() >= 256).context("meta.json is damaged")
    };
    let (ps, pe) = (list("means", "mins"), list("means", "maxs"));
    if ps.len() < 3 || pe.len() < 3 {
        bail!("meta.json is damaged");
    }
    let size = [values("scales", 0)?, values("scales", 1)?, values("scales", 2)?];
    let tint = [values("sh0", 0)?, values("sh0", 1)?, values("sh0", 2)?];
    let alpha: Vec<f32> = match version {
        1 => values("sh0", 3)?.into_iter().map(sigmoid).collect(),
        2 => (0..256).map(|v| v as f32 / 255.0).collect(),
        _ => (0..256).map(|v| (v as f32 / 204.0).powi(2).min(1.0)).collect(),
    };
    let mut out = Splats::room(n);
    for i in 0..n {
        let o = i * 4;
        let p = std::array::from_fn(|k| {
            let v = mix(ps[k], pe[k], u16::from_le_bytes([lo[o + k], hi[o + k]]) as f32 / 65535.0);
            v.signum() * (v.abs().exp() - 1.0)
        });
        let turn = if version == 3 {
            let v: [f32; 3] = std::array::from_fn(|k| (q[o + k] as f32 - 128.0) / 127.0);
            let r = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            let t = std::f32::consts::FRAC_PI_2 * r;
            let k = if r > 1e-9 { t.sin() / r } else { 0.0 };
            [t.cos(), v[0] * k, v[1] * k, v[2] * k]
        } else if q[o + 3] >= 252 {
            whole((q[o + 3] - 252) as usize, std::array::from_fn(|k| (q[o + k] as f32 / 255.0 * 2.0 - 1.0) * std::f32::consts::FRAC_1_SQRT_2))
        } else {
            [1.0, 0.0, 0.0, 0.0]
        };
        out.add(p, std::array::from_fn(|k| size[k][s[o + k] as usize].exp()), turn, std::array::from_fn(|k| 0.5 + C0 * tint[k][c[o + k] as usize]), alpha[c[o + 3] as usize]);
    }
    Ok(out)
}

// ── The surface they show ───────────────────────────────────────────────────────
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct How {
    /// About how many points.
    pub count: usize,
    /// Only what can be seen from outside: no fog, no insides, no loose specks. Otherwise
    /// every splat gives its share.
    pub surface: bool,
    /// The whole scene with its far background and sky, not only what it is about.
    pub whole: bool,
    /// Splats fainter than this are left out, 0 to 1.
    pub faint: f32,
}
impl Default for How {
    fn default() -> Self {
        How { count: 1_000_000, surface: true, whole: false, faint: 0.1 }
    }
}

/// A box of cells around the scene.
struct Grid {
    lo: [f32; 3],
    cell: f32,
    n: [usize; 3],
}
impl Grid {
    fn of(&self, p: &[f32; 3]) -> Option<usize> {
        let mut c = [0usize; 3];
        for a in 0..3 {
            let v = (p[a] - self.lo[a]) / self.cell;
            if !(v >= 0.0 && v < self.n[a] as f32) {
                return None;
            }
            c[a] = v as usize;
        }
        Some((c[2] * self.n[1] + c[1]) * self.n[0] + c[0])
    }
}

fn apart(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}
/// The middle and the reach of what the scene is about: there the splats crowd together,
/// while the ground farther off, the trees behind and the sky have few and large ones. None
/// when there is no such background.
fn subject(s: &Splats, which: &[u32]) -> Option<([f32; 3], f32)> {
    let some: Vec<[f32; 3]> = which.iter().step_by(which.len() / 200_000 + 1).map(|i| s.pos[*i as usize]).collect();
    let sorted = |mut v: Vec<f32>| { v.sort_by(f32::total_cmp); v };
    let mid: [f32; 3] = std::array::from_fn(|a| sorted(some.iter().map(|p| p[a]).collect())[some.len() / 2]);
    let d = sorted(some.iter().map(|p| apart(p, &mid)).collect());
    let at = |q: f32| d[((d.len() - 1) as f32 * q) as usize];
    (at(0.99) > at(0.7) * 2.0).then(|| (mid, at(0.7) * 1.5))
}

/// Points on the splats, each for the same area times how solid it is. → with them, which
/// splat each is from
fn scatter(s: &Splats, which: &[u32], n: usize, seed: u32) -> (Cloud, Vec<u32>) {
    let mut sum = 0.0f64;
    let sums: Vec<f64> = which
        .iter()
        .map(|i| {
            let i = *i as usize;
            let mut d = s.size[i];
            d.sort_by(f32::total_cmp);
            sum += (d[1] * d[2] * s.alpha[i]) as f64;
            sum
        })
        .collect();
    let out: Vec<([f32; 3], [f32; 3], u32)> = (0..n.div_ceil(4096))
        .into_par_iter()
        .flat_map_iter(|block| {
            let mut g = Rng(seed.wrapping_add(block as u32 * 7919));
            let sums = &sums;
            (block * 4096..((block + 1) * 4096).min(n)).map(move |k| {
                let at = (k as f64 + g.next()) / n as f64 * sum;
                let i = which[sums.partition_point(|x| *x < at).min(which.len() - 1)];
                let (axes, size) = (s.axes(i as usize), s.size[i as usize]);
                // Flat: the thinnest way is the direction it faces, and gets no depth.
                let thin = (0..3).min_by(|a, b| size[*a].total_cmp(&size[*b])).unwrap();
                let (u, v) = ((thin + 1) % 3, (thin + 2) % 3);
                // Within one and a half deviations, where a splat is more solid than not.
                let r = (-2.0 * (1.0 - g.next() * (1.0 - (-1.125f64).exp())).ln()).sqrt() as f32;
                let t = (g.next() * std::f64::consts::TAU) as f32;
                let (x, y) = (r * t.cos() * size[u], r * t.sin() * size[v]);
                let p = s.pos[i as usize];
                (std::array::from_fn(|a| p[a] + axes[u][a] * x + axes[v][a] * y), axes[thin], i)
            })
        })
        .collect();
    let c = Cloud { pos: out.iter().map(|o| o.0).collect(), nrm: out.iter().map(|o| o.1).collect(), col: out.iter().map(|o| s.col[o.2 as usize]).collect() };
    (c, out.into_iter().map(|o| o.2).collect())
}

fn along(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Directions all around.
fn around(n: usize) -> Vec<[f32; 3]> {
    (0..n)
        .map(|i| {
            let z = 1.0 - (2 * i + 1) as f32 / n as f32;
            let (r, t) = ((1.0 - z * z).sqrt(), i as f32 * 2.399_963);
            [r * t.cos(), r * t.sin(), z]
        })
        .collect()
}

pub fn to_points(s: &Splats, how: &How, job: &Job) -> Result<Cloud> {
    let count = how.count.clamp(1, MOST);
    let mut solid: Vec<u32> = (0..s.len() as u32).filter(|i| s.alpha[*i as usize] >= how.faint && s.size[*i as usize].iter().all(|v| *v < 1e6)).collect();
    if solid.is_empty() {
        bail!("All of the splats are fainter than {}", how.faint);
    }
    job.log(format!("{} of {} splats are at least {:.0}% solid", solid.len(), s.len(), how.faint * 100.0));
    if let Some((mid, far)) = (!how.whole).then(|| subject(s, &solid)).flatten() {
        solid.retain(|i| apart(&s.pos[*i as usize], &mid) <= far);
        job.log(format!("{} of them are in the detailed middle part; the rest is background", solid.len()));
        if how.surface {
            // What no photo saw well, like the ground from below, is filled with a few splats
            // many times the size of the others.
            let second = |i: &u32| { let mut d = s.size[*i as usize]; d.sort_by(f32::total_cmp); d[1] };
            let mut all: Vec<f32> = solid.iter().map(second).collect();
            let half = all.len() / 2;
            let most = *all.select_nth_unstable_by(half, f32::total_cmp).1 * 15.0;
            solid.retain(|i| second(i) <= most);
        }
    }
    if !how.surface {
        return Ok(thin(&scatter(s, &solid, count, 3).0, count));
    }

    // Where the scene is: what lies far outside of nearly everything is sky or fog.
    job.progress("splats", 0.1, "Looking for the surface");
    let (first, _) = scatter(s, &solid, 3_000_000.min(solid.len() * 20).max(200_000), 3);
    let (mut lo, mut hi) = ([0.0f32; 3], [0.0f32; 3]);
    for a in 0..3 {
        let mut v: Vec<f32> = first.pos.iter().step_by(first.len() / 100_000 + 1).map(|p| p[a]).collect();
        v.sort_by(f32::total_cmp);
        let at = |q: f32| v[((v.len() - 1) as f32 * q) as usize];
        let pad = (at(0.99) - at(0.01)) * 0.12;
        (lo[a], hi[a]) = (at(0.01) - pad, at(0.99) + pad);
    }
    let long = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f32::max).max(1e-9);
    let cell = long / 300.0;
    let grid = Grid { lo, cell, n: std::array::from_fn(|a| ((hi[a] - lo[a]) / cell).ceil().max(1.0) as usize) };

    // How much of a cell's face its splats cover, as a depth: light falls by e for each 1.
    let area: f64 = solid.iter().map(|i| { let i = *i as usize; let mut d = s.size[i]; d.sort_by(f32::total_cmp); (d[1] * d[2] * s.alpha[i]) as f64 }).sum::<f64>() * std::f64::consts::TAU;
    let each = (area / first.len() as f64) as f32 / (cell * cell);
    let mut thick = vec![0f32; grid.n.iter().product()];
    first.pos.iter().filter_map(|p| grid.of(p)).for_each(|c| thick[c] += each);
    job.check()?;
    job.progress("splats", 0.3, "Looking for the surface");

    // From each cell with something in it, how many ways lead out into the open, and where to.
    let ways = around(48);
    let steps = 100;
    let open: HashMap<u32, (f32, [f32; 3])> = (0..thick.len())
        .into_par_iter()
        .filter(|c| thick[*c] > 0.05)
        .map(|c| {
            let (nx, ny) = (grid.n[0], grid.n[1]);
            let at = [(c % nx) as f32 + 0.5, (c / nx % ny) as f32 + 0.5, (c / nx / ny) as f32 + 0.5];
            let (mut free, mut to) = (0.0, [0.0f32; 3]);
            for w in &ways {
                let mut sum = 0.0;
                for k in 0..steps {
                    let t = 1.8 + k as f32;
                    let p: [f32; 3] = std::array::from_fn(|a| at[a] + w[a] * t);
                    if (0..3).any(|a| p[a] < 0.0 || p[a] >= grid.n[a] as f32) {
                        break;
                    }
                    sum += thick[(p[2] as usize * ny + p[1] as usize) * nx + p[0] as usize];
                    if sum > 3.0 {
                        break;
                    }
                }
                let light = (-sum).exp();
                if light > 0.5 {
                    free += 1.0;
                    (0..3).for_each(|a| to[a] += w[a]);
                }
            }
            (c as u32, (free / ways.len() as f32, to))
        })
        .collect();
    job.check()?;
    job.progress("splats", 0.5, "Looking for the surface");

    // Loose specks: groups of touching cells with next to nothing in them.
    let group = groups(&grid, &open.iter().filter(|(_, o)| o.0 >= 0.1).map(|(c, _)| *c).collect::<Vec<_>>());
    let seen = |p: &[f32; 3]| grid.of(p).and_then(|c| group.get(&(c as u32)).filter(|g| **g).and(open.get(&(c as u32))));
    let visible: Vec<bool> = s.pos.par_iter().map(|p| seen(p).is_some()).collect();
    // A splat that reaches much farther than a cell may be in sight where its middle isn't.
    let kept: Vec<u32> = solid.iter().copied().filter(|i| visible[*i as usize] || s.size[*i as usize].iter().any(|v| *v > cell)).collect();
    if kept.is_empty() {
        bail!("No surface was found in the splats");
    }
    let (mut all, _) = scatter(s, &kept, (count * 3).clamp(1_500_000, 40_000_000), 17);
    let stay: Vec<u32> = (0..all.len() as u32).into_par_iter().filter(|i| seen(&all.pos[*i as usize]).is_some()).collect();
    all = pick(&all, &stay);
    // Outwards is where the open is. What is open on both sides, like the ground of a scene
    // that ends there, faces the middle of it.
    let mid: [f32; 3] = std::array::from_fn(|a| (kept.iter().map(|i| s.pos[*i as usize][a] as f64).sum::<f64>() / kept.len() as f64) as f32);
    all.nrm.iter_mut().zip(&all.pos).for_each(|(n, p)| {
        let (share, to) = seen(p).unwrap();
        let l = along(to, to).sqrt();
        if l > 0.2 * share * ways.len() as f32 {
            *n = to.map(|v| v / l);
        } else if along(n, &std::array::from_fn(|a| mid[a] - p[a])) < 0.0 {
            *n = n.map(|v| -v);
        }
    });
    job.check()?;
    job.progress("splats", 0.7, "Settling the points on it");
    let all = settle(&all, count);
    job.log(format!("{} points on the surface before they are spread evenly", all.len()));
    job.check()?;
    job.progress("splats", 0.9, "Spreading them evenly");
    Ok(thin(&all, count))
}

/// Which cells belong to a group that is large enough to be part of something.
fn groups(g: &Grid, cells: &[u32]) -> HashMap<u32, bool> {
    let mut of: HashMap<u32, bool> = cells.iter().map(|c| (*c, false)).collect();
    let mut done: std::collections::HashSet<u32> = Default::default();
    let mut all: Vec<Vec<u32>> = vec![];
    for c in cells {
        if !done.insert(*c) {
            continue;
        }
        let mut list = vec![*c];
        let mut k = 0;
        while k < list.len() {
            let c = list[k] as usize;
            k += 1;
            let at = [c % g.n[0], c / g.n[0] % g.n[1], c / g.n[0] / g.n[1]].map(|v| v as i64);
            for d in 0..27 {
                let q: [i64; 3] = [at[0] + d % 3 - 1, at[1] + d / 3 % 3 - 1, at[2] + d / 9 - 1];
                if (0..3).all(|a| q[a] >= 0 && q[a] < g.n[a] as i64) {
                    let to = ((q[2] * g.n[1] as i64 + q[1]) * g.n[0] as i64 + q[0]) as u32;
                    if of.contains_key(&to) && done.insert(to) {
                        list.push(to);
                    }
                }
            }
        }
        all.push(list);
    }
    let most = all.iter().map(Vec::len).max().unwrap_or(0);
    for l in all.iter().filter(|l| l.len() * 200 >= most) {
        l.iter().for_each(|c| { of.insert(*c, true); });
    }
    of
}

/// Moves every point onto the sheet that the ones around it lie in, and gives it their color.
fn settle(all: &Cloud, count: usize) -> Cloud {
    let (lo, hi) = crate::solid::bounds(&all.pos);
    // How far apart the points will be, from how many of the cells of a grid hold any.
    let long = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f32::max).max(1e-9);
    let probe = long / 200.0;
    let filled: std::collections::HashSet<[i32; 3]> = all.pos.iter().map(|p| p.map(|v| (v / probe) as i32)).collect();
    let gap = (filled.len() as f32 * 0.7 / count as f32).sqrt() * probe;
    let reach = (gap * 2.2).clamp(long / 4000.0, long / 250.0);
    let near = Nearby::new(&all.pos, reach);
    // The sheet around a point: its middle, seen from the point, and its direction.
    let sheet = |nrm: &[[f32; 3]], i: usize| -> Option<([f32; 3], [f32; 3], [u8; 3])> {
        let (p, n) = (all.pos[i], nrm[i]);
        let (mut w, mut mid, mut col, mut k) = (0.0f32, [0.0f32; 3], [0.0f32; 3], 0);
        let mut c = [0.0f32; 6];
        near.around(&p, |j, d2| {
            // The other side of something thin faces the other way.
            if d2 >= reach * reach || along(&n, &nrm[j]) < 0.1 {
                return;
            }
            let g = (1.0 - d2 / (reach * reach)).powi(2);
            let d: [f32; 3] = std::array::from_fn(|a| all.pos[j][a] - p[a]);
            (w, k) = (w + g, k + 1);
            for a in 0..3 {
                mid[a] += g * d[a];
                col[a] += g * all.col[j][a] as f32;
            }
            for (v, (a, b)) in c.iter_mut().zip([(0, 0), (0, 1), (0, 2), (1, 1), (1, 2), (2, 2)]) {
                *v += g * d[a] * d[b];
            }
        });
        // On its own among points that face elsewhere, it is noise.
        if k < 6 {
            return None;
        }
        let mid = mid.map(|v| v / w);
        let c: Vec<f64> = c.iter().zip([(0, 0), (0, 1), (0, 2), (1, 1), (1, 2), (2, 2)]).map(|(v, (a, b))| ((v / w - mid[a] * mid[b]) / (reach * reach)) as f64).collect();
        let e = nalgebra::SymmetricEigen::new(nalgebra::Matrix3::new(c[0], c[1], c[2], c[1], c[3], c[4], c[2], c[4], c[5]));
        let least = (0..3).min_by(|a, b| e.eigenvalues[*a].total_cmp(&e.eigenvalues[*b])).unwrap();
        let flat: [f32; 3] = std::array::from_fn(|a| e.eigenvectors[(a, least)] as f32);
        let side = if along(&flat, &n) < 0.0 { -1.0 } else { 1.0 };
        Some((mid, flat.map(|v| v * side), col.map(|v| (v / w).round() as u8)))
    };
    // Once for the directions, and again with these, so that edges stay edges.
    let first: Vec<Option<[f32; 3]>> = (0..all.len()).into_par_iter().map(|i| sheet(&all.nrm, i).map(|s| s.1)).collect();
    let mut nrm: Vec<[f32; 3]> = first.iter().zip(&all.nrm).map(|(f, n)| f.unwrap_or(*n)).collect();
    // One that faces the other way than most around it is turned around.
    for _ in 0..2 {
        nrm = (0..all.len())
            .into_par_iter()
            .map(|i| {
                let mut with = 0.0;
                near.around(&all.pos[i], |j, _| with += along(&nrm[i], &nrm[j]));
                if with < 0.0 { nrm[i].map(|v| -v) } else { nrm[i] }
            })
            .collect();
    }
    let found: Vec<Option<([f32; 3], [f32; 3], [u8; 3])>> = (0..all.len())
        .into_par_iter()
        .map(|i| {
            first[i]?;
            let (mid, n, col) = sheet(&nrm, i)?;
            let up = along(&n, &mid);
            Some((std::array::from_fn(|a| all.pos[i][a] + n[a] * up), n, col))
        })
        .collect();
    let mut out = Cloud::default();
    for (p, n, c) in found.into_iter().flatten() {
        out.pos.push(p);
        out.nrm.push(n);
        out.col.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ball of discs, red above and blue below, with fog and blobs inside, specks around
    /// it and a large sky.
    fn scene() -> Splats {
        let mut s = Splats::default();
        let mut g = Rng(4);
        for d in around(30_000) {
            // Turned so that its thin axis, the third, points outwards.
            let t = [1.0 + d[2], -d[1], d[0], 0.0];
            s.add(d, [0.012, 0.012, 0.001], if d[2] < -0.999 { [0.0, 1.0, 0.0, 0.0] } else { t }, if d[2] > 0.0 { [0.9, 0.1, 0.1] } else { [0.1, 0.1, 0.9] }, 0.95);
        }
        let mut any = |r: f64| -> [f32; 3] { loop { let p: [f32; 3] = std::array::from_fn(|_| ((g.next() * 2.0 - 1.0) * r) as f32); if along(&p, &p) < (r * r) as f32 { return p; } } };
        for _ in 0..6000 {
            let p = any(0.8);
            s.add(p, [0.02, 0.02, 0.01], [1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.9);
        }
        for _ in 0..3000 {
            let p = any(1.4);
            s.add(p, [0.05; 3], [1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.03);
        }
        for k in 0..6 {
            s.add([1.3, 0.3 * k as f32 - 0.8, 0.9], [0.01; 3], [1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.9);
        }
        for d in around(1500) {
            s.add(d.map(|v| v * 80.0), [3.0, 3.0, 3.0], [1.0, 0.0, 0.0, 0.0], [0.5, 0.7, 1.0], 1.0);
        }
        s
    }
    #[test]
    fn finds_the_surface_alone() {
        let s = scene();
        let c = to_points(&s, &How { count: 20_000, ..Default::default() }, &Job::quiet()).unwrap();
        assert!((18_000..22_000).contains(&c.len()), "{}", c.len());
        let r: Vec<f32> = c.pos.iter().map(|p| along(p, p).sqrt()).collect();
        let off = r.iter().filter(|r| (**r - 1.0).abs() > 0.02).count();
        assert!(off < 20, "{off} of {} points are off the ball", c.len());
        let out = c.pos.iter().zip(&c.nrm).filter(|(p, n)| along(p, n) > 0.95).count();
        assert!(out * 100 > c.len() * 98, "{out} of {} face outwards", c.len());
        let right = c.pos.iter().zip(&c.col).filter(|(p, c)| p[2].abs() < 0.05 || (p[2] > 0.0) == (c[0] > 200) && c[1] < 60).count();
        assert!(right * 100 > c.len() * 99, "{right}");
        // All of it: the sky too, and as many points as asked for.
        let all = to_points(&s, &How { count: 20_000, surface: false, whole: true, faint: 0.0 }, &Job::quiet()).unwrap();
        assert!(all.len() == 20_000 && all.pos.iter().any(|p| along(p, p) > 900.0));
        assert!(to_points(&s, &How { faint: 1.1, whole: false, surface: false, count: 9 }, &Job::quiet()).is_err());
    }

    fn ply_of(s: &Splats) -> Vec<u8> {
        let names = ["x", "y", "z", "f_dc_0", "f_dc_1", "f_dc_2", "opacity", "scale_0", "scale_1", "scale_2", "rot_0", "rot_1", "rot_2", "rot_3"];
        let mut o = format!("ply\nformat binary_little_endian 1.0\nelement vertex {}\n{}end_header\n", s.len(), names.map(|n| format!("property float {n}\n")).concat()).into_bytes();
        for i in 0..s.len() {
            let c = s.col[i].map(|c| (c as f32 / 255.0 - 0.5) / C0);
            let a = (s.alpha[i] / (1.0 - s.alpha[i])).ln();
            s.pos[i].into_iter().chain(c).chain([a]).chain(s.size[i].map(f32::ln)).chain(s.turn[i]).for_each(|v| o.extend(v.to_le_bytes()));
        }
        o
    }
    fn few() -> Splats {
        let mut s = Splats::default();
        for k in 0..300 {
            let t = k as f32;
            s.add([t * 0.1 - 9.0, (t * 0.7).sin(), t % 5.0], [0.01 + t * 1e-4, 0.05, 0.002], [0.4, 0.1 * (k % 9) as f32, -0.6, 0.3], [(k % 11) as f32 / 10.0, 0.5, (k % 3) as f32 / 2.0], 0.2 + (k % 7) as f32 * 0.1);
        }
        s
    }
    fn same(a: &Splats, b: &Splats, by: f32) {
        assert_eq!(a.len(), b.len());
        for i in 0..a.len() {
            assert!((0..3).all(|k| (a.pos[i][k] - b.pos[i][k]).abs() < by), "{i}: {:?} {:?}", a.pos[i], b.pos[i]);
            assert!((0..3).all(|k| (a.size[i][k] / b.size[i][k] - 1.0).abs() < 0.04), "{i}: {:?} {:?}", a.size[i], b.size[i]);
            assert!((0..3).all(|k| a.col[i][k].abs_diff(b.col[i][k]) <= 2), "{i}: {:?} {:?}", a.col[i], b.col[i]);
            assert!((a.alpha[i] - b.alpha[i]).abs() < 0.01);
            // The same turn, whichever sign.
            let d: f32 = (0..4).map(|k| a.turn[i][k] * b.turn[i][k]).sum();
            assert!(d.abs() > 0.999, "{i}: {:?} {:?}", a.turn[i], b.turn[i]);
        }
    }
    #[test]
    fn reads_every_kind() {
        let d = std::env::temp_dir().join(format!("roundabout-splats-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let s = few();
        let back = |name: &str, b: &[u8]| { std::fs::write(d.join(name), b).unwrap(); read(&d.join(name)) };
        let byte = |v: f32| (v * 255.0).round() as u8;
        same(&s, &back("a.ply", &ply_of(&s)).unwrap(), 1e-5);

        let mut b = vec![];
        for i in 0..s.len() {
            s.pos[i].iter().chain(&s.size[i]).for_each(|v| b.extend(v.to_le_bytes()));
            b.extend(s.col[i]);
            b.push(byte(s.alpha[i]));
            b.extend(s.turn[i].map(|v| (v * 128.0 + 128.0).round().clamp(0.0, 255.0) as u8));
        }
        same(&s, &back("a.splat", &b).unwrap(), 1e-5);

        // SPZ of version 3, as it is zipped.
        let fixed = |v: f32| ((v * 4096.0).round() as i32).to_le_bytes();
        let mut b = b"NGSP".to_vec();
        [3, s.len() as u32].iter().for_each(|v| b.extend(v.to_le_bytes()));
        b.extend([0, 12, 0, 0]);
        s.pos.iter().flatten().for_each(|v| b.extend(&fixed(*v)[..3]));
        s.alpha.iter().for_each(|v| b.push(byte(*v)));
        s.col.iter().flatten().for_each(|v| b.push((((*v as f32 / 255.0 - 0.5) / C0 * 0.15 + 0.5) * 255.0).round() as u8));
        s.size.iter().flatten().for_each(|v| b.push(((v.ln() + 10.0) * 16.0).round() as u8));
        for q in &s.turn {
            let q = [q[1], q[2], q[3], q[0]];
            let largest = (0..4).max_by(|a, b| q[*a].abs().total_cmp(&q[*b].abs())).unwrap();
            let mut w = largest as u32;
            for k in (0..4).filter(|k| *k != largest) {
                let v = q[k] * q[largest].signum();
                w = w << 10 | u32::from(v < 0.0) << 9 | (v.abs() * std::f32::consts::SQRT_2 * 511.0).round() as u32;
            }
            b.extend(w.to_le_bytes());
        }
        let mut z = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
        std::io::Write::write_all(&mut z, &b).unwrap();
        same(&s, &back("a.spz", &z.finish().unwrap()).unwrap(), 1e-3);

        // The smaller kind of KSPLAT, in two groups of which one is not full.
        let to_half = |v: f32| { let (b, a) = (v.to_bits(), v.abs()); let sign = (b >> 31 << 15) as u16; if a < 6.2e-5 { sign | (a * 16_777_216.0).round() as u16 } else { sign | (((b >> 23 & 255) - 112) << 10 | b >> 13 & 1023) as u16 } };
        let mut b = vec![0u8; 4096 + 1024];
        let put = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        b[1] = 1;
        put(&mut b, 4, 1);
        put(&mut b, 16, 300);
        b[20] = 1;
        for (at, v) in [(0, 300), (4, 300), (8, 256), (12, 2), (16, 80f32.to_bits()), (20, 12), (24, 32767), (32, 1), (36, 1)] {
            put(&mut b, 4096 + at, v);
        }
        b.extend(44u32.to_le_bytes());
        let centers = [[1.0f32, 0.0, 2.0], [15.0, 1.0, 3.0]];
        centers.iter().flatten().for_each(|v| b.extend(v.to_le_bytes()));
        for i in 0..s.len() {
            let c = centers[i / 256];
            (0..3).for_each(|k| b.extend((((s.pos[i][k] - c[k]) / 40.0 * 32767.0).round() as i32 + 32767).to_le_bytes().iter().take(2)));
            s.size[i].iter().chain(&s.turn[i]).for_each(|v| b.extend(to_half(*v).to_le_bytes()));
            b.extend(s.col[i]);
            b.push(byte(s.alpha[i]));
        }
        same(&s, &back("a.ksplat", &b).unwrap(), 2e-3);

        // SOG of version 2, as a zip file and as a folder.
        let side = 18u32;
        let code: Vec<f32> = (0..256).map(|v| v as f32 / 255.0 * 6.0 - 7.0).collect();
        let tint: Vec<f32> = (0..256).map(|v| (v as f32 / 255.0 - 0.5) / C0).collect();
        let web = |f: &dyn Fn(usize) -> [u8; 4]| {
            let img = image::RgbaImage::from_fn(side, side, |x, y| image::Rgba(if (y * side + x) < 300 { f((y * side + x) as usize) } else { [0; 4] }));
            let mut o = std::io::Cursor::new(vec![]);
            img.write_to(&mut o, image::ImageFormat::WebP).unwrap();
            o.into_inner()
        };
        let place = |i: usize, k: usize| { let v = s.pos[i][k]; (((v.signum() * (v.abs() + 1.0).ln()) + 4.0) / 8.0 * 65535.0).round() as u16 };
        let files = [
            ("l.webp", web(&|i| [place(i, 0) as u8, place(i, 1) as u8, place(i, 2) as u8, 255])),
            ("u.webp", web(&|i| [(place(i, 0) >> 8) as u8, (place(i, 1) >> 8) as u8, (place(i, 2) >> 8) as u8, 255])),
            ("s.webp", web(&|i| { let c = s.size[i].map(|v| byte((v.ln() + 7.0) / 6.0)); [c[0], c[1], c[2], 255] })),
            ("q.webp", web(&|i| {
                let q = s.turn[i];
                let largest = (0..4).max_by(|a, b| q[*a].abs().total_cmp(&q[*b].abs())).unwrap();
                let v: Vec<u8> = (0..4).filter(|k| *k != largest).map(|k| byte((q[k] * q[largest].signum() * std::f32::consts::SQRT_2 + 1.0) / 2.0)).collect();
                [v[0], v[1], v[2], 252 + largest as u8]
            })),
            ("c.webp", web(&|i| [s.col[i][0], s.col[i][1], s.col[i][2], byte(s.alpha[i])])),
        ];
        let meta = serde_json::to_vec(&serde_json::json!({"version": 2, "count": 300, "means": {"mins": [-4, -4, -4], "maxs": [4, 4, 4], "files": ["l.webp", "u.webp"]}, "scales": {"codebook": code, "files": ["s.webp"]}, "quats": {"files": ["q.webp"]}, "sh0": {"codebook": tint, "files": ["c.webp"]}})).unwrap();
        let folder = d.join("sog");
        std::fs::create_dir_all(&folder).unwrap();
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for (n, b) in files.iter().map(|(n, b)| (*n, b)).chain([("meta.json", &meta)]) {
            std::fs::write(folder.join(n), b).unwrap();
            z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, b).unwrap();
        }
        same(&s, &back("a.sog", &z.finish().unwrap().into_inner()).unwrap(), 2e-3);
        same(&s, &read(&folder).unwrap(), 2e-3);

        // What isn't splats says so, and what is broken never brings the program down.
        let why = |r: Result<Splats>| format!("{:#}", r.err().unwrap());
        assert!(why(back("mesh.ply", b"ply\nformat binary_little_endian 1.0\nelement vertex 1\nproperty float x\nproperty float y\nproperty float z\nend_header\n0123456789ab")).contains("ordinary point cloud"));
        assert!(why(back("note.txt", b"hello")).contains(".ksplat"));
        for f in ["a.ply", "a.spz", "a.ksplat", "a.sog"] {
            let b = std::fs::read(d.join(f)).unwrap();
            for part in [20, b.len() / 3, b.len() - 9] {
                assert!(back(&format!("cut-{f}"), &b[..part]).is_err(), "{f} {part}");
            }
        }
        std::fs::remove_dir_all(d).unwrap();
    }
}
