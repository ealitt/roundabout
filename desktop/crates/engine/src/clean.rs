//! Cleaning and lightening a finished model: loose pieces, spikes, holes, noise, too many
//! triangles, or even four-sided faces. The model as built is kept, so all of it can be
//! taken back, and color and fine shape move over onto the new surface.
//!
//! Smoothing keeps edges by evening out the directions of the faces first and moving the
//! corners after them (Zheng, Fu, Au and Tai 2011). Fewer triangles come from meshoptimizer
//! (MIT, Arseny Kapoulkine), four-sided faces from quadrs (MIT, Samuel Carlsson), which
//! follows Instant Meshes (Jakob, Tarini, Panozzo and Sorkine-Hornung 2015).
use crate::job::Job;
use crate::model::Scan;
use crate::paint::{frames, lay_out, Wrapped};
use crate::solid::{self, bounds, compact, normals, Map, Mesh, Tri};
use anyhow::{bail, Result};
use image::RgbImage;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Faces {
    /// As they are.
    Keep,
    /// As few as show the same shape.
    Fewer,
    /// Triangles, about `count` of them.
    Triangles,
    /// Even four-sided faces, about `count` of them.
    Quads,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clean {
    /// Drop pieces smaller than this share of the largest one, 0..1. 0 keeps all.
    pub pieces: f64,
    pub spikes: bool,
    pub holes: bool,
    /// How strongly noise is evened out, 0..10.
    pub smooth: u32,
    pub faces: Faces,
    pub count: usize,
}
impl Default for Clean {
    fn default() -> Self {
        Clean { pieces: 0.05, spikes: true, holes: true, smooth: 2, faces: Faces::Fewer, count: 10_000 }
    }
}
pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    pub how: Clean,
}
const TIDY: Clean = Clean { pieces: 0.05, spikes: true, holes: true, smooth: 2, faces: Faces::Fewer, count: 10_000 };
pub const PRESETS: &[Preset] = &[
    Preset { id: "tidy", label: "Tidy up", about: "Loose bits, spikes, holes and noise go. The same shape with far fewer triangles.", how: TIDY },
    Preset { id: "light", label: "Make it light", about: "For web pages, AR and games: 10,000 triangles. Fine detail stays in its picture.", how: Clean { smooth: 1, faces: Faces::Triangles, ..TIDY } },
    Preset { id: "quads", label: "Even squares", about: "Four-sided faces, for sculpting and editing in Blender. Save it as OBJ.", how: Clean { faces: Faces::Quads, count: 20_000, ..TIDY } },
];
/// The least and most faces that can be asked for.
pub const COUNT: (usize, usize) = (500, 5_000_000);
pub const QUADS: usize = 100_000;

impl Clean {
    /// A preset with the person's own values in place of its own: pieces (percent), spikes,
    /// holes, smooth, faces and count.
    pub fn of(preset: &str, own: &serde_json::Map<String, serde_json::Value>) -> Result<Clean> {
        let ids = || PRESETS.iter().map(|p| p.id).collect::<Vec<_>>().join(", ");
        let p = PRESETS.iter().find(|p| p.id == preset).ok_or_else(|| anyhow::anyhow!("There is no clean-up called {preset}. Use one of: {}", ids()))?;
        let mut v = serde_json::to_value(p.how)?;
        for (k, x) in own {
            v[k] = match (k.as_str(), x.as_f64()) {
                ("pieces", Some(x)) => (x / 100.0).into(),
                ("pieces" | "spikes" | "holes" | "smooth" | "faces" | "count", _) => x.clone(),
                _ => bail!("A clean-up has no setting called {k}"),
            };
        }
        // Asked for a number of faces without a kind: triangles.
        if own.contains_key("count") && !own.contains_key("faces") && !matches!(p.how.faces, Faces::Triangles | Faces::Quads) {
            v["faces"] = "triangles".into();
        }
        let c: Clean = serde_json::from_value(v).map_err(|e| anyhow::anyhow!("The clean-up was not understood: {e}"))?;
        c.check()?;
        Ok(c)
    }
    pub fn check(&self) -> Result<()> {
        if !(0.0..=1.0).contains(&self.pieces) {
            bail!("pieces must be from 0 to 100 percent");
        }
        if self.smooth > 10 {
            bail!("smooth must be from 0 to 10");
        }
        let most = if self.faces == Faces::Quads { QUADS } else { COUNT.1 };
        if matches!(self.faces, Faces::Triangles | Faces::Quads) && !(COUNT.0..=most).contains(&self.count) {
            bail!("count must be from {} to {most}", COUNT.0);
        }
        Ok(())
    }
}

/// What the cleaning did, for the person and for agents.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Done {
    pub how: Option<Clean>,
    pub before: usize,
    /// Triangles now; four-sided faces count as two.
    pub after: usize,
    pub pieces: usize,
    pub spikes: usize,
    pub holes: usize,
    /// How far the surface moved, usually and at most, as a share of the model's longest side.
    pub moved: f64,
    pub moved_most: f64,
    pub closed: bool,
    pub quads: bool,
    pub seconds: f64,
}

/// 52688 → 52,688
fn thousands(n: usize) -> String {
    let t = n.to_string();
    t.chars().enumerate().flat_map(|(i, c)| (i > 0 && (t.len() - i) % 3 == 0).then_some(',').into_iter().chain([c])).collect()
}

