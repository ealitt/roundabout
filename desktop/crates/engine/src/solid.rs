//! Cutting a mesh flat, closing it, and measuring it.
use rayon::prelude::*;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// A quick hash for whole numbers; the standard one is made to withstand attacks.
#[derive(Default)]
pub struct Quick(u64);
impl Hasher for Quick {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, b: &[u8]) {
        for c in b.chunks(8) {
            let mut v = [0u8; 8];
            v[..c.len()].copy_from_slice(c);
            self.write_u64(u64::from_le_bytes(v));
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 ^= self.0 >> 29;
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64)
    }
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64)
    }
}
pub type Map<K, V> = HashMap<K, V, BuildHasherDefault<Quick>>;
pub type Set<K> = std::collections::HashSet<K, BuildHasherDefault<Quick>>;

type P = [f32; 3];
pub type Tri = [u32; 3];

#[derive(Clone, Default, Debug)]
pub struct Mesh {
    pub pos: Vec<P>,
    pub col: Vec<[u8; 3]>,
    pub tri: Vec<Tri>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Check {
    pub min: P,
    pub max: P,
    pub size: P,
    pub volume: f64,
    pub triangles: usize,
    pub vertices: usize,
    pub open_edges: usize,
    pub closed: bool,
}

pub fn bounds(pos: &[P]) -> (P, P) {
    pos.iter().fold(([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]), |(lo, hi), p| (std::array::from_fn(|a| lo[a].min(p[a])), std::array::from_fn(|a| hi[a].max(p[a]))))
}
fn d(a: P, b: P) -> f64 {
    a[0] as f64 * b[0] as f64 + a[1] as f64 * b[1] as f64 + a[2] as f64 * b[2] as f64
}
fn minus(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: P, b: P) -> P {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn len(a: P) -> f32 {
    d(a, a).sqrt() as f32
}

/// Directed edges that have no partner running the other way, with how many too many.
fn open_edges(tri: &[Tri]) -> Vec<(u32, u32)> {
    let mut e: Vec<(u64, i8)> = Vec::with_capacity(tri.len() * 3);
    for t in tri {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            e.push(((a.min(b) as u64) << 32 | a.max(b) as u64, if a < b { 1 } else { -1 }));
        }
    }
    e.par_sort_unstable();
    let mut out = vec![];
    for g in e.chunk_by(|a, b| a.0 == b.0) {
        let net: i32 = g.iter().map(|x| x.1 as i32).sum();
        let (lo, hi) = ((g[0].0 >> 32) as u32, g[0].0 as u32);
        for _ in 0..net.abs() {
            out.push(if net > 0 { (lo, hi) } else { (hi, lo) });
        }
    }
    out
}

/// Size, volume, and whether the surface is closed.
pub fn inspect(m: &Mesh) -> Check {
    let (min, max) = bounds(&m.pos);
    let six: f64 = m.tri.par_iter().map(|t| { let [a, b, c] = t.map(|i| m.pos[i as usize].map(|v| v as f64)); crate::math::dot(&a, &crate::math::cross(&b, &c)) }).sum();
    let mut open = open_edges(&m.tri);
    open.dedup();
    Check { min, max, size: minus(max, min), volume: six / 6.0, triangles: m.tri.len(), vertices: m.pos.len(), open_edges: open.len(), closed: open.is_empty() && !m.tri.is_empty() }
}

/// Keeps the vertices that triangles use.
pub fn compact(m: &Mesh, tri: Vec<Tri>) -> Mesh {
    let mut map = vec![u32::MAX; m.pos.len()];
    let mut out = Mesh { tri, ..Default::default() };
    for t in &mut out.tri {
        for v in t {
            let i = *v as usize;
            if map[i] == u32::MAX {
                map[i] = out.pos.len() as u32;
                out.pos.push(m.pos[i]);
                if !m.col.is_empty() {
                    out.col.push(m.col[i]);
                }
            }
            *v = map[i];
        }
    }
    out
}

/// Keeps the pieces with at least `share` of the largest piece's triangles.
pub fn drop_crumbs(m: &Mesh, share: f64) -> Mesh {
    keep_large(m, share, |_| 1.0)
}
/// The same by what each piece holds, for closed meshes: a speck of noise can have many
/// triangles and still hold next to nothing.
pub fn drop_specks(m: &Mesh, share: f64) -> Mesh {
    let o = m.pos.first().map_or([0.0; 3], |p| p.map(|v| v as f64));
    let at = |i: u32| std::array::from_fn::<f64, 3, _>(|k| m.pos[i as usize][k] as f64 - o[k]);
    keep_large(m, share, |t| {
        let [a, b, c] = t.map(at);
        a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2]) + a[2] * (b[0] * c[1] - b[1] * c[0])
    })
}
fn keep_large(m: &Mesh, share: f64, worth: impl Fn([u32; 3]) -> f64) -> Mesh {
    let mut parent: Vec<u32> = (0..m.pos.len() as u32).collect();
    fn find(p: &mut [u32], mut i: u32) -> u32 {
        while p[i as usize] != i {
            p[i as usize] = p[p[i as usize] as usize];
            i = p[i as usize];
        }
        i
    }
    for t in &m.tri {
        let a = find(&mut parent, t[0]);
        for v in &t[1..] {
            let b = find(&mut parent, *v);
            parent[b as usize] = a;
        }
    }
    let mut size: Map<u32, f64> = Map::default();
    let root: Vec<u32> = m.tri.iter().map(|t| find(&mut parent, t[0])).collect();
    m.tri.iter().zip(&root).for_each(|(t, r)| *size.entry(*r).or_default() += worth(*t));
    let top = size.values().fold(0.0, |a: f64, b| a.max(*b));
    if top <= 0.0 {
        return m.clone();
    }
    compact(m, m.tri.iter().zip(&root).filter(|(_, r)| size[r] >= top * share).map(|(t, _)| *t).collect())
}

