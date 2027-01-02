//! How the two photos of many pairs stand to each other, on the graphics card.
use super::{Gpu, Slots, Stamps};
use crate::math::*;
use anyhow::Result;
use std::time::Instant;
use wgpu::BufferUsages as U;

pub struct Pipes {
    search: wgpu::ComputePipeline,
}
/// One pair to look at. Its matches are `points[first..first + n]`, each (x₁, y₁, x₂, y₂) from
/// the middles of its photos; the lens turns them into lines of sight.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Job {
    pub first: u32,
    pub n: u32,
    pub seed: u32,
    /// Times 128.
    pub tries: u32,
    pub f: f32,
    pub bends: [f32; 2],
    /// How far off a match may be, squared, over the focal length.
    pub gate: f32,
}
pub struct Stand {
    pub r: M3,
    pub t: V3,
    pub count: usize,
    pub score: f64,
}

pub fn search(gpu: &Gpu, points: &[[f32; 4]], jobs: &[Job]) -> Result<Vec<Stand>> {
    if jobs.is_empty() {
        return Ok(vec![]);
    }
    let pipes = gpu.compiled(&gpu.pairs, |gpu| Pipes { search: gpu.pipeline(&gpu.module(include_str!("../shaders/pairs.wgsl")), "search") })?;
    let _seat = gpu.seat();
    let back = gpu.twice(|| gpu.guarded(|| {
        let stamps = Stamps::new(gpu);
        let (j, p) = (gpu.filled(bytemuck::cast_slice(jobs), U::STORAGE), gpu.filled(bytemuck::cast_slice(points), U::STORAGE));
        let size = jobs.len() as u64 * 64;
        let out = gpu.buffer(size, U::STORAGE | U::COPY_SRC);
        let most = gpu.ration("pairs", 600.0);
        // Cut into pieces that the card can do in a moment each.
        let (mut cuts, mut from, mut sum) = (vec![], 0, 0.0);
        for (k, j) in jobs.iter().enumerate() {
            if k > from && (sum + j.tries as f64 > most || k - from >= 60000) {
                cuts.push(from..k);
                (from, sum) = (k, 0.0);
            }
            sum += j.tries as f64;
        }
        cuts.push(from..jobs.len());
        let slots = Slots::new(gpu, cuts.len());
        let rules: Vec<_> = cuts.iter().map(|c| slots.put(&[c.start as u32, 0, 0, 0])).collect();
        slots.write();
        let begun = Instant::now();
        let mut e = gpu.encoder();
        for (k, (c, rule)) in cuts.iter().zip(rules).enumerate() {
            if k > 0 {
                gpu.hand_in(&mut e, &stamps);
            }
            gpu.pass(&mut e, &pipes.search, &[(0, j.as_entire_binding()), (1, p.as_entire_binding()), (2, out.as_entire_binding()), (3, rule)], (c.len() as u32, 1));
        }
        let back = gpu.read(e, &stamps, &[(&out, 0, size)])?;
        gpu.learn("pairs", jobs.iter().map(|j| j.tries as f64).sum(), begun);
        Ok(back)
    }))?;
    let v: Vec<f64> = back.chunks_exact(4).map(|v| f32::from_le_bytes(v.try_into().unwrap()) as f64).collect();
    Ok(v.chunks_exact(16)
        .map(|v| Stand { r: std::array::from_fn(|i| std::array::from_fn(|k| v[i * 4 + k])), t: std::array::from_fn(|i| v[i * 4 + 3]), count: v[12] as usize, score: v[14] })
        .collect())
}
