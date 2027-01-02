//! Which details of many pairs of photos belong together, on the graphics card: hundreds of
//! pairs go out in one job, and only the answer comes back.
use super::{Buf, Gpu, Stamps};
use anyhow::{bail, Result};
use std::time::Instant;
use wgpu::{util::DeviceExt, BufferUsages as U};

pub struct Pipes {
    nearest: wgpu::ComputePipeline,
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
}
/// The steps read a few rows past the last photo's.
const MORE: usize = 64;

fn pipes(gpu: &Gpu) -> Result<&Pipes> {
    gpu.compiled(&gpu.near, |gpu| {
        let m = gpu.module(include_str!("../shaders/near.wgsl"));
        Pipes { nearest: gpu.pipeline(&m, "nearest"), settle: gpu.pipeline(&m, "settle") }
    })
}
/// Gets ready ahead of time.
pub fn warm(gpu: &Gpu) {
    let _ = pipes(gpu);
}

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
        if ((total + MORE) as u64 * 128) > gpu.most() || total == 0 {
            bail!("more details than the card holds at once");
        }
        let mut flat = all.concat();
        flat.resize(total + MORE, [0; 128]);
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
    /// Multiplications.
    fn work(&self, p: &(usize, usize)) -> f64 {
        let (na, nb) = self.size(p);
        (na.next_multiple_of(64) * nb.next_multiple_of(32) * 128) as f64
    }
    /// Splits the pairs into jobs. Each is a run of pairs for `matches` or `votes`.
    pub fn jobs(&self, pairs: &[(usize, usize)]) -> Vec<std::ops::Range<usize>> {
        let most = self.gpu.ration("near", 2.5e10);
        let (mut out, mut from) = (vec![], 0);
        let (mut work, mut groups) = (0.0, 0);
        for (k, p) in pairs.iter().enumerate() {
            let (w, g) = (self.work(p), self.size(p).0.div_ceil(64));
            if k > from && (work + w > most || groups + g > 65000) {
                out.push(from..k);
                (from, work, groups) = (k, 0.0, 0);
            }
            (work, groups) = (work + w, groups + g);
        }
        if from < pairs.len() {
            out.push(from..pairs.len());
        }
        out
    }
    fn run(&self, pairs: &[(usize, usize)], ratio: f32, count: bool) -> Result<(Vec<u32>, Vec<Pair>)> {
        let gpu = self.gpu;
        let pipes = pipes(gpu)?;
        let (mut list, mut blocks) = (vec![], vec![]);
        let (mut rows, mut work) = (0u32, 0.0);
        for (k, p) in pairs.iter().enumerate() {
            let (na, nb) = (self.count[p.0], self.count[p.1]);
            list.push(Pair { a: self.first[p.0], na, b: self.first[p.1], nb, rows });
            if nb > 0 {
                blocks.extend((0..na.div_ceil(64)).map(|b| [k as u32, b]));
            }
            rows += na;
            work += self.work(p);
        }
        let answers = if count { pairs.len() as u64 } else { rows as u64 } * 4;
        if blocks.is_empty() {
            return Ok((vec![if count { 0 } else { u32::MAX }; answers as usize / 4], list));
        }
        let _seat = gpu.seat();
        let back = gpu.twice(|| gpu.guarded(|| {
            let stamps = Stamps::new(gpu);
            let given = |d: &[u8]| gpu.filled(d, U::STORAGE);
            let (p, w) = (given(bytemuck::cast_slice(&list)), given(bytemuck::cast_slice(&blocks)));
            let r = gpu.buffer(rows as u64 * 8, U::STORAGE);
            let rule = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&[(ratio * ratio).to_bits(), count as u32, 0, 0]), usage: U::UNIFORM });
            let out = gpu.buffer(answers, U::STORAGE | U::COPY_SRC | U::COPY_DST);
            let begun = Instant::now();
            let mut e = gpu.encoder();
            e.clear_buffer(&out, 0, Some(answers.next_multiple_of(4)));
            let shared = [(0, p.as_entire_binding()), (1, w.as_entire_binding()), (2, self.words.as_entire_binding()), (3, self.norms.as_entire_binding()), (4, r.as_entire_binding()), (6, rule.as_entire_binding())];
            gpu.pass(&mut e, &pipes.nearest, &shared, (blocks.len() as u32, 1));
            let all: Vec<_> = shared.into_iter().chain([(5, out.as_entire_binding())]).collect();
            gpu.pass(&mut e, &pipes.settle, &all, (blocks.len() as u32, 1));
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