/// Keeps the part of a mesh where n · p ≥ d. With `close`, the cut gets flat faces.
/// → the mesh, and the triangle the new faces start at
pub fn cut_plane(m: &Mesh, n: P, at: f32, close: bool) -> (Mesh, usize) {
    let side: Vec<f64> = m.pos.par_iter().map(|p| d(*p, n) - at as f64).collect();
    if side.iter().all(|s| *s >= 0.0) {
        return (m.clone(), m.tri.len());
    }
    let mut out = Mesh::default();
    let mut map = vec![u32::MAX; m.pos.len()];
    let mut cuts: Map<u64, u32> = Map::default();
    let mut rim: Vec<(u32, u32)> = vec![];
    let colored = !m.col.is_empty();
    let mut keep = |out: &mut Mesh, i: u32| -> u32 {
        if map[i as usize] == u32::MAX {
            map[i as usize] = out.pos.len() as u32;
            out.pos.push(m.pos[i as usize]);
            if colored {
                out.col.push(m.col[i as usize]);
            }
        }
        map[i as usize]
    };
    // One new vertex per cut edge, shared by both of its triangles: the cut stays joined.
    let mut cut = |out: &mut Mesh, a: u32, b: u32| -> u32 {
        let (lo, hi) = (a.min(b), a.max(b));
        *cuts.entry((lo as u64) << 32 | hi as u64).or_insert_with(|| {
            let (l, h) = (lo as usize, hi as usize);
            let t = side[l] / (side[l] - side[h]);
            out.pos.push(std::array::from_fn(|k| (m.pos[l][k] as f64 + t * (m.pos[h][k] as f64 - m.pos[l][k] as f64)) as f32));
            if colored {
                out.col.push(std::array::from_fn(|k| (m.col[l][k] as f64 + t * (m.col[h][k] as f64 - m.col[l][k] as f64)).round() as u8));
            }
            out.pos.len() as u32 - 1
        })
    };
    for t in &m.tri {
        let inside = t.map(|i| side[i as usize] >= 0.0);
        let k = inside.iter().filter(|v| **v).count();
        if k == 0 {
            continue;
        }
        if k == 3 {
            let t = t.map(|i| keep(&mut out, i));
            out.tri.push(t);
            continue;
        }
        // Turned so that the lone corner comes first.
        let lone = inside.iter().position(|v| *v == (k == 1)).unwrap();
        let [a, b, c] = [t[lone], t[(lone + 1) % 3], t[(lone + 2) % 3]];
        let ab = cut(&mut out, a, b);
        let ca = cut(&mut out, c, a);
        if k == 1 {
            let a = keep(&mut out, a);
            out.tri.push([a, ab, ca]);
            rim.push((ca, ab));
        } else {
            let (b, c) = (keep(&mut out, b), keep(&mut out, c));
            out.tri.push([ab, b, c]);
            out.tri.push([ab, c, ca]);
            rim.push((ab, ca));
        }
    }
    let from = out.tri.len();
    if close && !rim.is_empty() {
        let caps = cap(&rim, &out.pos, n);
        out.tri.extend(caps);
    }
    (out, from)
}

