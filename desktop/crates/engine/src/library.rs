//! Finished scans on this computer: one folder each, so that a person can find, copy or
//! delete them without the app too.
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
    let e = Entry { id, name: name.into(), made: now.as_secs(), inputs: inputs.into(), settings: settings.clone(), sorted: sorted.clone(), facts: scan.facts.clone(), edits: scan.edits, eyes: scan.eyes.clone() };
    let d = path_of(&e.id)?;
    std::fs::create_dir_all(&d)?;
    crate::export::write(&d.join("model.bin"), &pack(scan))?;
    if let Some(w) = &scan.wrapped {
        crate::export::write(&d.join("color.jpg"), &crate::export::jpeg(&w.picture)?)?;
    }
    let img = picture::render(&scan.finished(true), 25.0, 20.0, 256, Look::Color);
    crate::export::write(&d.join("picture.jpg"), &crate::export::jpeg(&img)?)?;
    // Last, so that a folder with this file in it is whole.
    write(&e)?;
    Ok(e)
}
pub fn open(id: &str) -> Result<(Entry, Scan)> {
    let e = read(id)?;
    let d = path_of(id)?;
    let (solid, wrapped) = unpack(&std::fs::read(d.join("model.bin"))?).context("The saved model is damaged")?;
    let wrapped = match wrapped {
        Some((pos, uv, tri)) => {
            let img = image::ImageReader::open(d.join("color.jpg"))?;
            Some(Wrapped { pos, uv, tri, picture: std::sync::Arc::new(img.decode()?.into_rgb8()) })
        }
        None => None,
    };
    let scan = Scan { solid, wrapped, eyes: e.eyes.clone(), facts: e.facts.clone(), edits: e.edits };
    Ok((e, scan))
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

const MARK: &[u8; 8] = b"RNDABT01";
fn pack(s: &Scan) -> Vec<u8> {
    let mut o = MARK.to_vec();
    let mut put = |b: &[u8]| {
        o.extend((b.len() as u64).to_le_bytes());
        o.extend(b);
    };
    put(bytemuck::cast_slice(&s.solid.pos));
    put(bytemuck::cast_slice(&s.solid.col));
    put(bytemuck::cast_slice(&s.solid.tri));
    if let Some(w) = &s.wrapped {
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
        assert_eq!((s2.solid.pos, s2.solid.tri, s2.wrapped.unwrap().uv), (s.solid.pos.clone(), s.solid.tri.clone(), s.wrapped.as_ref().unwrap().uv.clone()));
        assert!(size() > 1000 && delete("../etc").is_err() && open("nope").is_err());
        assert_eq!(clear().unwrap(), 1);
        assert!(list().is_empty() && dir.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
