//! Files a printer, a slicer or another 3D app can open.
use crate::model::{Finished, Scan};
use crate::solid::{normals, Mesh};
use anyhow::{bail, Context, Result};
use image::codecs::jpeg::JpegEncoder;
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};

/// (ending, name, what it is good for)
pub const FORMATS: &[(&str, &str, &str)] = &[
    ("3mf", "3MF", "3D printing, opens at the right size"),
    ("stl", "STL", "3D printing and CAD, any program"),
    ("obj", "OBJ", "Blender and others, with photo color"),
    ("glb", "GLB", "Web pages, AR and viewers, with photo color"),
    ("ply", "PLY", "MeshLab and others, color on the mesh"),
];

/// Writes the finished model. The ending of `path` says which kind. → every file written
pub fn save(scan: &Scan, path: &Path) -> Result<Vec<PathBuf>> {
    let kind = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !FORMATS.iter().any(|f| f.0 == kind) {
        bail!("Name the file with one of these endings: {}", FORMATS.iter().map(|f| f.0).collect::<Vec<_>>().join(", "));
    }
    let f = scan.finished(matches!(kind.as_str(), "obj" | "glb"));
    if f.solid.tri.is_empty() {
        bail!("The crop box leaves nothing of the model. Make it larger.");
    }
    let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("scan");
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    let mut also = vec![];
    let bytes = match kind.as_str() {
        "stl" => stl(&f.solid),
        "3mf" => three_mf(&f.solid, name)?,
        "ply" => ply(&f.solid, f.quads),
        "glb" => glb(&f, name)?,
        _ => {
            // Names inside an OBJ can't hold spaces.
            let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
            let (text, mtl) = obj(&f, &safe);
            let m = path.with_file_name(format!("{safe}.mtl"));
            write(&m, mtl.as_bytes())?;
            also.push(m);
            if let Some(w) = &f.wrapped {
                let p = path.with_file_name(format!("{safe}.jpg"));
                write(&p, &jpeg(&w.picture)?)?;
                also.push(p);
                if let Some(b) = &w.bumps {
                    let p = path.with_file_name(format!("{safe}-normal.png"));
                    write(&p, &png(b)?)?;
                    also.push(p);
                }
            }
            text.into_bytes()
        }
    };
    write(path, &bytes)?;
    let mut out = vec![path.to_path_buf()];
    out.extend(also);
    Ok(out)
}
/// All or nothing: a full disk never leaves half a file under the right name.
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    std::fs::write(&part, bytes).and_then(|_| std::fs::rename(&part, path)).with_context(|| format!("{} could not be written", path.display()))
}
pub fn jpeg(img: &image::RgbImage) -> Result<Vec<u8>> {
    let mut out = vec![];
    JpegEncoder::new_with_quality(&mut out, 92).encode_image(img)?;
    Ok(out)
}

pub fn png(img: &image::RgbImage) -> Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

/// STL has no units; slicers read the numbers as millimeters.
fn stl(m: &Mesh) -> Vec<u8> {
    let mut o = vec![0u8; 80];
    o.reserve(4 + m.tri.len() * 50);
    o.extend((m.tri.len() as u32).to_le_bytes());
    for t in &m.tri {
        let p = t.map(|i| m.pos[i as usize]);
        let (u, v): ([f32; 3], [f32; 3]) = (std::array::from_fn(|a| p[1][a] - p[0][a]), std::array::from_fn(|a| p[2][a] - p[0][a]));
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-20);
        n.iter().map(|v| v / l).chain(p.into_iter().flatten()).for_each(|v| o.extend(v.to_le_bytes()));
        o.extend([0, 0]);
    }
    o
}

/// One closed object in millimeters. Slicers open it at the right size.
fn three_mf(m: &Mesh, name: &str) -> Result<Vec<u8>> {
    let name = escape(name);
    let mut t = String::with_capacity(m.pos.len() * 60 + m.tri.len() * 40);
    write!(t, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n<metadata name=\"Title\">{name}</metadata>\n<resources><object id=\"1\" type=\"model\" name=\"{name}\"><mesh><vertices>\n")?;
    for p in &m.pos {
        write!(t, "<vertex x=\"{:.4}\" y=\"{:.4}\" z=\"{:.4}\"/>", p[0], p[1], p[2])?;
    }
    t += "\n</vertices><triangles>\n";
    for i in &m.tri {
        write!(t, "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>", i[0], i[1], i[2])?;
    }
    t += "\n</triangles></mesh></object></resources>\n<build><item objectid=\"1\"/></build>\n</model>\n";
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let how = zip::write::SimpleFileOptions::default();
    for (path, text) in [
        ("[Content_Types].xml", "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/></Types>"),
        ("_rels/.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/></Relationships>"),
        ("3D/3dmodel.model", &t),
    ] {
        z.start_file(path, how)?;
        z.write_all(text.as_bytes())?;
    }
    Ok(z.finish()?.into_inner())
}
fn escape(s: &str) -> String {
    s.chars().map(|c| if "<>&\"'".contains(c) || c.is_control() { format!("&#{};", if c.is_control() { 32 } else { c as u32 }) } else { c.to_string() }).collect()
}

