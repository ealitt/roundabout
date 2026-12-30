//! A smooth closed surface through points with directions: screened Poisson reconstruction
//! (Kazhdan and Hoppe 2013), written for many cores. The space is cut into bricks of 8×8×8
//! cells. Coarse levels cover all of it. Finer ones only hold the bricks near the points or
//! near the surface so far, and take everything else from the level above, so the work grows
//! with the surface and not with the volume. Because every brick the surface passes through
//! is refined to the last level, it can be cut out in one piece, without cracks.
use crate::job::Job;
use crate::solid::{Map, Mesh};
use anyhow::Result;
use rayon::prelude::*;

const B: usize = 8;
const N: usize = B * B * B;
const NONE: u32 = u32::MAX;
/// All bricks up to 2^DENSE cells across.
const DENSE: u32 = 6;
const FIRST: u32 = 3;
/// Direction (3), weight, and weight times the value wanted there.
type Cell = [f32; 5];

/// Lets several cores write one array where the caller keeps their parts apart.
struct Share<T>(*mut T);
unsafe impl<T: Send> Sync for Share<T> {}
impl<T> Share<T> {
    fn new(v: &mut [T]) -> Self {
        Share(v.as_mut_ptr())
    }
    /// SAFETY: `i` is in bounds, and nobody else reads or writes it now.
    #[inline(always)]
    #[allow(clippy::mut_from_ref)]
    unsafe fn at(&self, i: usize) -> &mut T {
        unsafe { &mut *self.0.add(i) }
    }
}

struct Level {
    depth: u32,
    bricks: Vec<[i32; 3]>,
    /// The bricks around each one, itself in the middle.
    near: Vec<[u32; 27]>,
    /// The first ones are solved; the rest is a rim that keeps what the level above says.
    active: usize,
    at: Map<u64, u32>,
    val: Vec<f32>,
    carry: Vec<Cell>,
}
fn key(b: [i32; 3]) -> u64 {
    (b[0] as u64) << 40 | (b[1] as u64) << 20 | b[2] as u64
}
#[inline(always)]
fn way(d: [i32; 3]) -> usize {
    ((d[2] + 1) * 9 + (d[1] + 1) * 3 + d[0] + 1) as usize
}
#[inline(always)]
fn cell(x: usize, y: usize, z: usize) -> usize {
    (z * B + y) * B + x
}

impl Level {
    /// `list`: the bricks to solve.
    fn new(depth: u32, list: Vec<[i32; 3]>) -> Level {
        let across = 1i32 << (depth - 3);
        let mut at: Map<u64, u32> = Map::default();
        list.iter().enumerate().for_each(|(i, b)| { at.insert(key(*b), i as u32); });
        let active = list.len();
        let mut bricks = list;
        if depth > DENSE {
            for i in 0..active {
                for k in 0..27i32 {
                    let b = [bricks[i][0] + k % 3 - 1, bricks[i][1] + k / 3 % 3 - 1, bricks[i][2] + k / 9 - 1];
                    if b.iter().all(|v| *v >= 0 && *v < across) {
                        at.entry(key(b)).or_insert_with(|| {
                            bricks.push(b);
                            bricks.len() as u32 - 1
                        });
                    }
                }
            }
        }
        let near = bricks
            .par_iter()
            .map(|b| {
                std::array::from_fn(|k| {
                    let k = k as i32;
                    let c = [b[0] + k % 3 - 1, b[1] + k / 3 % 3 - 1, b[2] + k / 9 - 1];
                    if c.iter().any(|v| *v < 0 || *v >= across) { NONE } else { at.get(&key(c)).copied().unwrap_or(NONE) }
                })
            })
            .collect();
        Level { depth, near, active, at, val: vec![0.5; bricks.len() * N], carry: vec![], bricks }
    }
    /// Where cell x, y, z of brick `b` lies, each from -8 to 15.
    #[inline(always)]
    fn spot(&self, b: usize, x: i32, y: i32, z: i32) -> Option<usize> {
        let n = self.near[b][way([x >> 3, y >> 3, z >> 3])];
        (n != NONE).then(|| n as usize * N + cell((x & 7) as usize, (y & 7) as usize, (z & 7) as usize))
    }
}