/// Joins edges into loops. Each edge is used once.
fn loops(edges: &[(u32, u32)]) -> Vec<Vec<u32>> {
    let mut next: Map<u32, Vec<u32>> = Map::default();
    for (a, b) in edges {
        if a != b {
            next.entry(*a).or_default().push(*b);
        }
    }
    let mut starts: Vec<u32> = next.keys().copied().collect();
    starts.sort_unstable();
    let mut out = vec![];
    for start in starts {
        while let Some(mut cur) = next.get_mut(&start).and_then(Vec::pop) {
            // Walk until a corner comes up again; close that round and go on from there.
            let mut path = vec![start];
            let mut seen: Map<u32, usize> = Map::default();
            seen.insert(start, 0);
            loop {
                if let Some(&k) = seen.get(&cur) {
                    let ring = path.split_off(k);
                    ring.iter().for_each(|v| { seen.remove(v); });
                    if ring.len() >= 3 {
                        out.push(ring);
                    }
                    path.push(cur);
                    seen.insert(cur, path.len() - 1);
                    if path.len() == 1 {
                        break;
                    }
                } else {
                    seen.insert(cur, path.len());
                    path.push(cur);
                }
                match next.get_mut(&cur).and_then(Vec::pop) {
                    Some(n) => cur = n,
                    None => break,
                }
            }
        }
    }
    out
}

fn area2(p: &[[f64; 2]]) -> f64 {
    (0..p.len()).map(|i| { let (a, b) = (p[i], p[(i + 1) % p.len()]); a[0] * b[1] - b[0] * a[1] }).sum()
}
fn inside(q: [f64; 2], p: &[[f64; 2]]) -> bool {
    let mut is = false;
    let mut j = p.len() - 1;
    for i in 0..p.len() {
        if (p[i][1] > q[1]) != (p[j][1] > q[1]) && q[0] < (p[j][0] - p[i][0]) * (q[1] - p[i][1]) / (p[j][1] - p[i][1]) + p[i][0] {
            is = !is;
        }
        j = i;
    }
    is
}