impl Done {
    /// In a sentence or two. `long` is the model's longest side in millimeters, if known.
    pub fn words(&self, long: Option<f64>) -> String {
        let n = |n: usize, one: &str, many: &str| (n > 0).then(|| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") });
        let gone: Vec<String> = [n(self.pieces, "loose piece", "loose pieces"), n(self.spikes, "spike", "spikes")].into_iter().flatten().collect();
        let faces = if self.quads { format!("{} squares", thousands(self.after / 2)) } else { format!("{} triangles", thousands(self.after)) };
        let mut t = format!("{faces} instead of {} triangles.", thousands(self.before));
        if !gone.is_empty() {
            t += &format!(" {} gone.", gone.join(" and "));
        }
        if let Some(h) = n(self.holes, "hole", "holes") {
            t += &format!(" {h} closed.");
        }
        t + &match long {
            Some(l) => format!(" The surface moved {:.2} mm, {:.2} mm at most.", self.moved * l, self.moved_most * l),
            None => format!(" The surface moved {:.2}% of its length, {:.1}% at most.", self.moved * 100.0, self.moved_most * 100.0),
        }
    }
}

/// The cleaned surface. With `quads`, each two triangles in a row are one four-sided face.
#[derive(Clone)]
pub struct Cleaned {
    pub solid: Mesh,
    pub wrapped: Option<Wrapped>,
    pub done: Done,
}

type P = [f32; 3];
fn minus(a: P, b: P) -> P {
    std::array::from_fn(|k| a[k] - b[k])
}
fn dot(a: P, b: P) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: P, b: P) -> P {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: P) -> P {
    let l = dot(a, a).sqrt().max(1e-30);
    a.map(|v| v / l)
}

/// Lists of numbers of different lengths, one after the other.
struct Lists {
    from: Vec<u32>,
    all: Vec<u32>,
}
impl Lists {
    fn new(n: usize, mut pairs: Vec<(u32, u32)>) -> Lists {
        pairs.par_sort_unstable();
        pairs.dedup();
        let mut from = vec![0u32; n + 1];
        pairs.iter().for_each(|p| from[p.0 as usize + 1] += 1);
        (0..n).for_each(|i| from[i + 1] += from[i]);
        Lists { from, all: pairs.into_iter().map(|p| p.1).collect() }
    }
    fn of(&self, i: usize) -> &[u32] {
        &self.all[self.from[i] as usize..self.from[i + 1] as usize]
    }
}
/// The corners joined to each corner.
fn joined(m: &Mesh) -> Lists {
    Lists::new(m.pos.len(), m.tri.par_iter().flat_map_iter(|t| (0..3).flat_map(move |k| { let (a, b) = (t[k], t[(k + 1) % 3]); [(a, b), (b, a)] })).collect())
}
/// The faces around each corner.
fn around(m: &Mesh) -> Lists {
    Lists::new(m.pos.len(), m.tri.par_iter().enumerate().flat_map_iter(|(f, t)| t.iter().map(move |i| (*i, f as u32))).collect())
}

/// How many separate pieces there are.
fn pieces(m: &Mesh) -> usize {
    let near = joined(m);
    let mut seen = vec![false; m.pos.len()];
    let mut n = 0;
    for s in 0..m.pos.len() {
        if seen[s] || near.of(s).is_empty() {
            continue;
        }
        n += 1;
        seen[s] = true;
        let mut todo = vec![s as u32];
        while let Some(i) = todo.pop() {
            for j in near.of(i as usize) {
                if !std::mem::replace(&mut seen[*j as usize], true) {
                    todo.push(*j);
                }
            }
        }
    }
    n
}

/// Pulls corners that stick out like needles back to the surface around them. → how many
fn flatten_spikes(m: &mut Mesh) -> usize {
    let near = joined(m);
    let mut hit = vec![false; m.pos.len()];
    for _ in 0..8 {
        let out: Vec<Option<P>> = (0..m.pos.len())
            .into_par_iter()
            .map(|i| {
                let l = near.of(i);
                if l.len() < 3 {
                    return None;
                }
                let mut mean = [0f32; 3];
                l.iter().for_each(|j| (0..3).for_each(|k| mean[k] += m.pos[*j as usize][k] / l.len() as f32));
                // Needle: farther from the middle of its neighbors than they are from each other.
                let wide = l.iter().map(|j| { let d = minus(m.pos[*j as usize], mean); dot(d, d).sqrt() }).sum::<f32>() / l.len() as f32;
                let d = minus(m.pos[i], mean);
                (dot(d, d).sqrt() > 1.5 * wide).then_some(mean)
            })
            .collect();
        let mut any = false;
        for (i, p) in out.into_iter().enumerate() {
            if let Some(p) = p {
                m.pos[i] = p;
                hit[i] = true;
                any = true;
            }
        }
        if !any {
            break;
        }
    }
    hit.iter().filter(|h| **h).count()
}

