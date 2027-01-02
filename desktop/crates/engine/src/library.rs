//! Finished scans on this computer: one folder each, so that a person can find, copy or
//! delete them without the app too.
use crate::clean::{Cleaned, Done};
use crate::fuse::Cloud;
use crate::model::{Edits, Eye, Facts, Scan};
use crate::models::data_dir;
use crate::paint::Wrapped;
use crate::picture::{self, Look};
use crate::pipeline::{Input, Settings, Sorted};
use crate::solid::Mesh;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    /// Seconds since 1970.
    pub made: u64,
    pub inputs: Vec<Input>,
    pub settings: Settings,
    pub sorted: Sorted,
    pub facts: Facts,
    pub edits: Edits,
    pub eyes: Vec<Eye>,
    /// What a clean-up did, if there was one.
    #[serde(default)]
    pub cleaned: Option<Done>,
}

pub fn folder() -> PathBuf {
    data_dir().join("scans")
}
pub fn path_of(id: &str) -> Result<PathBuf> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        bail!("There is no scan called {id}");
    }
    Ok(folder().join(id))
}

/// Newest first.
pub fn list() -> Vec<Entry> {
    let mut all: Vec<Entry> = std::fs::read_dir(folder()).into_iter().flatten().flatten().filter_map(|d| read(&d.file_name().to_string_lossy()).ok()).collect();
    all.sort_by(|a, b| b.made.cmp(&a.made).then(b.id.cmp(&a.id)));
    all
}
fn read(id: &str) -> Result<Entry> {
    let text = std::fs::read_to_string(path_of(id)?.join("scan.json")).with_context(|| format!("There is no scan called {id}"))?;
    let e: Entry = serde_json::from_str(&text)?;
    if e.id != id {
        bail!("{id} is not a scan");
    }
    Ok(e)
}
fn write(e: &Entry) -> Result<()> {
    crate::export::write(&path_of(&e.id)?.join("scan.json"), &serde_json::to_vec_pretty(e)?)
}

