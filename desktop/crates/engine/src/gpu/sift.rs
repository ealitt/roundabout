//! Keypoints on the graphics card: the same steps and numbers as the processor's.
use super::{Gpu, Slots, Stamps};
use crate::features::{root, Found};
use anyhow::{bail, Result};
use image::RgbImage;
use wgpu::BufferUsages as U;

const MAX_FOUND: u64 = 65536;
const SIGMA: f32 = 1.6;

pub struct Pipes {
    gray: wgpu::ComputePipeline,
    blur_x: wgpu::ComputePipeline,
    blur_y: wgpu::ComputePipeline,
    halve: wgpu::ComputePipeline,
    find: wgpu::ComputePipeline,
    describe: wgpu::ComputePipeline,
}
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Level {
    w: u32,
    h: u32,
    octave: u32,
    read: u32,
    first: u32,
    count: u32,
    radius: u32,
    threshold: f32,
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Hit {
    x: f32,
    y: f32,
    s: f32,
    contrast: f32,
    octave: u32,
    layer: u32,
    pad: [u32; 2],
}

/// Half of a Gaussian that sums to one, the middle first.
fn half_kernel(sigma: f32) -> Vec<f32> {
    let r = (3.0 * sigma).ceil().max(1.0) as i32;
    let k: Vec<f32> = (0..=r).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
    let sum = 2.0 * k.iter().sum::<f32>() - k[0];
    k.into_iter().map(|v| v / sum).collect()
}

pub fn fits(gpu: &Gpu, w: u32, h: u32) -> bool {
    w as u64 * h as u64 * 24 <= gpu.most()
}

/// → keypoints with their descriptors, strongest first, at most `most`.
pub fn detect(gpu: &Gpu, img: &RgbImage, contrast: f32, most: usize) -> Result<Vec<Found>> {
    let pipes = gpu.compiled(&gpu.sift, |gpu| {
        let m = gpu.module(include_str!("../shaders/sift.wgsl"));
        let p = |e| gpu.pipeline(&m, e);
        Pipes { gray: p("gray"), blur_x: p("blurX"), blur_y: p("blurY"), halve: p("halve"), find: p("find"), describe: p("describe") }
    })?;
    let (width, height) = img.dimensions();
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    rgba.extend(img.as_raw().chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]));
    let _seat = gpu.seat();
    gpu.twice(|| gpu.guarded(|| {
        let stamps = Stamps::new(gpu);
        let step = 2f32.powf(1.0 / 3.0);
        let kernels: Vec<(u32, super::Buf)> = std::iter::once(SIGMA)
            .chain((1..6).map(|i| SIGMA * step.powi(i - 1) * (step * step - 1.0).sqrt()))
            .map(half_kernel)
            .map(|k| (k.len() as u32 - 1, gpu.filled(bytemuck::cast_slice(&k), U::STORAGE)))
            .collect();
        let photo = gpu.filled(&rgba, U::STORAGE);
        let list_len = 16 + 32 * MAX_FOUND;
        let found = gpu.buffer(list_len, U::STORAGE | U::COPY_SRC | U::COPY_DST);
        let half = gpu.buffer(width as u64 * height as u64 * 4, U::STORAGE);
        let slots = Slots::new(gpu, 128);
        let mut e = gpu.encoder();
        e.clear_buffer(&found, 0, Some(16));
        let mut octaves: Vec<(u32, u32, super::Buf)> = vec![];
        let (mut w, mut h) = (width, height);
        for o in 0..5u32 {
            if w < 16 || h < 16 {
                break;
            }
            let groups = (w.div_ceil(8), h.div_ceil(8));
            let n = w * h;
            let bytes = 6 * n as u64 * 4;
            let levels = gpu.buffer(bytes, U::STORAGE);
            let at = |l: Level| slots.put(&Level { w, h, ..l });
            let blur = |e: &mut wgpu::CommandEncoder, from: u32, to: u32| {
                let (radius, k) = &kernels[to as usize];
                let k = k.as_entire_binding();
                let side = half.part(0, n as u64 * 4);
                gpu.pass(e, &pipes.blur_x, &[(0, at(Level { radius: *radius, read: from * n, ..Level::default() })), (2, side.clone()), (3, levels.part(0, bytes)), (4, k.clone())], groups);
                gpu.pass(e, &pipes.blur_y, &[(0, at(Level { radius: *radius, first: to * n, ..Level::default() })), (2, levels.part(0, bytes)), (3, side), (4, k)], groups);
            };
            if let Some((uw, uh, up)) = octaves.last() {
                let from = up.part(0, 6 * *uw as u64 * *uh as u64 * 4);
                gpu.pass(&mut e, &pipes.halve, &[(0, at(Level { read: 3 * uw * uh, count: *uw, ..Level::default() })), (2, levels.part(0, bytes)), (3, from)], groups);
            } else {
                gpu.pass(&mut e, &pipes.gray, &[(0, at(Level { first: n, ..Level::default() })), (1, photo.part(0, n as u64 * 4)), (2, levels.part(0, bytes))], groups);
                blur(&mut e, 1, 0);
            }
            for i in 1..6 {
                blur(&mut e, i - 1, i);
            }
            gpu.pass(&mut e, &pipes.find, &[(0, at(Level { octave: o, threshold: contrast, ..Level::default() })), (3, levels.part(0, bytes)), (5, found.part(0, list_len))], groups);
            octaves.push((w, h, levels));
            (w, h) = (w / 2, h / 2);
        }
        slots.write();
        let back = gpu.read(e, &stamps, &[(&found, 0, list_len)])?;
        let count = u32::from_le_bytes(back[..4].try_into().unwrap()) as usize;
        if count as u64 > MAX_FOUND {
            bail!("more keypoints than fit"); // the processor has no such limit
        }
        let hits: Vec<Hit> = back[16..16 + count * 32].chunks_exact(32).map(bytemuck::pod_read_unaligned).collect();
        let mut points: Vec<Pick> = hits
            .iter()
            .map(|h| {
                let grow = (1u32 << h.octave) as f32;
                let scale = SIGMA * step.powf(h.s);
                Pick { x: h.x, y: h.y, scale, contrast: h.contrast, octave: h.octave, layer: h.layer, at: [h.x * grow, h.y * grow], size: scale * grow }
            })
            .collect();
        thin(&mut points, most);
        let n = points.len();
        if n == 0 {
            return Ok(vec![]);
        }
        // Described in runs that read the same blurred level.
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|i| (points[*i].octave, points[*i].layer));
        let picks: Vec<[f32; 4]> = order.iter().map(|i| [points[*i].x, points[*i].y, points[*i].scale, 0.0]).collect();
        let list = gpu.filled(bytemuck::cast_slice(&picks), U::STORAGE);
        let bytes = 129 * 4 * n as u64;
        let described = gpu.buffer(bytes, U::STORAGE | U::COPY_SRC);
        let slots = Slots::new(gpu, 64);
        let mut e = gpu.encoder();
        let mut a = 0;
        while a < n {
            let key = |i: usize| (points[order[i]].octave, points[order[i]].layer);
            let b = (a..n).find(|i| key(*i) != key(a)).unwrap_or(n);
            let (o, layer) = key(a);
            let (w, h, levels) = &octaves[o as usize];
            let l = Level { w: *w, h: *h, read: layer * w * h, first: a as u32, count: (b - a) as u32, ..Level::default() };
            gpu.pass(&mut e, &pipes.describe, &[(0, slots.put(&l)), (3, levels.part(0, 6 * *w as u64 * *h as u64 * 4)), (6, list.part(0, 16 * n as u64)), (7, described.part(0, bytes))], (((b - a) as u32).div_ceil(8), 1));
            a = b;
        }
        slots.write();
        let back = gpu.read(e, &stamps, &[(&described, 0, bytes)])?;
        let mut out: Vec<Found> = points.iter().map(|p| Found { x: p.at[0], y: p.at[1], size: p.size, strength: p.contrast, d: [0; 128] }).collect();
        let mut d = [0f32; 129];
        for (k, i) in order.iter().enumerate() {
            bytemuck::cast_slice_mut(&mut d).copy_from_slice(&back[k * 516..k * 516 + 516]);
            out[*i].d = root(&d[1..]);
        }
        Ok(out)
    }))
}

struct Pick {
    x: f32,
    y: f32,
    scale: f32,
    contrast: f32,
    octave: u32,
    layer: u32,
    at: [f32; 2],
    size: f32,
}
const NEAR: f32 = 2.0; // px: of two keypoints closer than this, the stronger stays

fn thin(points: &mut Vec<Pick>, most: usize) {
    points.sort_by(|a, b| b.contrast.total_cmp(&a.contrast));
    let mut grid: std::collections::HashMap<(i32, i32), Vec<[f32; 2]>> = Default::default();
    let mut kept = 0;
    points.retain(|p| {
        if kept >= most {
            return false;
        }
        let c = [(p.at[0] / NEAR) as i32, (p.at[1] / NEAR) as i32];
        for gx in c[0] - 1..=c[0] + 1 {
            for gy in c[1] - 1..=c[1] + 1 {
                if grid.get(&(gx, gy)).is_some_and(|l| l.iter().any(|q| (q[0] - p.at[0]).powi(2) + (q[1] - p.at[1]).powi(2) <= NEAR * NEAR)) {
                    return false;
                }
            }
        }
        grid.entry((c[0], c[1])).or_default().push(p.at);
        kept += 1;
        true
    });
}