/// Evens out noise and keeps edges: first the directions of the faces, each after the
/// neighbors that face much the same way, then the corners to match.
fn smooth(m: &mut Mesh, strength: u32, job: &Job) -> Result<()> {
    let at = around(m);
    let shape = |pos: &[P], t: &Tri| { let p = t.map(|i| pos[i as usize]); let n = cross(minus(p[1], p[0]), minus(p[2], p[0])); let a = dot(n, n).sqrt(); (n.map(|v| v / a.max(1e-30)), a, std::array::from_fn::<f32, 3, _>(|k| (p[0][k] + p[1][k] + p[2][k]) / 3.0)) };
    let faces: Vec<(P, f32, P)> = m.tri.par_iter().map(|t| shape(&m.pos, t)).collect();
    let mut nrm: Vec<P> = faces.iter().map(|f| f.0).collect();
    // Usual distance between neighbors' middles.
    let step = {
        let some = (m.tri.len() / 20_000).max(1);
        let d: Vec<f32> = (0..m.tri.len()).step_by(some).filter_map(|f| at.of(m.tri[f][0] as usize).iter().find(|g| **g as usize != f).map(|g| { let d = minus(faces[f].2, faces[*g as usize].2); dot(d, d).sqrt() })).collect();
        (d.iter().sum::<f32>() / d.len().max(1) as f32).max(1e-20)
    };
    let (far, turn) = (-0.5 / (2.0 * step).powi(2), -0.5 / 0.35f32.powi(2));
    for round in 0..2 + 2 * strength {
        job.check()?;
        job.progress("clean", 0.1 + 0.3 * round as f64 / (2 + 2 * strength) as f64, "Evening out noise");
        nrm = (0..m.tri.len())
            .into_par_iter()
            .map(|f| {
                let (own, mid) = (nrm[f], faces[f].2);
                let mut sum = [0f32; 3];
                for i in m.tri[f] {
                    for g in at.of(i as usize) {
                        let (o, (_, area, c)) = (nrm[*g as usize], faces[*g as usize]);
                        let (d, e) = (minus(c, mid), minus(o, own));
                        let w = area * (dot(d, d) * far + dot(e, e) * turn).exp();
                        (0..3).for_each(|k| sum[k] += w * o[k]);
                    }
                }
                if dot(sum, sum) > 0.0 { unit(sum) } else { own }
            })
            .collect();
    }
    for _ in 0..10 {
        job.check()?;
        let mid: Vec<P> = m.tri.par_iter().map(|t| shape(&m.pos, t).2).collect();
        let pos = m.pos.par_iter().enumerate().map(|(i, p)| {
            let l = at.of(i);
            let mut go = [0f32; 3];
            for f in l {
                let n = nrm[*f as usize];
                let d = dot(n, minus(mid[*f as usize], *p));
                (0..3).for_each(|k| go[k] += n[k] * d);
            }
            std::array::from_fn(|k| p[k] + go[k] / l.len().max(1) as f32)
        }).collect();
        m.pos = pos;
    }
    Ok(())
}

/// Fewer triangles: about `count`, or as few as keep within `off` of the shape.
fn simplify(m: &Mesh, count: usize, off: f32) -> Result<Mesh> {
    simplify_by(m, count, off, meshopt::SimplifyOptions::None)
}
fn simplify_by(m: &Mesh, count: usize, off: f32, how: meshopt::SimplifyOptions) -> Result<Mesh> {
    let idx: Vec<u32> = m.tri.iter().flatten().copied().collect();
    let adapter = meshopt::VertexDataAdapter::new(bytemuck::cast_slice(&m.pos), 12, 0)?;
    let less = meshopt::simplify(&idx, &adapter, count * 3, off, how, None);
    Ok(compact(m, less.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect()))
}

/// Four-sided faces, as pairs of triangles.
fn squares(m: &Mesh, count: usize) -> Result<Mesh> {
    // The fields it lines the faces up with need only so much detail.
    let base = if m.tri.len() > count * 5 { simplify(m, (count * 4).clamp(20_000, 250_000), 1.0)? } else { m.clone() };
    let (lo, hi) = bounds(&base.pos);
    let long = (0..3).map(|a| hi[a] - lo[a]).fold(1e-20, f32::max);
    let given = quadrs::Mesh {
        vertices: base.pos.iter().map(|p| quadrs::Vec3::new(((p[0] - lo[0]) / long) as f64, ((p[1] - lo[1]) / long) as f64, ((p[2] - lo[2]) / long) as f64)).collect(),
        faces: base.tri.iter().map(|t| t.iter().map(|i| *i as usize).collect()).collect(),
    };
    // Each face comes out cut in four.
    let mut options = quadrs::RemeshOptions::new(quadrs::RemeshTarget::FaceCount((count / 4).max(50)));
    options.seed = Some(1);
    let made = quadrs::remesh(&given, &options).map_err(|e| anyhow::anyhow!("The faces could not be laid out: {e}"))?.mesh;
    let mut tri = vec![];
    for f in &made.faces {
        let [a, b, c, d] = f[..] else { bail!("The faces could not all be made four-sided") };
        let f = [a as u32, b as u32, c as u32, d as u32];
        tri.push([f[0], f[1], f[2]]);
        tri.push([f[0], f[2], f[3]]);
    }
    Ok(Mesh { pos: made.vertices.iter().map(|v| [v.x as f32 * long + lo[0], v.y as f32 * long + lo[1], v.z as f32 * long + lo[2]]).collect(), col: vec![], tri })
}