/// Fills the loops of a cut, holes included.
fn cap(rim: &[(u32, u32)], pos: &[P], n: P) -> Vec<Tri> {
    let nn = crate::math::unit(&n.map(|v| v as f64));
    let (e1, e2) = crate::math::basis(&nn);
    let on = |v: u32, e: &[f64; 3]| crate::math::dot(&pos[v as usize].map(|x| x as f64), e);
    let reach = rim.iter().map(|(a, _)| on(*a, &e1).abs().max(on(*a, &e2).abs())).fold(0.0, f64::max);
    // Corners on an exactly straight run would be skipped by the triangulator and leave the
    // mesh open there, so each is moved by a hair. Only here: the real corner stays put.
    let hair = |v: u32, k: u32| (((v.wrapping_add(1).wrapping_mul(k)) % 1000) as f64 / 1000.0 - 0.5) * reach * 1e-6;
    let flat = |v: u32| [on(v, &e1) + hair(v, 2654435761), on(v, &e2) + hair(v, 1597334677)];
    let mut shapes: Vec<(Vec<u32>, Vec<[f64; 2]>, f64)> = loops(rim)
        .into_iter()
        .map(|l| {
            let p: Vec<[f64; 2]> = l.iter().map(|v| flat(*v)).collect();
            let a = area2(&p);
            (l, p, a)
        })
        .filter(|s| s.2 != 0.0)
        .collect();
    shapes.sort_by(|a, b| b.2.abs().total_cmp(&a.2.abs()));
    let mut outer: Vec<(usize, Vec<usize>)> = vec![];
    for i in 0..shapes.len() {
        let depth = (0..i).filter(|j| inside(shapes[i].1[0], &shapes[*j].1)).count();
        if depth % 2 == 0 {
            outer.push((i, vec![]));
        } else if let Some(o) = outer.iter_mut().rev().find(|o| inside(shapes[i].1[0], &shapes[o.0].1)) {
            o.1.push(i);
        }
    }
    let mut out: Vec<Tri> = vec![];
    for (o, holes) in &outer {
        let mut ids: Vec<u32> = shapes[*o].0.clone();
        let mut flat: Vec<f64> = shapes[*o].1.iter().flatten().copied().collect();
        let mut starts = vec![];
        for h in holes {
            starts.push(ids.len());
            ids.extend(&shapes[*h].0);
            flat.extend(shapes[*h].1.iter().flatten());
        }
        let faces = earcutr::earcut(&flat, &starts, 2).unwrap_or_default();
        // The cap's faces must run along the loop the way the loop does.
        let ring = &shapes[*o].0;
        let along: Set<(u32, u32)> = (0..ring.len()).map(|i| (ring[i], ring[(i + 1) % ring.len()])).collect();
        let mut agree = 0i64;
        for f in faces.chunks_exact(3) {
            for k in 0..3 {
                let (a, b) = (ids[f[k]], ids[f[(k + 1) % 3]]);
                agree += along.contains(&(a, b)) as i64 - along.contains(&(b, a)) as i64;
            }
        }
        out.extend(faces.chunks_exact(3).map(|f| if agree >= 0 { [ids[f[0]], ids[f[1]], ids[f[2]]] } else { [ids[f[0]], ids[f[2]], ids[f[1]]] }));
    }
    // The triangulator can skip slivers where an earlier cut meets this one. Whatever edge
    // it left open is closed with thin triangles in the same plane.
    let mut need: Map<(u32, u32), i32> = Map::default();
    let mut put = |a: u32, b: u32| {
        let back = need.entry((b, a)).or_default();
        if *back > 0 { *back -= 1 } else { *need.entry((a, b)).or_default() += 1 }
    };
    rim.iter().filter(|e| e.0 != e.1).for_each(|(a, b)| put(*a, *b));
    out.iter().for_each(|t| (0..3).for_each(|k| put(t[(k + 1) % 3], t[k])));
    let mut left: Vec<(u32, u32)> = need.into_iter().flat_map(|(e, n)| std::iter::repeat_n(e, n.max(0) as usize)).collect();
    left.sort_unstable();
    for l in loops(&left) {
        out.extend((1..l.len() - 1).map(|i| [l[0], l[i], l[i + 1]]));
    }
    out
}

/// How many open rims there are.
pub fn holes(m: &Mesh) -> usize {
    loops(&open_edges(&m.tri)).len()
}