fn ply(m: &Mesh, quads: bool) -> Vec<u8> {
    let mut o = format!("ply\nformat binary_little_endian 1.0\ncomment Roundabout\nelement vertex {}\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nelement face {}\nproperty list uchar int vertex_indices\nend_header\n", m.pos.len(), if quads { m.tri.len() / 2 } else { m.tri.len() }).into_bytes();
    for (p, c) in m.pos.iter().zip(&m.col) {
        p.iter().for_each(|v| o.extend(v.to_le_bytes()));
        o.extend(c);
    }
    if quads {
        for t in squares(&m.tri) {
            o.push(4);
            t.iter().for_each(|i| o.extend(i.to_le_bytes()));
        }
        return o;
    }
    for t in &m.tri {
        o.push(3);
        t.iter().for_each(|i| o.extend(i.to_le_bytes()));
    }
    o
}

/// Four-sided faces from the pairs of triangles they were kept as.
fn squares(tri: &[[u32; 3]]) -> impl Iterator<Item = [u32; 4]> + '_ {
    tri.chunks_exact(2).map(|t| [t[0][0], t[0][1], t[0][2], t[1][2]])
}

fn obj(f: &Finished, name: &str) -> (String, String) {
    let mut t = format!("# units: {}\nmtllib {name}.mtl\n", if f.millimeters { "millimeters" } else { "none set" });
    let mut mtl = String::from("newmtl plain\nKd 0.72 0.72 0.70\n");
    let colored = |t: &mut String, m: &Mesh| {
        for (p, c) in m.pos.iter().zip(&m.col) {
            let c = c.map(|v| v as f32 / 255.0);
            let _ = writeln!(t, "v {:.4} {:.4} {:.4} {:.4} {:.4} {:.4}", p[0], p[1], p[2], c[0], c[1], c[2]);
        }
    };
    let faces = |t: &mut String, m: &Mesh, from: usize| {
        *t += "usemtl plain\n";
        for i in &m.tri {
            let _ = writeln!(t, "f {} {} {}", i[0] as usize + 1 + from, i[1] as usize + 1 + from, i[2] as usize + 1 + from);
        }
    };
    if let Some(w) = &f.wrapped {
        for p in &w.pos {
            let _ = writeln!(t, "v {:.4} {:.4} {:.4}", p[0], p[1], p[2]);
        }
        // Ours runs down the picture; OBJ's runs up.
        for u in &w.uv {
            let _ = writeln!(t, "vt {:.6} {:.6}", u[0], 1.0 - u[1]);
        }
        t += "usemtl photo\n";
        if f.quads {
            for i in squares(&w.tri) {
                let _ = writeln!(t, "f {0}/{0} {1}/{1} {2}/{2} {3}/{3}", i[0] + 1, i[1] + 1, i[2] + 1, i[3] + 1);
            }
        } else {
            for i in &w.tri {
                let _ = writeln!(t, "f {0}/{0} {1}/{1} {2}/{2}", i[0] + 1, i[1] + 1, i[2] + 1);
            }
        }
        let _ = write!(mtl, "newmtl photo\nKd 1 1 1\nmap_Kd {name}.jpg\n");
        if w.bumps.is_some() {
            // The newer name for it, which Blender and others read.
            let _ = write!(mtl, "norm {name}-normal.png\n");
        }
        if !f.caps.tri.is_empty() {
            colored(&mut t, &f.caps);
            faces(&mut t, &f.caps, w.pos.len());
        }
    } else {
        colored(&mut t, &f.solid);
        faces(&mut t, &f.solid, 0);
    }
    (t, mtl)
}