/// Four-sided faces that never leave a gap, though less even: triangles joined in twos where
/// that gives a good shape, and every face then cut from its middle to the middles of its sides.
fn paired(m: &Mesh, count: usize) -> Result<Mesh> {
    // Most faces come out of a pair, as four; the rest of a triangle, as three.
    let base = if m.tri.len() * 2 > count { simplify_by(m, (count / 2).max(50), 1.0, meshopt::SimplifyOptions::Regularize)? } else { m.clone() };
    let at = |i: u32| base.pos[i as usize];
    let mut side: Map<(u32, u32), u32> = Map::default();
    for (f, t) in base.tri.iter().enumerate() {
        (0..3).for_each(|k| { side.insert((t[k], t[(k + 1) % 3]), f as u32); });
    }
    let dir: Vec<P> = base.tri.iter().map(|t| unit(cross(minus(at(t[1]), at(t[0])), minus(at(t[2]), at(t[0]))))).collect();
    // How far the corners of a pair are from square, and how far it is from flat.
    let mut pairs: Vec<(f32, u32, u32, [u32; 4])> = vec![];
    for (f, t) in base.tri.iter().enumerate() {
        for k in 0..3 {
            let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            let Some(&g) = side.get(&(b, a)) else { continue };
            if f as u32 >= g {
                continue;
            }
            let Some(&d) = base.tri[g as usize].iter().find(|i| **i != a && **i != b) else { continue };
            let q = [a, d, b, c];
            let bent = 1.0 - dot(dir[f], dir[g as usize]);
            let worst = (0..4).map(|i| { let p = at(q[i]); dot(unit(minus(at(q[(i + 1) % 4]), p)), unit(minus(at(q[(i + 3) % 4]), p))).abs() }).fold(0f32, f32::max);
            if d != c && bent < 0.5 && worst < 0.9 {
                pairs.push((worst + bent * 2.0, f as u32, g, q));
            }
        }
    }
    pairs.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut used = vec![false; base.tri.len()];
    let mut faces: Vec<Vec<u32>> = vec![];
    for (_, f, g, q) in pairs {
        if !used[f as usize] && !used[g as usize] {
            (used[f as usize], used[g as usize]) = (true, true);
            faces.push(q.to_vec());
        }
    }
    faces.extend(base.tri.iter().zip(&used).filter(|(_, u)| !**u).map(|(t, _)| t.to_vec()));
    let mut out = Mesh { pos: base.pos.clone(), ..Default::default() };
    let mut middle: Map<(u32, u32), u32> = Map::default();
    for f in &faces {
        let n = f.len();
        let c = out.pos.len() as u32;
        out.pos.push(std::array::from_fn(|k| f.iter().map(|i| at(*i)[k]).sum::<f32>() / n as f32));
        let mid: Vec<u32> = (0..n)
            .map(|i| {
                let (a, b) = (f[i], f[(i + 1) % n]);
                *middle.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    out.pos.push(std::array::from_fn(|k| (at(a)[k] + at(b)[k]) / 2.0));
                    out.pos.len() as u32 - 1
                })
            })
            .collect();
        for i in 0..n {
            out.tri.push([f[i], mid[i], c]);
            out.tri.push([f[i], c, mid[(i + n - 1) % n]]);
        }
    }
    Ok(out)
}

