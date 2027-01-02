//! Fits all photos, points and lenses together on the graphics card: `flash::bundle::adjust`
//! in short numbers.
use super::{Buf, Gpu, Slots, Stamps};
use crate::flash::bundle::{Cameras, How, Tracks, NL};
use crate::flash::pair::upright;
use crate::math::*;
use anyhow::{bail, Result};
use wgpu::BufferUsages as U;

const STEPS: [&str; 12] = ["points", "shared_by", "alone", "lens_parts", "lens_whole", "prepare", "top", "below", "rest", "back", "move_cams", "move_points"];
pub struct Pipes {
    all: Vec<wgpu::ComputePipeline>,
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Rule {
    n: u32,
    photos: u32,
    lenses: u32,
    tracks: u32,
    wide: u32,
    free: u32,
    chunks: u32,
    k: u32,
    damp: f32,
    s2: f32,
    pad: [f32; 2],
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Ob {
    xy: [f32; 2],
    photo: u32,
    track: u32,
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Photo {
    mid: [f32; 2],
    size: f32,
    lens: u32,
    first: u32,
    count: u32,
    pad: [u32; 2],
}

/// Everything that stays the same over the rounds.
struct Fit<'a> {
    gpu: &'a Gpu,
    pipes: &'a Pipes,
    rule: Rule,
    blocks: u32,
    fixed: [Buf<'a>; 6],
    /// Both states, and the equations at each: cams, points, w, v, s.
    state: [[Buf<'a>; 5]; 2],
    sums: Buf<'a>,
    a: Buf<'a>,
    inverses: Buf<'a>,
    go: Buf<'a>,
}
impl Fit<'_> {
    fn pass(&self, e: &mut wgpu::CommandEncoder, slots: &Slots, rule: &Rule, step: usize, at: usize, groups: (u32, u32)) {
        let (f, s, t) = (&self.fixed, &self.state[at], &self.state[1 - at]);
        // By binding, as in the shader.
        let all: [&Buf; 17] = [&f[0], &f[1], &f[2], &f[3], &s[0], &s[1], &s[2], &s[3], &f[4], &f[5], &s[4], &self.sums, &self.a, &self.inverses, &self.go, &t[0], &t[1]];
        const USED: [&[usize]; 12] = [&[1, 2, 3, 5, 6, 7, 8], &[2, 7, 8, 9, 10, 11], &[2, 3, 4, 5, 6, 7, 8, 11], &[1, 2, 3, 5, 6, 8, 12], &[11, 12], &[11, 13], &[13, 14], &[13, 14], &[13], &[11, 13, 14, 15], &[5, 15, 16], &[1, 2, 3, 6, 7, 8, 15, 17]];
        let mut bind = vec![(0, slots.put(rule))];
        bind.extend(USED[step].iter().map(|b| (*b as u32, all[*b - 1].as_entire_binding())));
        self.gpu.pass(e, &self.pipes.all[step], &bind, groups);
    }
    fn build(&self, e: &mut wgpu::CommandEncoder, slots: &Slots, at: usize, damp: f64) {
        let r = Rule { damp: damp as f32, k: self.blocks, ..self.rule };
        let of = |n: u32| (n.div_ceil(32), 1);
        e.clear_buffer(&self.state[at][4], 0, None);
        self.pass(e, slots, &r, 0, at, of(r.tracks));
        let g = self.blocks.div_ceil(32);
        let wide = g.min(4096);
        self.pass(e, slots, &r, 1, at, (wide, g.div_ceil(wide.max(1))));
        self.pass(e, slots, &r, 2, at, of(r.photos));
        self.pass(e, slots, &r, 3, at, of(r.chunks));
        self.pass(e, slots, &r, 4, at, (r.lenses * r.lenses, 1));
    }
    fn solve(&self, e: &mut wgpu::CommandEncoder, slots: &Slots, at: usize, damp: f64) {
        let mut r = Rule { damp: damp as f32, k: 0, ..self.rule };
        let n = r.n;
        self.pass(e, slots, &r, 5, at, ((n + 1).div_ceil(32), 1));
        for k in (0..n).step_by(32) {
            r.k = k;
            self.pass(e, slots, &r, 6, at, (1, 1));
            // The right side is one more row, and there is one below every piece.
            let left = n + 1 - (k + 32).min(n);
            self.pass(e, slots, &r, 7, at, (left.div_ceil(32), 1));
            if left > 1 {
                self.pass(e, slots, &r, 8, at, ((left - 1).div_ceil(32), left.div_ceil(32)));
            }
        }
        self.pass(e, slots, &r, 9, at, (1, 1));
        self.pass(e, slots, &r, 10, at, (r.photos.max(r.lenses).div_ceil(32), 1));
        self.pass(e, slots, &r, 11, at, (r.tracks.div_ceil(32), 1));
    }
}

fn pipes(gpu: &Gpu) -> Result<&Pipes> {
    gpu.compiled(&gpu.fit, |gpu| {
        let m = gpu.module(include_str!("../shaders/fit.wgsl"));
        Pipes { all: STEPS.iter().map(|s| gpu.pipeline(&m, s)).collect() }
    })
}
/// Gets ready ahead of time.
pub fn warm(gpu: &Gpu) {
    let _ = pipes(gpu);
}

/// → the new cameras and points, and how far off they are in pixels
pub fn adjust(gpu: &Gpu, tr: &Tracks, at: &Cameras, x: &[V3], how: &How) -> Result<(Cameras, Vec<V3>, f64)> {
    let (n, g) = (at.r.len(), at.lens.len());
    let m = (6 * n + NL * g) as u32;
    let size = (m as u64 + 2) * m as u64 * 4 + 16;
    if g > 4 || m > 4096 || size > gpu.most() || tr.photo.len() as u64 * 192 > gpu.most() {
        bail!("too many photos or lenses to fit on the card");
    }
    let pipes = pipes(gpu)?;
    // Which observations make up what each two photos have in common.
    let mut many = vec![0u32; n * n];
    let pairs = |each: &mut dyn FnMut(usize, u32, u32)| {
        for t in 0..tr.len() {
            for o in tr.of(t) {
                for q in tr.start[t]..=o {
                    each(tr.photo[o] as usize * n + tr.photo[q] as usize, o as u32, q as u32);
                }
            }
        }
    };
    pairs(&mut |k, _, _| many[k] += 1);
    let (mut blocks, mut next) = (vec![], 0);
    for (k, c) in many.iter_mut().enumerate() {
        if *c > 0 {
            blocks.push([(k / n) as u32, (k % n) as u32, next, *c]);
            next += *c;
            *c = next - *c;
        }
    }
    let mut links = vec![[0u32; 2]; next as usize];
    pairs(&mut |k, o, q| {
        links[many[k] as usize] = [o, q];
        many[k] += 1;
    });
    let mut by_photo = vec![vec![]; n];
    let mut obs = Vec::with_capacity(tr.photo.len());
    for t in 0..tr.len() {
        for o in tr.of(t) {
            by_photo[tr.photo[o] as usize].push(o as u32);
            obs.push(Ob { xy: tr.xy[o].map(|v| v as f32), photo: tr.photo[o], track: t as u32 });
        }
    }
    let mut first = 0;
    let photos: Vec<Photo> = (0..n)
        .map(|i| {
            let count = by_photo[i].len() as u32;
            first += count;
            Photo { mid: at.mid[i].map(|v| v as f32), size: at.size[i] as f32, lens: at.of[i] as u32, first: first - count, count, pad: [0; 2] }
        })
        .collect();
    let starts: Vec<u32> = tr.start.iter().map(|s| *s as u32).collect();
    let mut cams: Vec<[f32; 4]> = (0..n).flat_map(|i| (0..3).map(move |k| (i, k))).map(|(i, k)| [at.r[i][k][0] as f32, at.r[i][k][1] as f32, at.r[i][k][2] as f32, at.c[i][k] as f32]).collect();
    cams.extend(at.lens.iter().flat_map(|l| { let l = l.map(|v| v as f32); [[l[0], l[1], l[2], l[3]], [l[4], l[5], 0.0, 0.0]] }));
    let points: Vec<[f32; 4]> = x.iter().map(|x| [x[0] as f32, x[1] as f32, x[2] as f32, 0.0]).collect();
    let free = how.lens.iter().enumerate().fold(if how.turns_fixed { 0 } else { 256 }, |f, (k, on)| f | (*on as u32) << k);
    let wide = (4 + NL * g) as u32;
    let chunks = (tr.len() as u32).div_ceil(64);

    let _seat = gpu.seat();
    gpu.twice(|| gpu.guarded(|| {
        let stamps = Stamps::new(gpu);
        let given = |d: &[u8]| gpu.filled(d, U::STORAGE | U::COPY_SRC);
        let room = |n: u64| gpu.buffer(n, U::STORAGE | U::COPY_SRC | U::COPY_DST);
        let state = |from: bool| {
            [
                if from { given(bytemuck::cast_slice(&cams)) } else { room(cams.len() as u64 * 16) },
                if from { given(bytemuck::cast_slice(&points)) } else { room(points.len() as u64 * 16) },
                room(tr.photo.len() as u64 * 192),
                room(tr.len() as u64 * wide as u64 * 16),
                room(size),
            ]
        };
        let f = Fit {
            gpu,
            pipes,
            rule: Rule { n: m, photos: n as u32, lenses: g as u32, tracks: tr.len() as u32, wide, free, chunks, k: 0, damp: 0.0, s2: (how.scale * how.scale) as f32, pad: [0.0; 2] },
            blocks: blocks.len() as u32,
            fixed: [given(bytemuck::cast_slice(&starts)), given(bytemuck::cast_slice(&obs)), given(bytemuck::cast_slice(&photos)), given(bytemuck::cast_slice(&by_photo.concat())), given(bytemuck::cast_slice(&blocks)), given(bytemuck::cast_slice(&links))],
            state: [state(true), state(false)],
            sums: room((g * g) as u64 * chunks as u64 * 200),
            a: room((m as u64 + 1) * m as u64 * 4 + 16),
            inverses: room(m.div_ceil(32) as u64 * 4096),
            go: room(m as u64 * 4),
        };
        let slots = Slots::new(gpu, 16 + 3 * m.div_ceil(32) as usize);
        let float = |b: &[u8], k: usize| f32::from_le_bytes(b[k * 4..k * 4 + 4].try_into().unwrap()) as f64;
        // Where the cost stands, and whether the equations had no answer.
        let (cost_at, bad_at) = ((m as u64 + 2) * m as u64 * 4, (m as u64 + 1) * m as u64 * 4);
        let (mut now, mut damp) = (0, how.damp);
        let mut e = gpu.encoder();
        f.build(&mut e, &slots, 0, damp);
        slots.write();
        let mut best = float(&gpu.read(e, &stamps, &[(&f.state[0][4], cost_at, 4)])?, 0);
        for _ in 0..how.rounds {
            slots.reset();
            let mut e = gpu.encoder();
            f.solve(&mut e, &slots, now, damp);
            let less = (damp / 5.0).max(1e-8);
            f.build(&mut e, &slots, 1 - now, less);
            slots.write();
            let b = gpu.read(e, &stamps, &[(&f.state[1 - now][4], cost_at, 4), (&f.a, bad_at, 4)])?;
            let (cost, bad) = (float(&b, 0), float(&b, 1) != 0.0);
            if !bad && cost < best {
                let done = best - cost < how.tolerance * best;
                (best, now, damp) = (cost, 1 - now, less);
                if done {
                    break;
                }
            } else {
                damp = (damp * 10.0).min(1e3);
                if damp >= 1e3 {
                    break;
                }
            }
        }
        let (nc, np) = (cams.len(), points.len());
        let b = gpu.read(gpu.encoder(), &stamps, &[(&f.state[now][0], 0, nc as u64 * 16), (&f.state[now][1], 0, np as u64 * 16)])?;
        let v = |k: usize, j: usize| float(&b, k * 4 + j);
        if !best.is_finite() {
            bail!("the card found no fit");
        }
        let cams = Cameras {
            r: (0..n).map(|i| upright(&std::array::from_fn(|k| std::array::from_fn(|j| v(i * 3 + k, j))))).collect(),
            c: (0..n).map(|i| std::array::from_fn(|k| v(i * 3 + k, 3))).collect(),
            lens: (0..g).map(|l| { let k = n * 3 + l * 2; [v(k, 0), v(k, 1), v(k, 2), v(k, 3), v(k + 1, 0), v(k + 1, 1)] }).collect(),
            of: at.of.clone(),
            size: at.size.clone(),
            mid: at.mid.clone(),
        };
        Ok((cams, (0..np).map(|i| std::array::from_fn(|k| v(nc + i, k))).collect(), (best / tr.photo.len().max(1) as f64).sqrt()))
    }))
}