/// glTF: y points up, lengths in meters.
fn glb(f: &Finished, name: &str) -> Result<Vec<u8>> {
    use serde_json::json;
    let mut bin: Vec<u8> = vec![];
    let (mut views, mut access, mut parts, mut looks) = (vec![], vec![], vec![], vec![]);
    let mut put = |bytes: Vec<u8>, target: Option<u32>| {
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let mut v = json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len()});
        if let Some(t) = target {
            v["target"] = json!(t);
        }
        bin.extend(bytes);
        views.push(v);
        views.len() - 1
    };
    let raw = |v: &mut dyn Iterator<Item = f32>| v.flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let k = if f.millimeters { 0.001 } else { 1.0 };
    let up = |p: &[f32; 3], k: f32| [p[0] * k, p[2] * k, -p[1] * k];
    let mut surface = |m: &Mesh, uv: Option<&[[f32; 2]]>, along: Option<(Vec<[f32; 3]>, Vec<[f32; 4]>)>, look: usize| {
        let pos: Vec<[f32; 3]> = m.pos.iter().map(|p| up(p, k)).collect();
        let (lo, hi) = crate::solid::bounds(&pos);
        let mut at = json!({});
        let mut add = |v: usize, kind: u32, count: usize, shape: &str, more: serde_json::Value| {
            let mut a = json!({"bufferView": v, "componentType": kind, "count": count, "type": shape});
            for (k, v) in more.as_object().unwrap() {
                a[k] = v.clone();
            }
            access.push(a);
            access.len() - 1
        };
        at["POSITION"] = json!(add(put(raw(&mut pos.iter().flatten().copied()), Some(34962)), 5126, pos.len(), "VEC3", json!({"min": lo, "max": hi})));
        let (own, run) = along.map_or_else(|| (normals(m), None), |(n, t)| (n, Some(t)));
        let n: Vec<[f32; 3]> = own.iter().map(|p| up(p, 1.0)).collect();
        at["NORMAL"] = json!(add(put(raw(&mut n.iter().flatten().copied()), Some(34962)), 5126, n.len(), "VEC3", json!({})));
        if let Some(run) = run {
            let t: Vec<f32> = run.iter().flat_map(|t| { let v = up(&[t[0], t[1], t[2]], 1.0); [v[0], v[1], v[2], t[3]] }).collect();
            at["TANGENT"] = json!(add(put(raw(&mut t.iter().copied()), Some(34962)), 5126, run.len(), "VEC4", json!({})));
        }
        if let Some(uv) = uv {
            at["TEXCOORD_0"] = json!(add(put(raw(&mut uv.iter().flatten().copied()), Some(34962)), 5126, uv.len(), "VEC2", json!({})));
        } else {
            // glTF wants colors in linear light, and four bytes each.
            let light = linear();
            let c: Vec<u8> = m.col.iter().flat_map(|c| [light[c[0] as usize], light[c[1] as usize], light[c[2] as usize], 255]).collect();
            at["COLOR_0"] = json!(add(put(c, Some(34962)), 5121, m.col.len(), "VEC4", json!({"normalized": true})));
        }
        let idx = add(put(m.tri.iter().flatten().flat_map(|i| i.to_le_bytes()).collect(), Some(34963)), 5125, m.tri.len() * 3, "SCALAR", json!({}));
        parts.push(json!({"attributes": at, "indices": idx, "material": look}));
    };
    let plain = json!({"pbrMetallicRoughness": {"metallicFactor": 0, "roughnessFactor": 1}});
    let mut head = json!({"asset": {"version": "2.0", "generator": "Roundabout"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0, "name": name}]});
    if let Some(w) = &f.wrapped {
        surface(&Mesh { pos: w.pos.clone(), col: vec![], tri: w.tri.clone() }, Some(&w.uv), w.bumps.is_some().then(|| crate::paint::frames(w)), 0);
        let mut look = json!({"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicFactor": 0, "roughnessFactor": 1}});
        if w.bumps.is_some() {
            look["normalTexture"] = json!({"index": 1});
        }
        looks.push(look);
        if !f.caps.tri.is_empty() {
            surface(&f.caps, None, None, 1);
            looks.push(plain);
        }
        let v = put(jpeg(&w.picture)?, None);
        head["images"] = json!([{"bufferView": v, "mimeType": "image/jpeg"}]);
        head["samplers"] = json!([{"magFilter": 9729, "minFilter": 9987, "wrapS": 33071, "wrapT": 33071}]);
        head["textures"] = json!([{"source": 0, "sampler": 0}]);
        if let Some(b) = &w.bumps {
            let v = put(png(b)?, None);
            head["images"].as_array_mut().unwrap().push(json!({"bufferView": v, "mimeType": "image/png"}));
            head["textures"].as_array_mut().unwrap().push(json!({"source": 1, "sampler": 0}));
        }
    } else {
        surface(&f.solid, None, None, 0);
        looks.push(plain);
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    head["meshes"] = json!([{"primitives": parts}]);
    head["materials"] = json!(looks);
    head["accessors"] = json!(access);
    head["bufferViews"] = json!(views);
    head["buffers"] = json!([{"byteLength": bin.len()}]);
    pack_glb(&head, bin)
}
/// What each step of a color is in linear light.
pub fn linear() -> Vec<u8> {
    (0..256).map(|v| { let s = v as f32 / 255.0; ((if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }) * 255.0).round() as u8 }).collect()
}
/// Both parts of a GLB file. `bin` has a length of whole fours.
pub fn pack_glb(head: &serde_json::Value, bin: Vec<u8>) -> Result<Vec<u8>> {
    let mut text = serde_json::to_vec(head)?;
    while text.len() % 4 != 0 {
        text.push(b' ');
    }
    let mut o = b"glTF".to_vec();
    o.extend(2u32.to_le_bytes());
    o.extend((28 + text.len() as u32 + bin.len() as u32).to_le_bytes());
    for (kind, part) in [(b"JSON", &text), (b"BIN\0", &bin)] {
        o.extend((part.len() as u32).to_le_bytes());
        o.extend(kind);
        o.extend(part);
    }
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cleaned_model_takes_its_shape_along() {
        use crate::clean::{clean, Clean, Faces};
        let mut s = crate::model::tests::scan();
        let job = crate::job::Job::new(|_| ());
        let dir = std::env::temp_dir().join(format!("roundabout-export-clean-{}", std::process::id()));
        s.cleaned = Some(clean(&s, &Clean { faces: Faces::Quads, count: 1200, ..Default::default() }, &job).unwrap());
        let n = s.shape().0.tri.len() / 2;
        assert_eq!(save(&s, &dir.join("a.obj")).unwrap().len(), 4);
        let t = std::fs::read_to_string(dir.join("a.obj")).unwrap();
        assert!(t.lines().filter(|l| l.starts_with("f ")).count() == n && t.lines().filter(|l| l.starts_with("f ")).all(|l| l.split(' ').count() == 5));
        save(&s, &dir.join("a.ply")).unwrap();
        assert!(String::from_utf8_lossy(&std::fs::read(dir.join("a.ply")).unwrap()[..400]).contains(&format!("element face {n}")));
        save(&s, &dir.join("a.glb")).unwrap();
        let g = std::fs::read(dir.join("a.glb")).unwrap();
        let k = u32::from_le_bytes(g[12..16].try_into().unwrap()) as usize;
        let head: serde_json::Value = serde_json::from_slice(&g[20..20 + k]).unwrap();
        assert!(head["materials"][0]["normalTexture"]["index"] == 1 && head["images"].as_array().unwrap().len() == 2);
        assert_eq!(head["accessors"][head["meshes"][0]["primitives"][0]["attributes"]["TANGENT"].as_u64().unwrap() as usize]["type"], "VEC4");
        // Cut, it is no longer all four-sided.
        let (lo, mut hi) = s.turned();
        hi[2] = (lo[2] + hi[2]) / 2.0;
        s.edits.crop = Some((lo, hi));
        assert!(s.finished(true).check.closed && !s.finished(true).quads);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_kind_of_file_is_written() {
        let mut s = crate::model::tests::scan();
        s.set_length(2, 50.0);
        let dir = std::env::temp_dir().join(format!("roundabout-export-{}", std::process::id()));
        for (kind, _, _) in FORMATS {
            let made = save(&s, &dir.join(format!("my ball.{kind}"))).unwrap();
            assert!(made.iter().all(|p| p.metadata().unwrap().len() > 60), "{kind}");
            assert_eq!(made.len(), if *kind == "obj" { 3 } else { 1 });
        }
        let b = std::fs::read(dir.join("my ball.stl")).unwrap();
        assert_eq!(b.len(), 84 + 50 * s.solid.tri.len());
        let g = std::fs::read(dir.join("my ball.glb")).unwrap();
        assert_eq!(u32::from_le_bytes(g[8..12].try_into().unwrap()) as usize, g.len());
        let n = u32::from_le_bytes(g[12..16].try_into().unwrap()) as usize;
        let head: serde_json::Value = serde_json::from_slice(&g[20..20 + n]).unwrap();
        assert!((head["accessors"][0]["max"][1].as_f64().unwrap() - 0.05).abs() < 1e-5);
        assert!(save(&s, &dir.join("x.doc")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