pub fn save(scan: &Scan, name: &str, inputs: &[Input], settings: &Settings, sorted: &Sorted) -> Result<Entry> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let id = format!("{:x}-{:03x}", now.as_secs(), now.subsec_millis());
    let e = Entry { id, name: name.into(), made: now.as_secs(), inputs: inputs.into(), settings: settings.clone(), sorted: sorted.clone(), facts: scan.facts.clone(), edits: scan.edits, eyes: scan.eyes.clone(), cleaned: None };
    let d = path_of(&e.id)?;
    std::fs::create_dir_all(&d)?;
    crate::export::write(&d.join("model.bin"), &pack(&scan.solid, scan.wrapped.as_ref()))?;
    if let Some(w) = &scan.wrapped {
        crate::export::write(&d.join("color.jpg"), &crate::export::jpeg(&w.picture)?)?;
    }
    if let Some(c) = &scan.points {
        crate::export::write(&d.join("points.bin"), &pack_points(c))?;
    }
    cover(scan, &e.id)?;
    // Last, so that a folder with this file in it is whole.
    write(&e)?;
    Ok(e)
}
fn cover(scan: &Scan, id: &str) -> Result<()> {
    let img = picture::render(&scan.finished(true), 25.0, 20.0, 256, Look::Color);
    crate::export::write(&path_of(id)?.join("picture.jpg"), &crate::export::jpeg(&img)?)
}
/// Keeps a clean-up beside the model as built, or takes it back.
pub fn keep_clean(id: &str, scan: &mut Scan, c: Option<Cleaned>) -> Result<Entry> {
    let mut e = read(id)?;
    let d = path_of(id)?;
    if let Some(c) = &c {
        crate::export::write(&d.join("clean.bin"), &pack(&c.solid, c.wrapped.as_ref()))?;
        if let Some(w) = &c.wrapped {
            crate::export::write(&d.join("clean-color.jpg"), &crate::export::jpeg(&w.picture)?)?;
            if let Some(b) = &w.bumps {
                crate::export::write(&d.join("clean-bumps.png"), &crate::export::png(b)?)?;
            }
        }
    }
    e.cleaned = c.as_ref().map(|c| c.done.clone());
    write(&e)?;
    if c.is_none() {
        for f in ["clean.bin", "clean-color.jpg", "clean-bumps.png"] {
            let _ = std::fs::remove_file(d.join(f));
        }
    }
    scan.cleaned = c;
    cover(scan, id)?;
    Ok(e)
}
fn picture_at(p: &std::path::Path) -> Result<std::sync::Arc<image::RgbImage>> {
    Ok(std::sync::Arc::new(image::ImageReader::open(p)?.decode()?.into_rgb8()))
}
pub fn open(id: &str) -> Result<(Entry, Scan)> {
    let e = read(id)?;
    let d = path_of(id)?;
    let (solid, wrapped) = unpack(&std::fs::read(d.join("model.bin"))?).context("The saved model is damaged")?;
    let wrapped = wrapped.map(|(pos, uv, tri)| Ok::<_, anyhow::Error>(Wrapped { pos, uv, tri, picture: picture_at(&d.join("color.jpg"))?, bumps: None })).transpose()?;
    let cleaned = match &e.cleaned {
        Some(done) => {
            let (solid, w) = unpack(&std::fs::read(d.join("clean.bin"))?).context("The saved clean-up is damaged")?;
            let bumps = d.join("clean-bumps.png");
            let wrapped = w.map(|(pos, uv, tri)| Ok::<_, anyhow::Error>(Wrapped { pos, uv, tri, picture: picture_at(&d.join("clean-color.jpg"))?, bumps: bumps.exists().then(|| picture_at(&bumps)).transpose()? })).transpose()?;
            Some(Cleaned { solid, wrapped, done: done.clone() })
        }
        None => None,
    };
    let scan = Scan { solid, wrapped, cleaned, eyes: e.eyes.clone(), facts: e.facts.clone(), edits: e.edits, points: None };
    Ok((e, scan))
}
/// The measured points of a scan. They are large and seldom used, so `open` leaves them out.
pub fn points(id: &str) -> Result<Option<std::sync::Arc<Cloud>>> {
    let p = path_of(id)?.join("points.bin");
    if !p.exists() {
        return Ok(None);
    }
    Ok(Some(std::sync::Arc::new(unpack_points(&std::fs::read(p)?).context("The saved points are damaged")?)))
}
pub fn change(id: &str, name: Option<&str>, edits: Option<Edits>) -> Result<Entry> {
    let mut e = read(id)?;
    if let Some(n) = name {
        e.name = n.trim().chars().take(80).collect();
    }
    if let Some(x) = edits {
        e.edits = x;
    }
    write(&e)?;
    Ok(e)
}
/// Deletes one scan. The photos it was made from stay where they are.
pub fn delete(id: &str) -> Result<()> {
    read(id)?;
    Ok(std::fs::remove_dir_all(path_of(id)?)?)
}
/// Deletes every scan. → how many
pub fn clear() -> Result<usize> {
    let all = list();
    for e in &all {
        delete(&e.id)?;
    }
    Ok(all.len())
}
/// What the scans take up on the disk, in bytes.
pub fn size() -> u64 {
    list().iter().filter_map(|e| std::fs::read_dir(path_of(&e.id).ok()?).ok()).flatten().flatten().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum()
}

const POINTS: &[u8; 8] = b"RNDPTS01";
/// 18 bytes a point: where it is, its direction in steps of 1/127, its color.
fn pack_points(c: &Cloud) -> Vec<u8> {
    let mut o = POINTS.to_vec();
    o.extend((c.len() as u64).to_le_bytes());
    o.extend_from_slice(bytemuck::cast_slice(&c.pos));
    c.nrm.iter().for_each(|n| o.extend(n.map(|v| (v * 127.0).round() as i8 as u8)));
    o.extend_from_slice(bytemuck::cast_slice(&c.col));
    o
}
fn unpack_points(b: &[u8]) -> Option<Cloud> {
    let b = b.strip_prefix(POINTS)?;
    let n = u64::from_le_bytes(b.get(..8)?.try_into().ok()?) as usize;
    let b = b.get(8..).filter(|b| n.checked_mul(18) == Some(b.len()))?;
    let (pos, rest) = b.split_at(n * 12);
    let (nrm, col) = rest.split_at(n * 3);
    Some(Cloud {
        pos: pos.chunks_exact(12).map(bytemuck::pod_read_unaligned).collect(),
        nrm: nrm.chunks_exact(3).map(|v| std::array::from_fn(|k| v[k] as i8 as f32 / 127.0)).collect(),
        col: col.chunks_exact(3).map(|v| [v[0], v[1], v[2]]).collect(),
    })
}

