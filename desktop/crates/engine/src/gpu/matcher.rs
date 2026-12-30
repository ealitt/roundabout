//! Which descriptors of two photos are nearest to each other, on the graphics card. Many
//! pairs go out in one job, sized by how fast the card has been so far.
use super::{Buf, Gpu, Slots};
use crate::matches::{choose, Nearest};
use anyhow::Result;
use std::time::Instant;
use wgpu::BufferUsages as U;

pub struct Pipes {
    tile: wgpu::ComputePipeline,
    reduce: wgpu::ComputePipeline,
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    na: u32,
    nb: u32,
    vecs: u32,
    row_block: u32,
    blocks: u32,
    columns: u32,
    first: u32,
    pad: u32,
}
const RECORD: u64 = 16;
/// Rows a job may hold in all, over its pairs.
const ROWS: u64 = 1 << 20;

/// Every photo's descriptors, on the card.
pub struct Loaded<'a> {
    gpu: &'a Gpu,
    sides: Vec<Option<(Buf<'a>, Buf<'a>)>>,
    all: &'a [Vec<[u8; 128]>],
}
impl<'a> Loaded<'a> {
    pub fn new(gpu: &'a Gpu, all: &'a [Vec<[u8; 128]>]) -> Result<Self> {
        let sides = gpu.guarded(|| {
            Ok(all
                .iter()
                .map(|d| {
                    (!d.is_empty()).then(|| {
                        let norms: Vec<f32> = d.iter().map(|r| r.iter().map(|v| *v as u32 * *v as u32).sum::<u32>() as f32).collect();
                        (gpu.filled(bytemuck::cast_slice(d), U::STORAGE), gpu.filled(bytemuck::cast_slice(&norms), U::STORAGE))
                    })
                })
                .collect())
        })?;
        Ok(Loaded { gpu, sides, all })
    }

    /// Splits the pairs into jobs. Each is a run of pairs for `run`.
    pub fn jobs(&self, pairs: &[(usize, usize)]) -> Vec<std::ops::Range<usize>> {
        let most = self.gpu.ration("match", 2e9);
        let mut out = vec![];
        let (mut from, mut work, mut rows) = (0, 0.0, 0);
        for (k, (a, b)) in pairs.iter().enumerate() {
            let (na, nb) = (self.all[*a].len() as u64, self.all[*b].len() as u64);
            let w = (na * nb * 128) as f64;
            if k > from && (work + w > most || rows + na + nb + 64 > ROWS || k - from >= 200) {
                out.push(from..k);
                (from, work, rows) = (k, 0.0, 0);
            }
            work += w;
            rows += na + nb + 64;
        }
        if from < pairs.len() {
            out.push(from..pairs.len());
        }
        out
    }