struct Points {
    /// 0..1 in the cube.
    pos: Vec<[f32; 3]>,
    nrm: Vec<[f32; 3]>,
    /// The brick of the last level it lies in, with x, y and z woven together: sorted by it,
    /// the points of any brick of any level lie side by side.
    code: Vec<u64>,
    /// How much surface it stands for, and the finest level where its like are close enough.
    area: Vec<f32>,
    own: Vec<u32>,
}
fn weave(v: [u32; 3]) -> u64 {
    let s = |v: u32| {
        let mut x = v as u64 & 0x1f_ffff;
        x = (x | x << 32) & 0x1f00000000ffff;
        x = (x | x << 16) & 0x1f0000ff0000ff;
        x = (x | x << 8) & 0x100f00f00f00f00f;
        x = (x | x << 4) & 0x10c30c30c30c30c3;
        (x | x << 2) & 0x1249249249249249
    };
    s(v[0]) | s(v[1]) << 1 | s(v[2]) << 2
}
impl Points {
    /// Runs of points by brick of a level.
    fn groups(&self, last: u32, depth: u32) -> Vec<([i32; 3], std::ops::Range<usize>)> {
        let shift = 3 * (last - depth);
        let mut from = 0;
        self.code
            .chunk_by(|a, b| a >> shift == b >> shift)
            .map(|g| {
                let r = from..from + g.len();
                from = r.end;
                let s = (1u32 << depth) as f32;
                (self.pos[r.start].map(|v| (v * s) as i32 / B as i32), r)
            })
            .collect()
    }
}
/// A soft bump over three cells: the shares of the cell before, the own one, and the next.
#[inline(always)]
fn bump(f: f32) -> [f32; 3] {
    [0.5 * (0.5 - f) * (0.5 - f), 0.75 - f * f, 0.5 * (0.5 + f) * (0.5 + f)]
}

/// Spreads something of every point over the 27 cells around it. Bricks two apart never
/// touch the same cell, so eight rounds do it without locks.
fn spread<T: Send>(level: &Level, groups: &[(u32, std::ops::Range<usize>)], pts: &Points, into: &mut [T], add: impl Fn(&mut T, usize, f32, [f32; 3]) + Sync) {
    let s = (1u32 << level.depth) as f32;
    let share = Share::new(into);
    for round in 0..8 {
        groups.par_iter().for_each(|(b, r)| {
            let b = *b as usize;
            let c = level.bricks[b];
            if (c[0] & 1) + (c[1] & 1) * 2 + (c[2] & 1) * 4 != round {
                return;
            }
            for i in r.clone() {
                let g = pts.pos[i].map(|v| v * s);
                let n = g.map(|v| v as i32);
                let w: [[f32; 3]; 3] = std::array::from_fn(|a| bump(g[a] - n[a] as f32 - 0.5));
                let l: [i32; 3] = std::array::from_fn(|a| n[a] - c[a] * B as i32);
                for k in 0..27usize {
                    let (x, y, z) = (k % 3, k / 3 % 3, k / 9);
                    let d = [x as i32 - 1, y as i32 - 1, z as i32 - 1];
                    if let Some(at) = level.spot(b, l[0] + d[0], l[1] + d[1], l[2] + d[2]) {
                        // From the point to the middle of the cell, in cells.
                        let off = std::array::from_fn(|a| (n[a] + d[a]) as f32 + 0.5 - g[a]);
                        // SAFETY: see above.
                        add(unsafe { share.at(at) }, i, w[0][x] * w[1][y] * w[2][z], off);
                    }
                }
            }
        });
    }
}