const MARK: &[u8; 8] = b"RNDABT01";
fn pack(m: &Mesh, w: Option<&Wrapped>) -> Vec<u8> {
    let mut o = MARK.to_vec();
    let mut put = |b: &[u8]| {
        o.extend((b.len() as u64).to_le_bytes());
        o.extend(b);
    };
    put(bytemuck::cast_slice(&m.pos));
    put(bytemuck::cast_slice(&m.col));
    put(bytemuck::cast_slice(&m.tri));
    if let Some(w) = w {
        put(bytemuck::cast_slice(&w.pos));
        put(bytemuck::cast_slice(&w.uv));
        put(bytemuck::cast_slice(&w.tri));
    }
    o
}
type Parts = (Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<[u32; 3]>);
fn unpack(b: &[u8]) -> Option<(Mesh, Option<Parts>)> {
    let mut rest = b.strip_prefix(MARK)?;
    let mut parts: Vec<&[u8]> = vec![];
    while !rest.is_empty() {
        let n = u64::from_le_bytes(rest.get(..8)?.try_into().ok()?) as usize;
        parts.push(rest.get(8..8usize.checked_add(n)?)?);
        rest = &rest[8 + n..];
    }
    fn read<T: bytemuck::AnyBitPattern>(b: &[u8]) -> Option<Vec<T>> {
        (b.len() % size_of::<T>() == 0).then(|| b.chunks_exact(size_of::<T>()).map(bytemuck::pod_read_unaligned).collect())
    }
    let good = |tri: &[[u32; 3]], n: usize| tri.iter().flatten().all(|i| (*i as usize) < n);
    let m = Mesh { pos: read(parts.first()?)?, col: read(parts.get(1)?)?, tri: read(parts.get(2)?)? };
    if !good(&m.tri, m.pos.len()) || m.col.len() != m.pos.len() {
        return None;
    }
    let w = if parts.len() == 6 {
        let w: Parts = (read(parts[3])?, read(parts[4])?, read(parts[5])?);
        if !good(&w.2, w.0.len()) || w.1.len() != w.0.len() {
            return None;
        }
        Some(w)
    } else {
        None
    };
    Some((m, w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scan_comes_back_as_it_was() {
        let dir = std::env::temp_dir().join(format!("roundabout-library-{}", std::process::id()));
        // The only test that looks at the data folder.
        unsafe { std::env::set_var("ROUNDABOUT_DATA", &dir) };
        let s = crate::model::tests::scan();
        let e = save(&s, "Ball", &[Input::new("a.jpg")], &Settings::default(), &Sorted::default()).unwrap();
        assert_eq!(list().len(), 1);
        let mut x = s.edits;
        x.mm_per_unit = Some(2.0);
        change(&e.id, Some(" My ball "), Some(x)).unwrap();
        let (e2, s2) = open(&e.id).unwrap();
        assert_eq!((e2.name.as_str(), s2.edits.mm_per_unit), ("My ball", Some(2.0)));
        assert_eq!((s2.solid.pos.clone(), s2.solid.tri.clone(), s2.wrapped.as_ref().unwrap().uv.clone()), (s.solid.pos.clone(), s.solid.tri.clone(), s.wrapped.as_ref().unwrap().uv.clone()));
        // A clean-up sits beside the model and can be taken back.
        let job = crate::job::Job::new(|_| ());
        let how = crate::clean::Clean { faces: crate::clean::Faces::Triangles, count: 800, ..Default::default() };
        let c = crate::clean::clean(&s2, &how, &job).unwrap();
        let mut s2 = s2;
        keep_clean(&e.id, &mut s2, Some(c)).unwrap();
        let (e3, s3) = open(&e.id).unwrap();
        assert_eq!(e3.cleaned.as_ref().unwrap().after, s3.shape().0.tri.len());
        assert!(s3.shape().0.tri.len() <= 800 && s3.shape().1.unwrap().bumps.is_some() && s3.solid.tri.len() == s.solid.tri.len());
        let mut s3 = s3;
        assert!(keep_clean(&e.id, &mut s3, None).unwrap().cleaned.is_none());
        let (_, s2) = open(&e.id).unwrap();
        assert!(s2.cleaned.is_none() && !path_of(&e.id).unwrap().join("clean.bin").exists());
        assert!(size() > 1000 && delete("../etc").is_err() && open("nope").is_err());
        assert_eq!(clear().unwrap(), 1);
        assert!(list().is_empty() && dir.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