    /// The matches of each pair.
    pub fn run(&self, pairs: &[(usize, usize)], ratio: f32) -> Result<Vec<Vec<[u32; 2]>>> {
        let gpu = self.gpu;
        let pipes = gpu.compiled(&gpu.matcher, |gpu| {
            let how = if gpu.apple { include_str!("../shaders/match_floats.wgsl") } else { include_str!("../shaders/match_bytes.wgsl") };
            let m = gpu.module(&format!("{how}{}", include_str!("../shaders/match.wgsl")));
            Pipes { tile: gpu.pipeline(&m, "nn2Tile"), reduce: gpu.pipeline(&m, "colReduce") }
        })?;
        // Records start where a binding may start.
        let up = |v: u64| v.div_ceil(256) * 256;
        let mut at = 0u64;
        let mut place = vec![];
        let mut widest = 256;
        let mut work = 0.0;
        for (a, b) in pairs {
            let (na, nb) = (self.all[*a].len() as u64, self.all[*b].len() as u64);
            place.push((at, at + up(na * RECORD)));
            at += up(na * RECORD) + up(nb * RECORD);
            widest = widest.max(na.div_ceil(64) * nb * RECORD);
            work += (na * nb * 128) as f64;
        }
        let _seat = gpu.seat();
        gpu.guarded(|| {
            // One pair can be too much for one job by itself, and its columns too much for
            // one buffer; then its rows go in turns.
            let most = gpu.ration("match", 2e9);
            let partial = widest.min(gpu.most()).min(256 << 20);
            let part = gpu.buffer(partial, U::STORAGE);
            let rows = gpu.buffer(at.max(256), U::STORAGE | U::COPY_SRC);
            let slots = Slots::new(gpu, 4096);
            let mut e = gpu.encoder();
            let mut queued = 0.0;
            let begun = Instant::now();
            for ((a, b), (row_at, col_at)) in pairs.iter().zip(&place) {
                let (Some(sa), Some(sb)) = (&self.sides[*a], &self.sides[*b]) else { continue };
                let (na, nb) = (self.all[*a].len() as u64, self.all[*b].len() as u64);
                let all = na.div_ceil(64);
                let step = (partial / (nb * RECORD)).min((most / (64 * nb * 128) as f64) as u64).clamp(1, all);
                let mut block = 0;
                while block < all {
                    let n = step.min(all - block);
                    if queued > 0.0 && queued + (n * 64 * nb * 128) as f64 > most {
                        slots.write();
                        gpu.queue.submit([std::mem::replace(&mut e, gpu.encoder()).finish()]);
                        queued = 0.0;
                    }
                    queued += (n * 64 * nb * 128) as f64;
                    let p = slots.put(&Params { na: na as u32, nb: nb as u32, vecs: 8, row_block: block as u32, blocks: n as u32, columns: 1, first: (block == 0) as u32, pad: 0 });
                    let parts = part.part(0, n * nb * RECORD);
                    let columns = rows.part(*col_at, nb * RECORD);
                    gpu.pass(
                        &mut e,
                        &pipes.tile,
                        &[
                            (0, p.clone()),
                            (1, sa.0.part(0, na * 128)),
                            (2, sb.0.part(0, nb * 128)),
                            (3, sa.1.part(0, na * 4)),
                            (4, sb.1.part(0, nb * 4)),
                            (5, rows.part(*row_at, na * RECORD)),
                            (6, parts.clone()),
                        ],
                        (n as u32, 1),
                    );
                    gpu.pass(&mut e, &pipes.reduce, &[(0, p), (6, parts), (7, columns)], ((nb as u32).div_ceil(64), 1));
                    block += n;
                }
            }
            slots.write();
            let back = gpu.read(e, &[(&rows, 0, at.max(256))])?;
            gpu.learn("match", work, begun);
            let read = |from: u64, n: usize, norms: &[[u8; 128]]| -> Nearest {
                let r: &[u8] = &back[from as usize..from as usize + n * 16];
                let f = |k: usize, o: usize| f32::from_le_bytes(r[k * 16 + o..k * 16 + o + 4].try_into().unwrap());
                let own = |k: usize| norms[k].iter().map(|v| *v as u32 * *v as u32).sum::<u32>() as f32;
                Nearest {
                    best: (0..n).map(|k| u32::from_le_bytes(r[k * 16..k * 16 + 4].try_into().unwrap())).collect(),
                    d1: (0..n).map(|k| (f(k, 4) + own(k)).max(0.0)).collect(),
                    d2: (0..n).map(|k| (f(k, 8) + own(k)).max(0.0)).collect(),
                }
            };
            Ok(pairs
                .iter()
                .zip(&place)
                .map(|((a, b), (row_at, col_at))| {
                    let (na, nb) = (self.all[*a].len(), self.all[*b].len());
                    if na == 0 || nb == 0 {
                        return vec![];
                    }
                    choose(&read(*row_at, na, &self.all[*a]), &read(*col_at, nb, &self.all[*b]), ratio)
                })
                .collect())
        })
    }
}