/// Closes holes: each open rim up to `widest` around gets faces across it. A longer one does
/// too when it lies within `flat` of a plane, like a cut.
pub fn close_holes(m: &Mesh, widest: f32, flat: f32) -> Mesh {
    // The faces that close a rim run along it the other way.
    let back: Vec<(u32, u32)> = open_edges(&m.tri).into_iter().map(|(a, b)| (b, a)).collect();
    let mut out = m.clone();
    for ring in loops(&back) {
        let at = |i: usize| m.pos[ring[i % ring.len()] as usize];
        if ring.len() == 3 {
            out.tri.push([ring[0], ring[1], ring[2]]);
            continue;
        }
        // Newell's normal: the plane that fits the rim best.
        let mut w = [0f64; 3];
        let mut around = 0.0;
        for i in 0..ring.len() {
            let (p, q) = (at(i), at(i + 1));
            around += len(minus(p, q));
            for a in 0..3 {
                w[a] += (p[(a + 1) % 3] - q[(a + 1) % 3]) as f64 * (p[(a + 2) % 3] + q[(a + 2) % 3]) as f64;
            }
        }
        let w = crate::math::unit(&w);
        if around > widest {
            let high: Vec<f64> = (0..ring.len()).map(|i| crate::math::dot(&at(i).map(|v| v as f64), &w)).collect();
            let mean = high.iter().sum::<f64>() / high.len() as f64;
            if (high.iter().map(|h| (h - mean).powi(2)).sum::<f64>() / high.len() as f64).sqrt() > flat as f64 {
                continue;
            }
        }
        let (u, v) = crate::math::basis(&w);
        let drawn: Vec<f64> = (0..ring.len()).flat_map(|i| { let p = at(i).map(|v| v as f64); [crate::math::dot(&p, &u), crate::math::dot(&p, &v)] }).collect();
        let faces = earcutr::earcut(&drawn, &[], 2).unwrap_or_default();
        if faces.len() == (ring.len() - 2) * 3 {
            let pts: Vec<[f64; 2]> = drawn.chunks_exact(2).map(|p| [p[0], p[1]]).collect();
            let same = |f: &[usize]| area2(&[pts[f[0]], pts[f[1]], pts[f[2]]]) * area2(&pts) >= 0.0;
            out.tri.extend(faces.chunks_exact(3).map(|f| if same(f) { [ring[f[0]], ring[f[1]], ring[f[2]]] } else { [ring[f[0]], ring[f[2]], ring[f[1]]] }));
        } else {
            // A rim that crosses itself when flattened: faces from its first corner close it.
            out.tri.extend((1..ring.len() - 1).map(|i| [ring[0], ring[i], ring[i + 1]]));
        }
    }
    out
}

/// Directions of the corners, each the sum of its faces'.
pub fn normals(m: &Mesh) -> Vec<P> {
    let mut n = vec![[0f32; 3]; m.pos.len()];
    for t in &m.tri {
        let [a, b, c] = t.map(|i| m.pos[i as usize]);
        let f = cross(minus(b, a), minus(c, a));
        for v in t {
            let o = &mut n[*v as usize];
            (0..3).for_each(|k| o[k] += f[k]);
        }
    }
    n.par_iter_mut().for_each(|v| {
        let l = len(*v).max(1e-30);
        *v = v.map(|x| x / l);
    });
    n
}

/// An open surface as a solid: a second one `thick` behind it, joined along the rims. For
/// things seen from one side only.
pub fn thicken(m: &Mesh, thick: f32) -> Mesh {
    let n = m.pos.len() as u32;
    let mut nrm = normals(m);
    // Evened out, so the back stays smooth where the front is rough.
    for _ in 0..6 {
        let mut next = nrm.clone();
        for t in &m.tri {
            for k in 0..3 {
                let (a, b) = (t[k] as usize, t[(k + 1) % 3] as usize);
                (0..3).for_each(|c| next[a][c] += nrm[b][c]);
                (0..3).for_each(|c| next[b][c] += nrm[a][c]);
            }
        }
        nrm = next.into_iter().map(|v| { let l = len(v).max(1e-30); v.map(|x| x / l) }).collect();
    }
    let mut out = m.clone();
    out.pos.extend(m.pos.iter().zip(&nrm).map(|(p, d)| [p[0] - d[0] * thick, p[1] - d[1] * thick, p[2] - d[2] * thick]));
    out.col.extend_from_within(..);
    out.tri.extend(m.tri.iter().map(|t| [t[0] + n, t[2] + n, t[1] + n]));
    for (a, b) in open_edges(&m.tri) {
        out.tri.push([b, a, a + n]);
        out.tri.push([b, a + n, b + n]);
    }
    out
}