// ── From one surface to another ─────────────────────────────────────────────────
/// Finds the nearest place on a surface.
struct Nearest<'a> {
    pos: &'a [P],
    tri: &'a [Tri],
    lo: P,
    cell: f32,
    size: [i64; 3],
    from: Map<u64, (u32, u32)>,
    list: Vec<u32>,
}
#[derive(Clone, Copy)]
struct Place {
    tri: u32,
    share: P,
    far: f32,
}
impl<'a> Nearest<'a> {
    fn new(pos: &'a [P], tri: &'a [Tri]) -> Self {
        let (lo, hi) = bounds(pos);
        let long = (0..3).map(|a| hi[a] - lo[a]).fold(1e-20, f32::max);
        let some = (tri.len() / 20_000).max(1);
        let edge = tri.iter().step_by(some).map(|t| { let d = minus(pos[t[0] as usize], pos[t[1] as usize]); dot(d, d).sqrt() }).sum::<f32>() / tri.len().div_ceil(some) as f32;
        let cell = (edge * 1.5).max(long / 600.0);
        let size: [i64; 3] = std::array::from_fn(|a| ((hi[a] - lo[a]) / cell) as i64 + 1);
        let mut n = Nearest { pos, tri, lo, cell, size, from: Map::default(), list: vec![] };
        let mut all: Vec<(u64, u32)> = tri
            .par_iter()
            .enumerate()
            .flat_map_iter(|(f, t)| {
                let p = t.map(|i| pos[i as usize]);
                let a = n.cell_of(std::array::from_fn(|k| p[0][k].min(p[1][k]).min(p[2][k])));
                let b = n.cell_of(std::array::from_fn(|k| p[0][k].max(p[1][k]).max(p[2][k])));
                let size = n.size;
                (a[2]..=b[2]).flat_map(move |z| (a[1]..=b[1]).flat_map(move |y| (a[0]..=b[0]).map(move |x| (((z * size[1] + y) * size[0] + x) as u64, f as u32))))
            })
            .collect();
        all.par_sort_unstable();
        let mut at = 0u32;
        for g in all.chunk_by(|a, b| a.0 == b.0) {
            n.from.insert(g[0].0, (at, at + g.len() as u32));
            at += g.len() as u32;
        }
        n.list = all.into_iter().map(|v| v.1).collect();
        n
    }
    fn cell_of(&self, p: P) -> [i64; 3] {
        std::array::from_fn(|a| (((p[a] - self.lo[a]) / self.cell) as i64).clamp(0, self.size[a] - 1))
    }
    /// The nearest place, on a face that looks the way of `n` if there is one about as near.
    /// `start`: a face that is likely close, which saves most of the search.
    fn find(&self, p: P, n: P, start: Option<u32>) -> Option<Place> {
        let fits = |f: P| dot(f, n) > 0.2;
        let any = self.look(p, start, |_| true)?;
        if fits(self.faces(any.tri)) {
            return Some(any);
        }
        Some(self.look(p, None, fits).filter(|a| a.far <= any.far * 3.0 + self.cell).unwrap_or(any))
    }
    fn corners(&self, f: u32) -> [P; 3] {
        self.tri[f as usize].map(|i| self.pos[i as usize])
    }
    fn faces(&self, f: u32) -> P {
        let t = self.corners(f);
        unit(cross(minus(t[1], t[0]), minus(t[2], t[0])))
    }
    fn on(&self, p: P, f: u32) -> Place {
        let t = self.corners(f);
        let share = nearest_in(p, t);
        let d = std::array::from_fn(|k| p[k] - share[0] * t[0][k] - share[1] * t[1][k] - share[2] * t[2][k]);
        Place { tri: f, share, far: dot(d, d).sqrt() }
    }
    fn look(&self, p: P, start: Option<u32>, fits: impl Fn(P) -> bool) -> Option<Place> {
        let c = self.cell_of(p);
        let mut best: Option<Place> = start.map(|f| self.on(p, f));
        for ring in 0i64..12 {
            // Nothing in this ring can be nearer than its inner side.
            if best.is_some_and(|b| b.far <= (ring - 1).max(0) as f32 * self.cell) {
                break;
            }
            for z in -ring..=ring {
                for y in -ring..=ring {
                    let edge = z.abs() == ring || y.abs() == ring;
                    for x in (-ring..=ring).step_by(if edge || ring == 0 { 1 } else { 2 * ring as usize }) {
                        let k = [c[0] + x, c[1] + y, c[2] + z];
                        if (0..3).any(|a| k[a] < 0 || k[a] >= self.size[a]) {
                            continue;
                        }
                        if let Some(b) = &best {
                            let out: P = std::array::from_fn(|a| { let lo = self.lo[a] + k[a] as f32 * self.cell; (lo - p[a]).max(p[a] - lo - self.cell).max(0.0) });
                            if dot(out, out) >= b.far * b.far {
                                continue;
                            }
                        }
                        let Some((a, b)) = self.from.get(&(((k[2] * self.size[1] + k[1]) * self.size[0] + k[0]) as u64)) else { continue };
                        for f in &self.list[*a as usize..*b as usize] {
                            let at = self.on(p, *f);
                            if best.is_none_or(|b| at.far < b.far) && fits(self.faces(*f)) {
                                best = Some(at);
                            }
                        }
                    }
                }
            }
        }
        best
    }
}
/// The point of a triangle nearest to p, as shares of its corners (Ericson 2005).
fn nearest_in(p: P, [a, b, c]: [P; 3]) -> P {
    let (ab, ac, ap) = (minus(b, a), minus(c, a), minus(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let bp = minus(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3).max(1e-30);
        return [1.0 - v, v, 0.0];
    }
    let cp = minus(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6).max(1e-30);
        return [1.0 - w, 0.0, w];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6)).max(1e-30);
        return [0.0, 1.0 - w, w];
    }
    let s = 1.0 / (va + vb + vc).max(1e-30);
    [va * s, vb * s, vc * s]
}

/// The surface that color and fine shape come from.
struct Source<'a> {
    near: Nearest<'a>,
    nrm: Vec<P>,
    uv: Option<(&'a [[f32; 2]], &'a RgbImage)>,
    col: &'a [[u8; 3]],
}
impl Source<'_> {
    fn color(&self, at: &Place) -> P {
        let t = self.near.tri[at.tri as usize].map(|i| i as usize);
        match &self.uv {
            Some((uv, img)) => {
                let g = |a: usize| (0..3).map(|k| at.share[k] * uv[t[k]][a]).sum::<f32>();
                crate::paint::read(img, g(0), g(1))
            }
            None => std::array::from_fn(|c| (0..3).map(|k| at.share[k] * self.col[t[k]][c] as f32).sum()),
        }
    }
    fn direction(&self, at: &Place) -> P {
        let t = self.near.tri[at.tri as usize];
        unit(std::array::from_fn(|a| (0..3).map(|k| at.share[k] * self.nrm[t[k] as usize][a]).sum()))
    }
}

/// The same corners in another place: the picture stays as it is.
fn move_along(w: &Wrapped, before: &[P], after: &[P]) -> Wrapped {
    let key = |p: &P| p.map(f32::to_bits);
    let to: std::collections::HashMap<[u32; 3], u32> = before.iter().enumerate().map(|(i, p)| (key(p), i as u32)).collect();
    let at: Vec<Option<u32>> = w.pos.par_iter().map(|p| to.get(&key(p)).copied()).collect();
    let mut keep = vec![u32::MAX; w.pos.len()];
    let mut out = Wrapped { pos: vec![], uv: vec![], tri: vec![], ..w.clone() };
    for t in &w.tri {
        if t.iter().any(|i| at[*i as usize].is_none()) {
            continue;
        }
        out.tri.push(t.map(|i| {
            let i = i as usize;
            if keep[i] == u32::MAX {
                keep[i] = out.pos.len() as u32;
                out.pos.push(after[at[i].unwrap() as usize]);
                out.uv.push(w.uv[i]);
            }
            keep[i]
        }));
    }
    out
}

