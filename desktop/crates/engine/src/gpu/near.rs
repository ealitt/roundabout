//! Which details of many pairs of photos belong together, on the graphics card: hundreds of
//! pairs go out in one job, and only the answer comes back.
use super::{Buf, Gpu, Stamps};
use anyhow::{bail, Result};
use std::time::Instant;
use wgpu::{util::DeviceExt, BufferUsages as U};

pub struct Pipes {
    tile: wgpu::ComputePipeline,
    columns: wgpu::ComputePipeline,
    settle: wgpu::ComputePipeline,
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Pair {
    a: u32,
    na: u32,
    b: u32,
    nb: u32,
    rows: u32,
    cols: u32,
    parts: u32,
    blocks: u32,
}
const RECORD: u64 = 16;
/// Memory for what the pieces of a pair find before it is joined.
const PARTS: u64 = 96 << 20;

/// The details of every photo, on the card.
pub struct Near<'a> {
    gpu: &'a Gpu,
    words: Buf<'a>,
    norms: Buf<'a>,
    first: Vec<u32>,
    count: Vec<u32>,
}
impl<'a> Near<'a> {
    pub fn new(gpu: &'a Gpu, all: &[Vec<[u8; 128]>]) -> Result<Self> {
        let total: usize = all.iter().map(Vec::len).sum();
        if (total as u64 * 128) > gpu.most() || total == 0 {
            bail!("more details than the card holds at once");
        }
        let flat = all.concat();
        let norms: Vec<f32> = flat.iter().map(|r| r.iter().map(|v| *v as u32 * *v as u32).sum::<u32>() as f32).collect();
        let (words, norms) = gpu.twice(|| gpu.guarded(|| {
            let b = (gpu.filled(bytemuck::cast_slice(&flat), U::STORAGE), gpu.filled(bytemuck::cast_slice(&norms), U::STORAGE));
            gpu.settled()?;
            Ok(b)
        }))?;
        let count: Vec<u32> = all.iter().map(|d| d.len() as u32).collect();
        let first = count.iter().scan(0, |at, n| Some(std::mem::replace(at, *at + n))).collect();
        Ok(Near { gpu, words, norms, first, count })
    }
    fn size(&self, (a, b): &(usize, usize)) -> (u64, u64) {
        (self.count[*a] as u64, self.count[*b] as u64)
    }
    /// Splits the pairs into jobs. Each is a run of pairs for `matches` or `votes`.
    pub fn jobs(&self, pairs: &[(usize, usize)]) -> Vec<std::ops::Range<usize>> {
        let most = self.gpu.ration("near", 5e9);
        let (mut out, mut from) = (vec![], 0);
        let (mut work, mut parts, mut groups) = (0.0, 0, 0);
        for (k, p) in pairs.iter().enumerate() {
            let (na, nb) = self.size(p);
            let (w, m, g) = ((na.next_multiple_of(64) * nb.next_multiple_of(64) * 128) as f64, na.div_ceil(64) * nb * RECORD, na.div_ceil(64).max(nb.div_ceil(64)));
            if k > from && (work + w > most || parts + m > PARTS.min(self.gpu.most()) || groups + g > 65000) {
                out.push(from..k);
                (from, work, parts, groups) = (k, 0.0, 0, 0);
            }
            (work, parts, groups) = (work + w, parts + m, groups + g);
        }
        if from < pairs.len() {
            out.push(from..pairs.len());
        }
        out
    }
    fn run(&self, pairs: &[(usize, usize)], ratio: f32, count: bool) -> Result<(Vec<u32>, Vec<Pair>)> {
        let gpu = self.gpu;
        let pipes = gpu.compiled(&gpu.near, |gpu| {
            let m = gpu.module(include_str!("../shaders/near.wgsl"));
            Pipes { tile: gpu.native("tile", include_str!("../shaders/near.metal"), 128, 6).unwrap_or_else(|| gpu.pipeline(&m, "tile")), columns: gpu.pipeline(&m, "columns"), settle: gpu.pipeline(&m, "settle") }
        })?;
        let (mut list, mut by_row, mut by_col) = (vec![], vec![], vec![]);
        let (mut rows, mut cols, mut parts, mut work) = (0u32, 0u32, 0u32, 0.0);
        for (k, p) in pairs.iter().enumerate() {
            let (na, nb) = (self.count[p.0], self.count[p.1]);
            let blocks = na.div_ceil(64);
            list.push(Pair { a: self.first[p.0], na, b: self.first[p.1], nb, rows, cols, parts, blocks });
            if nb > 0 {
                by_row.extend((0..blocks).map(|b| [k as u32, b]));
            }
            if na > 0 {
                by_col.extend((0..nb.div_ceil(64)).map(|b| [k as u32, b]));
            }
            (rows, cols, parts) = (rows + na, cols + nb, parts + blocks * nb);
            work += (na.next_multiple_of(64) as f64) * nb.next_multiple_of(64) as f64 * 128.0;
        }
        let answers = if count { pairs.len() as u64 } else { rows as u64 } * 4;
        if by_row.is_empty() || by_col.is_empty() {
            return Ok((vec![if count { 0 } else { u32::MAX }; answers as usize / 4], list));
        }
        let _seat = gpu.seat();
        let back = gpu.twice(|| gpu.guarded(|| {
            let stamps = Stamps::new(gpu);
            let given = |d: &[u8]| gpu.filled(d, U::STORAGE);
            let (p, wr, wc) = (given(bytemuck::cast_slice(&list)), given(bytemuck::cast_slice(&by_row)), given(bytemuck::cast_slice(&by_col)));
            let room = |n: u32| gpu.buffer(n as u64 * RECORD, U::STORAGE);
            let (r, c, part) = (room(rows), room(cols), room(parts));
            let rule = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&[(ratio * ratio).to_bits(), count as u32, 0, 0]), usage: U::UNIFORM });
            let out = gpu.buffer(answers, U::STORAGE | U::COPY_SRC | U::COPY_DST);
            let begun = Instant::now();
            let mut e = gpu.encoder();
            e.clear_buffer(&out, 0, Some(answers.next_multiple_of(4)));
            gpu.pass(&mut e, &pipes.tile, &[(0, p.as_entire_binding()), (1, wr.as_entire_binding()), (2, self.words.as_entire_binding()), (3, self.norms.as_entire_binding()), (4, r.as_entire_binding()), (5, part.as_entire_binding())], (by_row.len() as u32, 1));
            gpu.pass(&mut e, &pipes.columns, &[(0, p.as_entire_binding()), (1, wc.as_entire_binding()), (5, part.as_entire_binding()), (6, c.as_entire_binding())], (by_col.len() as u32, 1));
            gpu.pass(&mut e, &pipes.settle, &[(0, p.as_entire_binding()), (1, wr.as_entire_binding()), (4, r.as_entire_binding()), (6, c.as_entire_binding()), (7, out.as_entire_binding()), (8, rule.as_entire_binding())], (by_row.len() as u32, 1));
            let back = gpu.read(e, &stamps, &[(&out, 0, answers)])?;
            gpu.learn("near", work, begun);
            Ok(back)
        }))?;
        Ok((back.chunks_exact(4).map(|v| u32::from_le_bytes(v.try_into().unwrap())).collect(), list))
    }
    /// How many matches each pair has.
    pub fn votes(&self, pairs: &[(usize, usize)], ratio: f32) -> Result<Vec<u32>> {
        Ok(self.run(pairs, ratio, true)?.0)
    }
    /// The matches of each pair.
    pub fn matches(&self, pairs: &[(usize, usize)], ratio: f32) -> Result<Vec<Vec<[u32; 2]>>> {
        let (v, list) = self.run(pairs, ratio, false)?;
        Ok(list.iter().map(|p| (0..if p.nb > 0 { p.na } else { 0 }).filter_map(|i| { let j = v[(p.rows + i) as usize]; (j != u32::MAX).then_some([i, j]) }).collect()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{math::Rng, matches::compare};

    #[test]
    fn finds_what_the_processor_finds() {
        let Some(g) = Gpu::open(true) else { return };
        let mut r = Rng(11);
        let mut base: Vec<[u8; 128]> = vec![[0; 128]; 700];
        base.iter_mut().flatten().for_each(|v| *v = (r.next().powi(3) * 160.0) as u8);
        let all: Vec<Vec<[u8; 128]>> = [700, 1, 0, 333, 64, 515]
            .iter()
            .map(|n| (0..*n).map(|k| base[(k * 11) % 700].map(|v| (v as f64 + r.next() * 12.0) as u8)).collect())
            .collect();
        let pairs: Vec<(usize, usize)> = (0..6).flat_map(|a| (a + 1..6).map(move |b| (a, b))).collect();
        let want: Vec<_> = pairs.iter().map(|(a, b)| compare(&all[*a], &all[*b], 0.8)).collect();
        let found: usize = want.iter().map(Vec::len).sum();
        assert!(found > 500, "{found}");
        let n = Near::new(&g, &all).unwrap();
        assert_eq!(n.matches(&pairs, 0.8).unwrap(), want);
        assert_eq!(n.votes(&pairs, 0.8).unwrap(), want.iter().map(|m| m.len() as u32).collect::<Vec<_>>());
        assert_eq!(n.jobs(&pairs).last().unwrap().end, pairs.len());
    }
}