/// Moves the corners: scale · R · (p − center) + shift.
pub fn place(pos: &[P], r: &crate::math::M3, center: [f64; 3], scale: f64, shift: [f64; 3]) -> Vec<P> {
    pos.par_iter()
        .map(|p| {
            let q = crate::math::mul(r, &crate::math::sub(&p.map(|v| v as f64), &center));
            std::array::from_fn(|a| (q[a] * scale + shift[a]) as f32)
        })
        .collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn ball(n: u32) -> Mesh {
        let mut m = Mesh::default();
        for i in 0..=n {
            for j in 0..2 * n {
                let (a, b) = (std::f32::consts::PI * i as f32 / n as f32, std::f32::consts::PI * j as f32 / n as f32);
                m.pos.push([a.sin() * b.cos(), a.sin() * b.sin(), a.cos()]);
                m.col.push([200, 100, 50]);
            }
        }
        let at = |i: u32, j: u32| if i == 0 { 0 } else if i == n { n * 2 * n } else { i * 2 * n + j % (2 * n) };
        for i in 0..n {
            for j in 0..2 * n {
                let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                if b != c { m.tri.push([a, b, c]) }
                if a != d { m.tri.push([a, c, d]) }
            }
        }
        compact(&m.clone(), m.tri)
    }

    #[test]
    fn a_ball_cut_flat_stays_closed() {
        let b = ball(24);
        let whole = inspect(&b);
        assert!(whole.closed && (whole.volume - 4.15).abs() < 0.06, "{whole:?}");
        for (n, at) in [([0.0, 0.0, 1.0], 0.0), ([0.0, 0.0, 1.0], 0.33), ([1.0, 0.0, 0.0], -0.2), ([0.6, 0.0, 0.8], 0.1)] {
            let (m, from) = cut_plane(&b, n, at, true);
            let c = inspect(&m);
            assert!(c.closed && from < m.tri.len(), "{n:?} {at}: {} open", c.open_edges);
            assert!(c.volume > 0.0 && c.volume < whole.volume);
        }
        let (half, _) = cut_plane(&b, [0.0, 0.0, 1.0], 0.0, false);
        assert!(!inspect(&half).closed);
        let c = inspect(&close_holes(&half, f32::INFINITY, 0.0));
        assert!(c.closed && (c.volume - whole.volume / 2.0).abs() < 0.02, "{c:?}");
        let t = inspect(&thicken(&half, 0.1));
        assert!(t.closed && t.volume > 0.4 && t.volume < 0.8, "{t:?}");
    }

    #[test]
    fn two_cuts_across_a_ring_leave_no_gap() {
        // A thick shell: the cut has a hole in it.
        let mut m = ball(20);
        let inner = ball(20);
        let n = m.pos.len() as u32;
        m.pos.extend(inner.pos.iter().map(|p| p.map(|v| v * 0.6)));
        m.col.extend(inner.col);
        m.tri.extend(inner.tri.iter().map(|t| [t[0] + n, t[2] + n, t[1] + n]));
        let (a, _) = cut_plane(&m, [0.0, 0.0, 1.0], 0.1, true);
        let ca = inspect(&a);
        assert!(ca.closed && ca.volume < 1.7, "{ca:?}");
        let (b, _) = cut_plane(&a, [0.0, 1.0, 0.0], 0.05, true);
        assert!(inspect(&b).closed);
    }

    #[test]
    fn crumbs_go() {
        let mut m = ball(16);
        let n = m.pos.len() as u32;
        m.pos.extend([[5.0, 0.0, 0.0], [5.0, 1.0, 0.0], [5.0, 0.0, 1.0]]);
        m.col.extend([[0; 3]; 3]);
        m.tri.push([n, n + 1, n + 2]);
        assert_eq!(drop_crumbs(&m, 0.03).pos.len(), n as usize);
    }
}