/// A picture of the source's color around `m`, and one of its fine shape.
fn carry_over(m: &Mesh, from: &Source, side: u32, job: &Job) -> Result<Wrapped> {
    let (mut w, high) = lay_out(m, side)?;
    let (wd, ht) = (side as usize, high as usize);
    let size = [wd as f32, ht as f32];
    let (nrm, tan) = frames(&w);
    // Which triangle, and where on it, for every pixel of the picture.
    let mut on = vec![(u32::MAX, [0f32; 3]); wd * ht];
    for (f, t) in w.tri.iter().enumerate() {
        let q = t.map(|i| { let u = w.uv[i as usize]; [u[0] * size[0] - 0.5, u[1] * size[1] - 0.5, 0.0] });
        crate::paint::raster_wide(&q, wd, ht, |i, b| {
            // A pixel inside a triangle belongs to it more than to one it only touches.
            let inside = |b: &P| b[0].min(b[1]).min(b[2]);
            if on[i].0 == u32::MAX || inside(&b) > inside(&on[i].1) {
                on[i] = (f as u32, b);
            }
        });
    }
    job.check()?;
    job.progress("clean", 0.7, "Moving the color over");
    let run: Vec<P> = tan.iter().map(|t| [t[0], t[1], t[2]]).collect();
    let mut picture = vec![0u8; wd * ht * 3];
    let mut bumps = vec![0u8; wd * ht * 3];
    let mut painted = vec![0u8; wd * ht];
    picture.par_chunks_mut(wd * 3).zip(bumps.par_chunks_mut(wd * 3)).zip(painted.par_chunks_mut(wd)).enumerate().try_for_each(|(y, ((pr, br), dr))| -> Result<()> {
        if y % 64 == 0 {
            job.check()?;
        }
        let mut last = None;
        for x in 0..wd {
            let (f, b) = on[y * wd + x];
            pr[x * 3..x * 3 + 3].copy_from_slice(&[150; 3]);
            br[x * 3..x * 3 + 3].copy_from_slice(&[128, 128, 255]);
            if f == u32::MAX {
                continue;
            }
            let t = w.tri[f as usize].map(|i| i as usize);
            let mix = |v: &[P]| -> P { std::array::from_fn(|a| (0..3).map(|k| b[k] * v[t[k]][a]).sum()) };
            let n = mix(&nrm);
            let Some(at) = from.near.find(mix(&w.pos), unit(n), last) else { continue };
            last = Some(at.tri);
            dr[x] = 1;
            let c = from.color(&at);
            (0..3).for_each(|a| pr[x * 3 + a] = c[a].round().clamp(0.0, 255.0) as u8);
            // The direction there, as seen from this corner's own frame.
            let (n, r) = (unit(n), mix(&run));
            let r = unit(minus(r, n.map(|v| v * dot(n, r))));
            let up = cross(n, r).map(|v| v * tan[t[0]][3]);
            let d = from.direction(&at);
            let d = unit([dot(d, r), dot(d, up), dot(d, n).max(0.1)]);
            (0..3).for_each(|a| br[x * 3 + a] = ((d[a] * 0.5 + 0.5) * 255.0).round() as u8);
        }
        Ok(())
    })?;
    let mut done = painted.clone();
    crate::paint::spread_out(&mut picture, &mut painted, wd, ht, 6);
    crate::paint::spread_out(&mut bumps, &mut done, wd, ht, 6);
    w.picture = Arc::new(RgbImage::from_raw(side, high, picture).unwrap());
    w.bumps = Some(Arc::new(RgbImage::from_raw(side, high, bumps).unwrap()));
    Ok(w)
}

