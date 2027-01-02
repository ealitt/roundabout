//! A finished model and the edits on it. Edits are kept apart from the geometry, so each one
//! can be undone and every export starts from the same clean solid.
use crate::clean::Cleaned;
use crate::fuse::Cloud;
use crate::math::*;
use crate::object::Report;
use crate::paint::Wrapped;
use crate::solid::{self, bounds, Check, Mesh};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edits {
    /// Which way is up: a rotation.
    pub turn: M3,
    /// A box to keep, in turned coordinates: lowest and highest corner.
    pub crop: Option<([f32; 3], [f32; 3])>,
    pub mm_per_unit: Option<f64>,
}
impl Default for Edits {
    fn default() -> Self {
        Edits { turn: I3, crop: None, mm_per_unit: None }
    }
}
impl Edits {
    /// A quarter turn about x, y or z (0, 1, 2). The crop box starts over.
    pub fn quarter(&mut self, axis: usize) {
        let q: M3 = match axis {
            0 => [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
            1 => [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
            _ => [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        };
        self.turn = matmul(&q, &self.turn);
        self.crop = None;
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Eye {
    pub name: String,
    pub at: [f32; 3],
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Facts {
    pub quality: String,
    /// Photos or frames given, used after the filter, and placed.
    pub given: usize,
    pub used: usize,
    pub placed: usize,
    pub measured: usize,
    pub points: usize,
    pub triangles: usize,
    pub seconds: f64,
    /// Seconds per step.
    pub spent: Vec<(String, f64)>,
    pub report: Report,
    /// Large parts were never seen, so it is a wall of even thickness.
    pub shell: bool,
    pub closed: bool,
    /// Which processor or graphics card did the work.
    pub device: String,
    /// Why there is no cut-out although one was asked for.
    #[serde(default)]
    pub cut_missed: Option<String>,
    /// Photos look right through parts that others show: the object was probably moved or
    /// turned over between them.
    #[serde(default)]
    pub moved: bool,
    /// The share of the surface that no photo measured.
    #[serde(default)]
    pub guessed: f64,
    /// How the photos found their place, where it was not the usual way.
    #[serde(default)]
    pub placed_by: Option<String>,
}
impl Facts {
    /// Said when a good part of the surface is only a guess. With a cut-out, the outlines shape it.
    pub fn unseen(&self) -> Option<String> {
        (self.guessed > 0.25 && !self.shell && !self.report.cut).then(|| format!("About {} in 10 parts of the surface are filled in, because no photo saw them well. Photos of the missing sides fix it.", (self.guessed * 10.0).round()))
    }
}
/// What to tell someone whose photos show the object in two positions.
pub const MOVED: &str = "The photos show the object in more than one position. If you turned it over partway, build each position on its own.";

pub struct Scan {
    /// Upright, base at z = 0, in the scan's own units.
    pub solid: Mesh,
    /// The same surface with a photo picture around it.
    pub wrapped: Option<Wrapped>,
    /// The same after a clean-up, which then takes its place everywhere.
    pub cleaned: Option<Cleaned>,
    pub eyes: Vec<Eye>,
    pub facts: Facts,
    pub edits: Edits,
    /// What the photos measured, in the frame of `solid`. Older scans don't have it.
    pub points: Option<std::sync::Arc<Cloud>>,
}

/// The model as it leaves the app: turned, cropped and closed, in millimeters when a size is
/// set, standing on z = 0 and centered.
pub struct Finished {
    pub solid: Mesh,
    pub wrapped: Option<Wrapped>,
    /// Flat faces that the crop made; they have no photo.
    pub caps: Mesh,
    /// Each two triangles in a row are one four-sided face.
    pub quads: bool,
    pub check: Check,
    pub millimeters: bool,
    /// What became 0, 0, 0, after the turn, and how much larger it is than the scan.
    pub from: ([f32; 3], f32),
}

impl Scan {
    /// The surface to show and to export: cleaned, if it was.
    pub fn shape(&self) -> (&Mesh, Option<&Wrapped>) {
        self.cleaned.as_ref().map_or((&self.solid, self.wrapped.as_ref()), |c| (&c.solid, c.wrapped.as_ref()))
    }
    /// Where the solid sits after its turn, before size.
    pub fn turned(&self) -> ([f32; 3], [f32; 3]) {
        bounds(&solid::place(&self.shape().0.pos, &self.edits.turn, [0.0; 3], 1.0, [0.0; 3]))
    }
    /// Its longest side, when a size is set.
    pub fn longest_mm(&self) -> Option<f64> {
        let (lo, hi) = self.turned();
        self.edits.mm_per_unit.map(|k| (0..3).map(|a| (hi[a] - lo[a]) as f64).fold(0.0, f64::max) * k)
    }
    /// Sets the size so that the finished model is `mm` long along an axis.
    pub fn set_length(&mut self, axis: usize, mm: f64) -> bool {
        let (lo, hi) = self.edits.crop.unwrap_or_else(|| self.turned());
        let long = (hi[axis] - lo[axis]) as f64;
        let ok = mm.is_finite() && mm > 0.0 && long > 0.0;
        if ok {
            self.edits.mm_per_unit = Some(mm / long);
        }
        ok
    }
    pub fn finished(&self, with_picture: bool) -> Finished {
        let e = &self.edits;
        let turn = |p: &[[f32; 3]]| solid::place(p, &e.turn, [0.0; 3], 1.0, [0.0; 3]);
        let (solid, wrapped) = self.shape();
        let mut m = Mesh { pos: turn(&solid.pos), ..solid.clone() };
        let mut quads = self.cleaned.as_ref().is_some_and(|c| c.done.quads);
        let mut pic = wrapped.filter(|_| with_picture).map(|w| Wrapped { pos: turn(&w.pos), ..w.clone() });
        let mut caps = Mesh::default();
        if let Some((lo, hi)) = e.crop {
            let (flo, fhi) = bounds(&m.pos);
            let mut planes: Vec<([f32; 3], f32)> = vec![];
            for a in 0..3 {
                let slack = (fhi[a] - flo[a]) * 1e-4;
                let n = |s: f32| std::array::from_fn(|k| if k == a { s } else { 0.0 });
                if lo[a] > flo[a] + slack {
                    planes.push((n(1.0), lo[a]));
                }
                if hi[a] < fhi[a] - slack {
                    planes.push((n(-1.0), -hi[a]));
                }
            }
            quads &= planes.is_empty();
            for (n, at) in &planes {
                m = solid::cut_plane(&m, *n, *at, true).0;
                pic = pic.map(|p| clip(&p, *n, *at));
            }
            if pic.is_some() {
                let long = (0..3).map(|a| fhi[a] - flo[a]).fold(0.0, f32::max);
                let on = |t: &[u32; 3]| planes.iter().any(|(n, at)| t.iter().all(|i| { let p = m.pos[*i as usize]; ((0..3).map(|a| p[a] * n[a]).sum::<f32>() - at).abs() < long * 1e-5 }));
                caps = solid::compact(&m, m.tri.iter().filter(|t| on(t)).copied().collect());
            }
        }
        // Onto z = 0, centered, at its size.
        let (lo, hi) = bounds(&m.pos);
        let s = e.mm_per_unit.unwrap_or(1.0) as f32;
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, lo[2]];
        let set = |p: &mut Vec<[f32; 3]>| p.iter_mut().for_each(|q| *q = std::array::from_fn(|a| (q[a] - c[a]) * s));
        set(&mut m.pos);
        set(&mut caps.pos);
        if let Some(p) = &mut pic {
            set(&mut p.pos);
        }
        Finished { check: solid::inspect(&m), solid: m, wrapped: pic, caps, quads, millimeters: e.mm_per_unit.is_some(), from: (c, s) }
    }
    /// Points in the frame of the solid as they stand in the finished model.
    pub fn place_points(&self, all: &Cloud, f: &Finished) -> Cloud {
        let pos = solid::place(&all.pos, &self.edits.turn, [0.0; 3], 1.0, [0.0; 3]);
        // A point on the crop's edge is in; noise around the edges of the whole model is too.
        let (lo, hi) = self.edits.crop.map_or(([f32::MIN; 3], [f32::MAX; 3]), |(lo, hi)| {
            let (a, b) = self.turned();
            let slack = |k: usize| (b[k] - a[k]) * 1e-4;
            (std::array::from_fn(|k| if lo[k] > a[k] + slack(k) { lo[k] } else { f32::MIN }), std::array::from_fn(|k| if hi[k] < b[k] - slack(k) { hi[k] } else { f32::MAX }))
        });
        let inside: Vec<u32> = (0..pos.len() as u32).filter(|i| (0..3).all(|a| { let v = pos[*i as usize][a]; v >= lo[a] && v <= hi[a] })).collect();
        let nrm = solid::place(&all.nrm, &self.edits.turn, [0.0; 3], 1.0, [0.0; 3]);
        let mut out = crate::points::pick(&Cloud { pos, nrm, col: all.col.clone() }, &inside);
        out.pos.iter_mut().for_each(|p| *p = std::array::from_fn(|a| (p[a] - f.from.0[a]) * f.from.1));
        out
    }
}

/// The side of a plane where n · p ≥ at, with its picture.
fn clip(w: &Wrapped, n: [f32; 3], at: f32) -> Wrapped {
    let h: Vec<f32> = w.pos.iter().map(|p| p[0] * n[0] + p[1] * n[1] + p[2] * n[2] - at).collect();
    let mut o = Wrapped { tri: vec![], ..w.clone() };
    for t in &w.tri {
        let inside: Vec<usize> = (0..3).filter(|k| h[t[*k] as usize] >= 0.0).collect();
        if inside.len() == 3 {
            o.tri.push(*t);
            continue;
        }
        if inside.is_empty() {
            continue;
        }
        let mut ring: Vec<u32> = vec![];
        for k in 0..3 {
            let (a, b) = (t[k] as usize, t[(k + 1) % 3] as usize);
            if h[a] >= 0.0 {
                ring.push(a as u32);
            }
            if (h[a] >= 0.0) != (h[b] >= 0.0) {
                let s = h[a] / (h[a] - h[b]);
                let mix = |x: f32, y: f32| x + (y - x) * s;
                let (p, q) = (w.pos[a], w.pos[b]);
                let (u, v) = (w.uv[a], w.uv[b]);
                o.pos.push(std::array::from_fn(|i| mix(p[i], q[i])));
                o.uv.push(std::array::from_fn(|i| mix(u[i], v[i])));
                ring.push(o.pos.len() as u32 - 1);
            }
        }
        for k in 2..ring.len() {
            o.tri.push([ring[0], ring[k - 1], ring[k]]);
        }
    }
    let mut to = vec![u32::MAX; o.pos.len()];
    let (mut pos, mut uv) = (vec![], vec![]);
    for i in o.tri.iter_mut().flatten() {
        let k = *i as usize;
        if to[k] == u32::MAX {
            to[k] = pos.len() as u32;
            pos.push(o.pos[k]);
            uv.push(o.uv[k]);
        }
        *i = to[k];
    }
    Wrapped { pos, uv, ..o }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    /// A ball standing on z = 0, blue, with a small picture.
    pub fn scan() -> Scan {
        let mut m = crate::solid::tests::ball(24);
        m.pos.iter_mut().for_each(|p| p[2] += 1.0);
        m.col = vec![[40, 80, 200]; m.pos.len()];
        let uv = m.pos.iter().map(|p| [(p[0] + 1.0) / 2.0, p[2] / 2.0]).collect();
        let picture = std::sync::Arc::new(image::RgbImage::from_fn(64, 64, |x, y| image::Rgb([x as u8 * 4, y as u8 * 4, 90])));
        let wrapped = Some(Wrapped { pos: m.pos.clone(), uv, tri: m.tri.clone(), picture, bumps: None });
        Scan { solid: m, wrapped, cleaned: None, eyes: vec![], facts: Facts::default(), edits: Edits::default(), points: None }
    }

    #[test]
    fn size_crop_and_turn_leave_it_closed() {
        let mut s = scan();
        s.edits.quarter(0);
        let (lo, mut hi) = s.turned();
        hi[2] = lo[2] + (hi[2] - lo[2]) * 0.5;
        s.edits.crop = Some((lo, hi));
        assert!(s.set_length(2, 30.0));
        let f = s.finished(true);
        assert!(f.check.closed && f.millimeters, "{:?}", f.check);
        assert!((f.check.size[2] - 30.0).abs() < 0.01 && (f.check.size[0] - 60.0).abs() < 0.6, "{:?}", f.check.size);
        // Half a ball of radius 30.
        let half = 2.0 / 3.0 * std::f64::consts::PI * 27000.0;
        assert!((f.check.volume / half - 1.0).abs() < 0.02, "{}", f.check.volume);
        // The picture's surface and the flat cap together have the solid's area.
        let area = |pos: &[[f32; 3]], tri: &[[u32; 3]]| tri.iter().map(|t| { let p = t.map(|i| pos[i as usize].map(|v| v as f64)); norm(&cross(&sub(&p[1], &p[0]), &sub(&p[2], &p[0]))) / 2.0 }).sum::<f64>();
        let w = f.wrapped.unwrap();
        let (all, both) = (area(&f.solid.pos, &f.solid.tri), area(&w.pos, &w.tri) + area(&f.caps.pos, &f.caps.tri));
        assert!((all / both - 1.0).abs() < 1e-3, "{all} {both}");
    }
}