/// Reads a block of the level above around one brick and blends it to this brick's cells.
fn blend<T: Copy + Default, const C: usize>(up: &Level, b: [i32; 3], get: impl Fn(usize) -> [f32; C], out: impl Fn([f32; C]) -> T, to: &mut [T]) {
    let half = b.map(|v| v >> 1);
    let Some(&home) = up.at.get(&key(half)) else { return };
    let o = [(b[0] & 1) * 4, (b[1] & 1) * 4, (b[2] & 1) * 4];
    let mut patch = [[0f32; C]; 216];
    for z in 0..6i32 {
        for y in 0..6i32 {
            for x in 0..6i32 {
                let q = [o[0] + x - 1, o[1] + y - 1, o[2] + z - 1];
                // Past the known part, the nearest cell inside this brick speaks.
                let at = up.spot(home as usize, q[0], q[1], q[2]).or_else(|| up.spot(home as usize, q[0].clamp(0, 7), q[1].clamp(0, 7), q[2].clamp(0, 7))).unwrap();
                patch[((z * 6 + y) * 6 + x) as usize] = get(at);
            }
        }
    }
    for z in 0..B {
        for y in 0..B {
            for x in 0..B {
                // A fine cell's middle lies a quarter of a coarse cell off that cell's middle.
                let (i, j, k) = (x.div_ceil(2), y.div_ceil(2), z.div_ceil(2));
                let (u, v, w) = (if x % 2 == 0 { 0.75 } else { 0.25 }, if y % 2 == 0 { 0.75 } else { 0.25 }, if z % 2 == 0 { 0.75 } else { 0.25 });
                let p = |a: usize, b: usize, c: usize| &patch[(c * 6 + b) * 6 + a];
                let mut s = [0f32; C];
                for (dz, wz) in [(0, 1.0 - w), (1, w)] {
                    for (dy, wy) in [(0, 1.0 - v), (1, v)] {
                        for (dx, wx) in [(0, 1.0 - u), (1, u)] {
                            let q = p(i + dx, j + dy, k + dz);
                            let f = wx * wy * wz;
                            for c in 0..C {
                                s[c] += q[c] * f;
                            }
                        }
                    }
                }
                to[cell(x, y, z)] = out(s);
            }
        }
    }
}

/// Sweeps over all bricks to be solved until the values settle: checkerboard bricks, and
/// inside each a few checkerboard rounds, each step going a little too far on purpose.
fn relax(l: &mut Level, rhs: &[f32], inv: &[f32], sweeps: usize) {
    const P: usize = B + 2;
    const OVER: f32 = 1.45;
    let share = Share::new(&mut l.val);
    let (bricks, near) = (&l.bricks, &l.near);
    for _ in 0..sweeps {
        for side in 0..2 {
            (0..l.active).into_par_iter().with_min_len(8).for_each(|b| {
                let c = bricks[b];
                if (c[0] + c[1] + c[2]) & 1 != side {
                    return;
                }
                // Outside the cube there is only outside.
                let mut p = [0.5f32; P * P * P];
                let at = |x: usize, y: usize, z: usize| (z * P + y) * P + x;
                // SAFETY: bricks that share a face are never at work together, and each
                // writes only its own cells.
                let read = |n: u32, i: usize| unsafe { *share.at(n as usize * N + i) };
                for z in 0..B {
                    for y in 0..B {
                        for x in 0..B {
                            p[at(x + 1, y + 1, z + 1)] = read(b as u32, cell(x, y, z));
                        }
                    }
                }
                let n = &near[b];
                for v in 0..B {
                    for u in 0..B {
                        for (d, to, from) in [
                            ([-1, 0, 0], at(0, u + 1, v + 1), cell(7, u, v)),
                            ([1, 0, 0], at(9, u + 1, v + 1), cell(0, u, v)),
                            ([0, -1, 0], at(u + 1, 0, v + 1), cell(u, 7, v)),
                            ([0, 1, 0], at(u + 1, 9, v + 1), cell(u, 0, v)),
                            ([0, 0, -1], at(u + 1, v + 1, 0), cell(u, v, 7)),
                            ([0, 0, 1], at(u + 1, v + 1, 9), cell(u, v, 0)),
                        ] {
                            let k = n[way(d)];
                            if k != NONE {
                                p[to] = read(k, from);
                            }
                        }
                    }
                }
                let (r, q) = (&rhs[b * N..(b + 1) * N], &inv[b * N..(b + 1) * N]);
                for color in [0, 1, 0, 1, 0, 1] {
                    for z in 0..B {
                        for y in 0..B {
                            let mut x = (y + z + color) & 1;
                            while x < B {
                                let i = at(x + 1, y + 1, z + 1);
                                let k = cell(x, y, z);
                                let s = p[i - 1] + p[i + 1] + p[i - P] + p[i + P] + p[i - P * P] + p[i + P * P];
                                p[i] += OVER * ((s + r[k]) * q[k] - p[i]);
                                x += 2;
                            }
                        }
                    }
                }
                for z in 0..B {
                    for y in 0..B {
                        for x in 0..B {
                            // SAFETY: as above.
                            unsafe { *share.at(b * N + cell(x, y, z)) = p[at(x + 1, y + 1, z + 1)] };
                        }
                    }
                }
            });
        }
    }
}