/// Cleans a finished model. The model itself stays as it is.
pub fn clean(scan: &Scan, how: &Clean, job: &Job) -> Result<Cleaned> {
    how.check()?;
    let begun = Instant::now();
    let given = &scan.solid;
    if given.tri.is_empty() {
        bail!("There is no surface to clean");
    }
    let (lo, hi) = bounds(&given.pos);
    let long = (0..3).map(|a| hi[a] - lo[a]).fold(1e-20, f32::max);
    let mut done = Done { how: Some(*how), before: given.tri.len(), ..Default::default() };
    job.progress("clean", 0.0, "Looking for loose pieces");
    let mut m = Mesh { pos: given.pos.clone(), col: given.col.clone(), tri: given.tri.iter().filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).copied().collect() };
    if how.pieces > 0.0 {
        let n = pieces(&m);
        if n > 1 {
            m = solid::drop_specks(&m, how.pieces);
            done.pieces = n - pieces(&m);
        }
    }
    if how.holes {
        done.holes = solid::holes(&m);
        if done.holes > 0 {
            m = solid::close_holes(&m, f32::INFINITY, f32::INFINITY);
        }
    }
    let tri = std::mem::take(&mut m.tri);
    m = compact(&m, tri);
    job.check()?;
    let before = m.pos.clone();
    if how.spikes {
        done.spikes = flatten_spikes(&mut m);
    }
    if how.smooth > 0 {
        smooth(&mut m, how.smooth, job)?;
    }
    let moved = scan.wrapped.as_ref().map(|w| move_along(w, &before, &m.pos));
    job.check()?;
    job.progress("clean", 0.45, if how.faces == Faces::Quads { "Laying out even faces" } else { "Choosing triangles" });
    let out = match how.faces {
        Faces::Keep => None,
        Faces::Fewer => Some(simplify(&m, 0, 0.0004)?),
        Faces::Triangles if m.tri.len() <= how.count => None,
        Faces::Triangles => Some(simplify(&m, how.count, 1.0)?),
        Faces::Quads => {
            // Now and then a layout leaves a gap. No two are quite alike, so the next one may fit.
            // Through very thin parts none does: there the surface's own triangles are paired.
            let whole = solid::inspect(&m).closed;
            let mut n = squares(&m, how.count)?;
            let mut gaps = solid::inspect(&n).open_edges;
            for _ in 0..2 {
                if !whole || gaps == 0 || gaps > 40 {
                    break;
                }
                job.check()?;
                n = squares(&m, how.count)?;
                gaps = solid::inspect(&n).open_edges;
            }
            if whole && gaps > 0 {
                job.log(format!("{gaps} edges of the even faces stay open, so triangles are paired instead"));
                n = paired(&m, how.count)?;
            }
            Some(n)
        }
    };
    done.quads = how.faces == Faces::Quads;
    let (solid, wrapped) = match out {
        None => (m, moved),
        Some(mut n) => {
            job.check()?;
            let soft = normals(&m);
            let key = |p: &P| p.map(f32::to_bits);
            let near = Nearest::new(&m.pos, &m.tri);
            if done.quads {
                // Onto the surface itself, which the even faces only come close to.
                n.pos = n.pos.par_iter().zip(normals(&n)).map(|(p, d)| near.find(*p, d, None).filter(|a| a.far < long * 0.02).map_or(*p, |a| { let t = m.tri[a.tri as usize].map(|i| m.pos[i as usize]); std::array::from_fn(|k| (0..3).map(|c| a.share[c] * t[c][k]).sum()) })).collect();
            }
            let source = match &moved {
                Some(w) => {
                    let dir: std::collections::HashMap<[u32; 3], u32> = m.pos.iter().enumerate().map(|(i, p)| (key(p), i as u32)).collect();
                    let nrm = w.pos.par_iter().map(|p| dir.get(&key(p)).map_or([0.0, 0.0, 1.0], |i| soft[*i as usize])).collect();
                    Source { near: Nearest::new(&w.pos, &w.tri), nrm, uv: Some((&w.uv, &w.picture)), col: &[] }
                }
                None => Source { near, nrm: soft, uv: None, col: &m.col },
            };
            n.col = n.pos.par_iter().zip(normals(&n)).map(|(p, d)| source.near.find(*p, d, None).map_or([150; 3], |a| source.color(&a).map(|v| v.round().clamp(0.0, 255.0) as u8))).collect();
            // As sharp as the picture it comes from, and no larger than this surface can use.
            let side = match (&moved, n.tri.len()) {
                (Some(w), t) => w.picture.width().min(if t <= 60_000 { 4096 } else { 8192 }),
                (None, _) => 2048,
            };
            let w = carry_over(&n, &source, side, job)?;
            (n, Some(w))
        }
    };
    job.check()?;
    job.progress("clean", 0.95, "Measuring the difference");
    let old = Nearest::new(&given.pos, &given.tri);
    let some = (solid.pos.len() / 50_000).max(1);
    let mut off: Vec<f32> = (0..solid.pos.len()).into_par_iter().step_by(some).filter_map(|i| old.look(solid.pos[i], None, |_| true)).map(|a| a.far / long).collect();
    off.par_sort_unstable_by(f32::total_cmp);
    if !off.is_empty() {
        (done.moved, done.moved_most) = (off[off.len() / 2] as f64, off[off.len() - 1] as f64);
    }
    let check = solid::inspect(&solid);
    if check.volume <= 0.0 && solid::inspect(given).volume > 0.0 {
        bail!("Nothing solid would be left. Ask for less smoothing or more faces.");
    }
    (done.after, done.closed) = (solid.tri.len(), check.closed);
    done.seconds = begun.elapsed().as_secs_f64();
    job.log(format!("Cleaned in {:.1} s: {} of {} triangles, {} pieces and {} spikes gone, closed: {}, moved {:.3}% at most", done.seconds, done.after, done.before, done.pieces, done.spikes, done.closed, done.moved_most * 100.0));
    Ok(Cleaned { solid, wrapped, done })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solid::tests::ball;

    /// A bumpy ball with a speck beside it, a needle on it and a hole in it.
    fn rough() -> Scan {
        let mut s = crate::model::tests::scan();
        let mut m = ball(60);
        let mut seed = 1u32;
        let mut dice = || { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; seed as f32 / u32::MAX as f32 - 0.5 };
        m.pos.iter_mut().for_each(|p| { let r = 1.0 + 0.02 * dice(); *p = p.map(|v| v * r); });
        m.pos[2000] = m.pos[2000].map(|v| v * 1.6);
        m.tri.truncate(m.tri.len() - 1);
        let n = m.pos.len() as u32;
        let speck = ball(5);
        m.pos.extend(speck.pos.iter().map(|p| [p[0] * 0.05 + 2.0, p[1] * 0.05, p[2] * 0.05]));
        m.tri.extend(speck.tri.iter().map(|t| t.map(|i| i + n)));
        m.col = m.pos.iter().map(|p| if p[0] > 0.0 { [220, 40, 40] } else { [40, 40, 220] }).collect();
        s.solid = m;
        s.wrapped = None;
        s
    }
    fn off(m: &Mesh) -> f32 {
        let r: Vec<f32> = m.pos.iter().map(|p| (dot(*p, *p).sqrt() - 1.0).abs()).collect();
        r.iter().sum::<f32>() / r.len() as f32
    }

    #[test]
    fn paired_faces_leave_no_gap() {
        // Flattened to a thin sheet, where even layouts break up.
        let mut m = ball(50);
        m.pos.iter_mut().for_each(|p| p[2] *= 0.004);
        for count in [1000, 6000] {
            let n = paired(&m, count).unwrap();
            let c = solid::inspect(&n);
            assert!(c.closed && c.volume > 0.0 && n.tri.len() % 2 == 0, "{c:?}");
            assert!((n.tri.len() / 2).abs_diff(count) < count / 4, "{} for {count}", n.tri.len() / 2);
            // Each two in a row share the line across one four-sided face.
            assert!(n.tri.chunks(2).all(|t| t[0][0] == t[1][0] && t[0][2] == t[1][1]));
        }
    }
    #[test]
    fn a_rough_ball_comes_out_clean() {
        let s = rough();
        let job = Job::new(|_| ());
        for p in PRESETS {
            let how = if p.how.faces == Faces::Quads { Clean { count: 3000, ..p.how } } else if p.id == "light" { Clean { count: 4000, ..p.how } } else { p.how };
            let c = clean(&s, &how, &job).unwrap();
            println!("{}: {:?}, off {:.4} from {:.4}", p.id, c.done, off(&c.solid), off(&s.solid));
            assert!(c.done.closed && c.done.pieces == 1 && c.done.spikes >= 1 && c.done.holes > 0, "{}: {:?}", p.id, c.done);
            assert!(c.done.after < c.done.before, "{}", p.id);
            assert!(off(&c.solid) < off(&s.solid) * 0.8, "{}", p.id);
            if p.how.faces == Faces::Quads {
                assert!(c.done.quads && c.solid.tri.chunks_exact(2).all(|t| t[0][0] == t[1][0] && t[0][2] == t[1][1]));
                assert!((1500..12000).contains(&c.done.after), "{}", c.done.after);
            }
            // Red on one side, blue on the other, in the picture and on the corners.
            let w = c.wrapped.unwrap();
            let bumps = w.bumps.as_ref().unwrap();
            assert_eq!(bumps.dimensions(), w.picture.dimensions());
            let mut right = 0;
            for (p, u) in w.pos.iter().zip(&w.uv) {
                let c = w.picture.get_pixel(((u[0] * w.picture.width() as f32) as u32).min(w.picture.width() - 1), ((u[1] * w.picture.height() as f32) as u32).min(w.picture.height() - 1)).0;
                right += (p[0].abs() < 0.1 || (c[0] > c[2]) == (p[0] > 0.0)) as usize;
            }
            assert!(right * 100 > w.pos.len() * 97, "{}: {right} of {}", p.id, w.pos.len());
        }
        assert!(clean(&s, &Clean { smooth: 11, ..TIDY }, &job).is_err());
    }

    /// A cube keeps its edges while its noisy sides even out.
    #[test]
    fn edges_stay_sharp() {
        let n = 24i32;
        let mut m = Mesh::default();
        let mut have: Map<(i32, i32, i32), u32> = Map::default();
        let mut at = |m: &mut Mesh, k: [i32; 3]| *have.entry((k[0], k[1], k[2])).or_insert_with(|| {
            m.pos.push(k.map(|v| v as f32 / n as f32));
            m.pos.len() as u32 - 1
        });
        for a in 0..3usize {
            for side in [0, n] {
                for i in 0..n {
                    for j in 0..n {
                        let c = |u: i32, v: i32| { let mut k = [0; 3]; k[a] = side; k[(a + 1) % 3] = u; k[(a + 2) % 3] = v; k };
                        let q = [at(&mut m, c(i, j)), at(&mut m, c(i + 1, j)), at(&mut m, c(i + 1, j + 1)), at(&mut m, c(i, j + 1))];
                        let t = [[q[0], q[1], q[2]], [q[0], q[2], q[3]]];
                        m.tri.extend(t.map(|t| if side == 0 { [t[0], t[2], t[1]] } else { t }));
                    }
                }
            }
        }
        let mut seed = 3u32;
        m.pos.iter_mut().flatten().for_each(|v| { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; *v += (seed as f32 / u32::MAX as f32 - 0.5) * 0.012; });
        // How far from the nearest side of the cube.
        let far = |m: &Mesh| m.pos.iter().map(|p| p.iter().map(|v| v.abs().min((v - 1.0).abs())).fold(1.0, f32::min)).sum::<f32>() / m.pos.len() as f32;
        let was = far(&m);
        smooth(&mut m, 4, &Job::new(|_| ())).unwrap();
        let (_, hi) = bounds(&m.pos);
        println!("{was:.4} -> {:.4}, corner {hi:?}", far(&m));
        assert!(far(&m) < was * 0.5 && hi.iter().all(|v| *v > 0.985), "{was} {} {hi:?}", far(&m));
    }
}