/// `depth`: the longest side of the points comes to about 2^depth cells. `follow`: how hard
/// the surface is held to the points; 0 lets it be smooth.
pub fn surface(pos: &[[f32; 3]], nrm: &[[f32; 3]], depth: u32, follow: f32, job: &Job) -> Result<Mesh> {
    let depth = depth.clamp(4, 12);
    if pos.len() < 20 {
        return Ok(Mesh::default());
    }
    // A cube a little larger than the points.
    let (lo, hi) = crate::solid::bounds(pos);
    let size = (0..3).map(|a| hi[a] - lo[a]).fold(1e-20, f32::max) * 1.15;
    let low: [f32; 3] = std::array::from_fn(|a| (lo[a] + hi[a] - size) / 2.0);
    let last = depth.max(FIRST + 1);
    let code = |p: &[f32; 3]| weave(p.map(|v| (v * (1u32 << last) as f32) as u32 / B as u32));
    let mut order: Vec<(u64, u32)> = pos.par_iter().enumerate().map(|(i, p)| (code(&std::array::from_fn(|a| (p[a] - low[a]) / size)), i as u32)).collect();
    order.par_sort_unstable();
    let mut pts = Points {
        pos: order.par_iter().map(|o| std::array::from_fn(|a| (pos[o.1 as usize][a] - low[a]) / size)).collect(),
        nrm: order.par_iter().map(|o| nrm[o.1 as usize]).collect(),
        code: order.par_iter().map(|o| o.0).collect(),
        area: vec![],
        own: vec![],
    };
    drop(order);
    let all = |d: u32| {
        let n = 1i32 << (d - 3);
        (0..n * n * n).map(|i| [i % n, i / n % n, i / n / n]).collect::<Vec<_>>()
    };
    let place = |l: &Level, groups: Vec<([i32; 3], std::ops::Range<usize>)>| -> Vec<(u32, std::ops::Range<usize>)> { groups.into_iter().filter_map(|(b, r)| Some((*l.at.get(&key(b))?, r))).collect() };

    // How crowded the points are, on a grid two steps coarser than the last.
    {
        let d = last.saturating_sub(2).clamp(FIRST, 9);
        let mut groups = pts.groups(last, d);
        let l = Level::new(d.max(DENSE + 1).min(d), if d <= DENSE { all(d) } else { groups.iter().map(|g| g.0).collect() });
        let g = place(&l, std::mem::take(&mut groups));
        let mut count = vec![0f32; l.bricks.len() * N];
        spread(&l, &g, &pts, &mut count, |c, _, w, _| *c += w);
        let s = (1u32 << d) as f32;
        let mut n = vec![0f32; pts.pos.len()];
        let share = Share::new(&mut n);
        g.par_iter().for_each(|(b, r)| {
            for i in r.clone() {
                let q = pts.pos[i].map(|v| v * s);
                let m = q.map(|v| v as i32);
                let w: [[f32; 3]; 3] = std::array::from_fn(|a| bump(q[a] - m[a] as f32 - 0.5));
                let c = l.bricks[*b as usize];
                let mut sum = 0.0;
                for k in 0..27usize {
                    let (x, y, z) = (k % 3, k / 3 % 3, k / 9);
                    if let Some(at) = l.spot(*b as usize, m[0] - c[0] * 8 + x as i32 - 1, m[1] - c[1] * 8 + y as i32 - 1, m[2] - c[2] * 8 + z as i32 - 1) {
                        sum += count[at] * w[0][x] * w[1][y] * w[2][z];
                    }
                }
                // SAFETY: every point is in one group.
                unsafe { *share.at(i) = sum };
            }
        });
        // A flat sheet with one point per cell reads 0.55 there: the bump, twice, across it.
        const FLAT: f32 = 0.55;
        pts.area = n.iter().map(|v| FLAT / v.max(1e-6) / (s * s)).collect();
        pts.own = n.iter().map(|v| (d as f32 + ((v / FLAT) / 1.5).max(1e-6).log2() / 2.0).floor().clamp(FIRST as f32 + 1.0, last as f32) as u32).collect();
    }

    let mut up: Option<Level> = None;
    for d in FIRST..=last {
        job.check()?;
        let groups = pts.groups(last, d);
        let list = match &up {
            Some(u) if d > DENSE => {
                // Bricks with points, and those the surface passes through or comes near to.
                let mut have: Map<u64, ()> = Map::default();
                let mut list: Vec<[i32; 3]> = vec![];
                let mut add = |b: [i32; 3]| {
                    if have.insert(key(b), ()).is_none() {
                        list.push(b);
                    }
                };
                groups.iter().for_each(|g| add(g.0));
                let more: Vec<[i32; 3]> = (0..u.active)
                    .into_par_iter()
                    .flat_map_iter(|b| {
                        let c = u.bricks[b];
                        (0..8i32).filter_map(move |o| {
                            let o = [o & 1, o >> 1 & 1, o >> 2];
                            let (mut plus, mut minus) = (false, false);
                            for k in 0..216i32 {
                                let v = u.spot(b, o[0] * 4 + k % 6 - 1, o[1] * 4 + k / 6 % 6 - 1, o[2] * 4 + k / 36 - 1).map_or(0.5, |i| u.val[i]);
                                if v > 0.0 { plus = true } else { minus = true }
                            }
                            (plus && minus).then(|| std::array::from_fn(|a| c[a] * 2 + o[a]))
                        })
                    })
                    .collect();
                more.into_iter().for_each(add);
                list
            }
            _ => all(d),
        };
        let mut l = Level::new(d, list);
        // What the level above knows: its values, and the points too far apart for this one.
        let mut field: Vec<Cell> = vec![[0.0; 5]; l.bricks.len() * N];
        if let Some(u) = &up {
            l.val.par_chunks_mut(N).zip(field.par_chunks_mut(N)).zip(&l.bricks).for_each(|((v, f), b)| {
                blend(u, *b, |i| [u.val[i]], |x: [f32; 1]| x[0], v);
                if !u.carry.is_empty() {
                    // Twice as many cells across: half as much for each.
                    blend(u, *b, |i| u.carry[i], |x: Cell| x.map(|v| v * 0.5), f);
                }
            });
        }
        let g = place(&l, groups);
        let s = (1u32 << d) as f32;
        let add = |keep: &(dyn Fn(u32) -> bool + Sync), field: &mut Vec<Cell>| {
            spread(&l, &g, &pts, field, |c, i, w, off| {
                if !keep(pts.own[i]) {
                    return;
                }
                let n = pts.nrm[i];
                let a = pts.area[i] * s * s * w;
                (0..3).for_each(|k| c[k] += n[k] * a);
                c[3] += a;
                // The bump rises by 3/4 per cell where the surface is.
                c[4] += a * ((off[0] * n[0] + off[1] * n[1] + off[2] * n[2]) * 0.75).clamp(-0.5, 0.5);
            })
        };
        if d < last {
            let mut own = field.clone();
            add(&|o| o == d, &mut own);
            add(&|o| o >= d, &mut field);
            l.carry = own;
        } else {
            add(&|o| o >= d, &mut field);
        }
        // Everything in units of one cell: six neighbors less the middle = how the direction
        // field spreads apart, and a pull to the wanted value.
        let (mut rhs, mut inv) = (vec![0f32; l.active * N], vec![0f32; l.active * N]);
        rhs.par_chunks_mut(N).zip(inv.par_chunks_mut(N)).enumerate().for_each(|(b, (r, q))| {
            for (i, (r, q)) in r.iter_mut().zip(q.iter_mut()).enumerate() {
                let (x, y, z) = ((i % B) as i32, (i / B % B) as i32, (i / B / B) as i32);
                let f = |x: i32, y: i32, z: i32, a: usize| l.spot(b, x, y, z).map_or(0.0, |k| field[k][a]);
                let apart = (f(x + 1, y, z, 0) - f(x - 1, y, z, 0) + f(x, y + 1, z, 1) - f(x, y - 1, z, 1) + f(x, y, z + 1, 2) - f(x, y, z - 1, 2)) * 0.5;
                let own = &field[b * N + i];
                *r = follow * own[4] - apart;
                *q = 1.0 / (6.0 + follow * own[3]);
            }
        });
        drop(field);
        relax(&mut l, &rhs, &inv, if d <= 4 { 60 } else if d <= DENSE { 40 } else { 14 });
        up = Some(l);
    }
    let l = up.unwrap();
    job.check()?;

    // The value at the points is the surface's.
    let s = (1u32 << last) as f32;
    let (sum, n) = pts
        .pos
        .par_iter()
        .zip(&pts.area)
        .step_by((pts.pos.len() / 200_000).max(1))
        .filter_map(|(p, a)| {
            let g = p.map(|v| v * s - 0.5);
            let m = g.map(|v| v.floor() as i32);
            let b = *l.at.get(&key(m.map(|v| v >> 3)))? as usize;
            let mut v = 0.0;
            for k in 0..8i32 {
                let o = [k & 1, k >> 1 & 1, k >> 2];
                let w: f32 = (0..3).map(|a| { let f = g[a] - m[a] as f32; if o[a] == 1 { f } else { 1.0 - f } }).product();
                v += w * l.val[l.spot(b, (m[0] & 7) + o[0], (m[1] & 7) + o[1], (m[2] & 7) + o[2])?];
            }
            Some((v as f64 * *a as f64, *a as f64))
        })
        .reduce(|| (0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
    let iso = if n > 0.0 { (sum / n) as f32 } else { 0.0 };
    Ok(cubes(&l, iso, |p| std::array::from_fn(|a| low[a] + p[a] / s * size)))
}

/// Cuts out the surface where the values cross `iso`.
fn cubes(l: &Level, iso: f32, out: impl Fn([f32; 3]) -> [f32; 3] + Sync) -> Mesh {
    const NOT: u16 = u16::MAX;
    // One corner per crossed edge, owned by the brick of the edge's lower end.
    let mut made: Vec<(Vec<[f32; 3]>, Vec<u16>)> = (0..l.bricks.len())
        .into_par_iter()
        .map(|b| {
            let mut pos = vec![];
            let mut ids = vec![];
            let own = &l.val[b * N..(b + 1) * N];
            for (i, &v) in own.iter().enumerate() {
                let c = [(i % B) as i32, (i / B % B) as i32, (i / B / B) as i32];
                for a in 0..3 {
                    let mut e = c;
                    e[a] += 1;
                    let Some(w) = l.spot(b, e[0], e[1], e[2]).map(|k| l.val[k]) else { continue };
                    if (v > iso) != (w > iso) {
                        if ids.is_empty() {
                            ids = vec![NOT; N * 3];
                        }
                        ids[i * 3 + a] = pos.len() as u16;
                        // Kept off the very ends, so that no triangle folds to nothing.
                        let t = ((iso - v) / (w - v)).clamp(0.005, 0.995);
                        pos.push(out(std::array::from_fn(|k| (l.bricks[b][k] * B as i32 + c[k]) as f32 + 0.5 + if k == a { t } else { 0.0 })));
                    }
                }
            }
            (pos, ids)
        })
        .collect();
    let mut first = vec![0u32; made.len()];
    let mut sum = 0;
    for (f, m) in first.iter_mut().zip(&made) {
        *f = sum;
        sum += m.0.len() as u32;
    }
    // Each edge of a cube: where it starts, and which way it runs.
    let edges: [([i32; 3], usize); 12] = std::array::from_fn(|e| {
        let [a, b] = cubes::EDGE_VERTICES[e].map(|v| cubes::INDEX_TO_VERTEX[v as usize].map(|x| x as i32));
        let lo = std::array::from_fn(|k| a[k].min(b[k]));
        (lo, (0..3).find(|k| a[*k] != b[*k]).unwrap())
    });
    let tri: Vec<[u32; 3]> = (0..l.bricks.len())
        .into_par_iter()
        .flat_map_iter(|b| {
            let mut tri = vec![];
            let mixed = (0..27).any(|k| l.near[b][k] != NONE && !made[l.near[b][k] as usize].1.is_empty());
            for i in 0..if mixed { N } else { 0 } {
                let c = [(i % B) as i32, (i / B % B) as i32, (i / B / B) as i32];
                let mut kind = 0;
                let mut whole = true;
                for (k, o) in cubes::INDEX_TO_VERTEX.iter().enumerate() {
                    match l.spot(b, c[0] + o[0] as i32, c[1] + o[1] as i32, c[2] + o[2] as i32) {
                        Some(at) => kind |= ((l.val[at] <= iso) as usize) << k,
                        None => whole = false,
                    }
                }
                if !whole || kind == 0 || kind == 255 {
                    continue;
                }
                let id = |e: i8| {
                    let (o, a) = edges[e as usize];
                    let q = [c[0] + o[0], c[1] + o[1], c[2] + o[2]];
                    let n = l.near[b][way(q.map(|v| v >> 3))] as usize;
                    first[n] + made[n].1[cell((q[0] & 7) as usize, (q[1] & 7) as usize, (q[2] & 7) as usize) * 3 + a] as u32
                };
                for t in cubes::MC_TRI_TABLE[kind].chunks_exact(3) {
                    if t[0] < 0 {
                        break;
                    }
                    tri.push([id(t[0]), id(t[1]), id(t[2])]);
                }
            }
            tri
        })
        .collect();
    let pos: Vec<[f32; 3]> = made.iter_mut().flat_map(|m| std::mem::take(&mut m.0)).collect();
    let mut m = Mesh { pos, col: vec![], tri };
    if crate::solid::inspect(&m).volume < 0.0 {
        m.tri.iter_mut().for_each(|t| t.swap(1, 2));
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::*;
    use crate::solid::inspect;

    fn ball(n: usize, noise: f64) -> (Vec<[f32; 3]>, Vec<[f32; 3]>) {
        let mut r = Rng(5);
        (0..n)
            .map(|_| {
                let d = loop {
                    let v = [r.next() * 2.0 - 1.0, r.next() * 2.0 - 1.0, r.next() * 2.0 - 1.0];
                    if (0.01..1.0).contains(&norm(&v)) {
                        break unit(&v);
                    }
                };
                let k = 3.0 + noise * (r.next() - 0.5);
                (d.map(|v| (v * k) as f32 + 7.0), d.map(|v| v as f32))
            })
            .unzip()
    }

    #[test]
    fn a_ball_at_every_detail() {
        for (n, depth, share) in [(3000, 5, 0.012), (40_000, 6, 0.004), (200_000, 8, 0.002), (3000, 8, 0.012), (400_000, 9, 0.002)] {
            let (p, q) = ball(n, 0.01);
            let t = std::time::Instant::now();
            let m = surface(&p, &q, depth, 4.0, &Job::quiet()).unwrap();
            let c = inspect(&m);
            let far = m.pos.iter().map(|p| (norm(&p.map(|v| v as f64 - 7.0)) - 3.0).abs()).fold(0.0, f64::max);
            println!("{n} points at {depth}: {} triangles, {:.0} ms, off by {far:.4} at most, volume {:.3}", c.triangles, t.elapsed().as_secs_f64() * 1e3, c.volume / 113.097);
            assert!(c.closed, "{c:?}");
            assert!(far < 3.0 * share * 3.0 && (c.volume / 113.097 - 1.0).abs() < share, "{far} {}", c.volume / 113.097);
        }
    }

    #[test]
    fn a_missing_side_is_closed_smoothly() {
        let (p, q) = ball(60_000, 0.01);
        let keep: Vec<usize> = (0..p.len()).filter(|i| p[*i][2] > 6.0).collect();
        let m = surface(&keep.iter().map(|i| p[*i]).collect::<Vec<_>>(), &keep.iter().map(|i| q[*i]).collect::<Vec<_>>(), 7, 4.0, &Job::quiet()).unwrap();
        let c = inspect(&m);
        assert!(c.closed, "{c:?}");
        // Cut off flat it would be 0.74 of the ball.
        assert!((0.74..1.0).contains(&(c.volume / 113.097)), "{}", c.volume / 113.097);
    }
}
