//! Depth pictures on the graphics card. All photos sit in one stack of pictures there, so
//! measuring one photo sends only a few numbers over.
use super::{Gpu, Slots, Stamps};
use crate::depth::{relative, Again, Map, Plan, Raw, Task, AGAIN};
use crate::views::Flat;
use anyhow::{bail, Result};
use rayon::prelude::*;
use std::time::Instant;
use wgpu::BufferUsages as U;

pub struct Pipes {
    main: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    radius: i32,
    has_seed: u32,
    k: [f32; 4],
    range: [f32; 2],
    seed: u32,
    n_src: u32,
    best_k: u32,
    most: [u32; 2],
    acmh: u32,
    bil: [f32; 2],
    step: i32,
    layer: i32,
    seed_size: [u32; 2],
    pad: [u32; 2],
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Source {
    size: [u32; 2],
    layer: i32,
    pad: u32,
    k: [f32; 4],
    r: [[f32; 4]; 3],
    t: [f32; 4],
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Ctrl {
    mode: u32,
    parity: u32,
    iter: u32,
    scale: f32,
    row: u32,
    pad: [u32; 3],
}

/// The shader for one size of window. Each pixel keeps that window to itself. Half-size
/// numbers do for that, and leave the card more room to work on many pixels at once. Room is
/// what counts: the same loops written out sample by sample took 60% longer on Apple's chips.
fn code(half: bool, plan: &Plan, sources: usize, again: bool) -> String {
    let Plan { radius, step, thorough, .. } = plan;
    let reach = radius / step * step;
    format!(
        "{}const REACH = {reach};\nconst STEP = {step};\nconst WINDOW = {}u;\nconst MAX_SRC = {sources}u;\nconst ACMH = {};\nconst AGAIN = {again};\n{}{}",
        if half { "enable f16;\nalias Kept = f16;\n" } else { "alias Kept = f32;\n" },
        plan.samples(),
        *thorough && !again,
        include_str!("../shaders/depth.wgsl"),
        if again { include_str!("../shaders/depth-again.wgsl") } else { "const APART : f32 = 0.0;\nfn apart(si : u32, u : u32, v : u32, depth : f32) -> f32 { return 0.0; }\nfn bridged(i : u32) -> vec4<f32> { return vec4<f32>(0.0); }\n" },
    )
}

/// The photos at every size of the pyramid, coarsest first, on the card.
pub struct Stack<'a> {
    gpu: &'a Gpu,
    levels: Vec<(wgpu::TextureView, u32, u32)>,
}
impl<'a> Stack<'a> {
    /// Memory the stack and one round of work take, in bytes.
    pub fn new(gpu: &'a Gpu, levels: &[Vec<Flat>]) -> Result<Self> {
        let n = levels[0].len() as u32;
        if n > gpu.limits.max_texture_array_layers {
            bail!("more photos than the card can stack");
        }
        let made = gpu.twice(|| gpu.guarded(|| {
            let made = levels
                .iter()
                .map(|photos| {
                    let w = photos.iter().map(|p| p.w).max().unwrap() as u32;
                    let h = photos.iter().map(|p| p.h).max().unwrap() as u32;
                    if w.max(h) > gpu.limits.max_texture_dimension_2d || w as u64 * h as u64 * 16 > gpu.most() {
                        bail!("depth pictures too large for this card");
                    }
                    let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                        label: None,
                        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: n },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::R8Unorm,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                    });
                    for (i, p) in photos.iter().enumerate() {
                        gpu.queue.write_texture(
                            wgpu::TexelCopyTextureInfo { texture: &t, mip_level: 0, origin: wgpu::Origin3d { x: 0, y: 0, z: i as u32 }, aspect: wgpu::TextureAspect::All },
                            &p.gray,
                            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(p.w as u32), rows_per_image: Some(p.h as u32) },
                            wgpu::Extent3d { width: p.w as u32, height: p.h as u32, depth_or_array_layers: 1 },
                        );
                        // Handed over in pieces, or they all wait in memory twice.
                        if i % 16 == 15 {
                            gpu.queue.submit([]);
                        }
                    }
                    let view = t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
                    Ok((view, w, h))
                })
                .collect::<Result<Vec<_>>>()?;
            gpu.settled()?;
            Ok(made)
        }))?;
        Ok(Stack { gpu, levels: made })
    }

    /// One photo, from the coarsest size to the finest. A second look needs only the finest.
    pub fn measure(&self, levels: &[Vec<Flat>], task: &Task, plan: &Plan, again: Option<&Again>) -> Result<Raw> {
        let gpu = self.gpu;
        // A second look takes the plain sweeps: its photos already have their say.
        let (radius, step, thorough, sources) = (plan.radius, plan.step, plan.thorough && again.is_none(), plan.sources.max(task.sources.len()));
        let made = *plan;
        let second = again.is_some();
        let slot = gpu.depth.lock().unwrap().entry((radius, step, thorough, sources, second)).or_default().clone();
        let pipes = gpu.compiled(&slot, move |gpu| Pipes {
            main: gpu.pipeline(&gpu.module(&code(gpu.half, &made, sources, second)), "main"),
            sampler: gpu.device().create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() }),
        })?;
        let _seat = gpu.seat();
        gpu.twice(|| gpu.guarded(|| {
            let stamps = Stamps::new(gpu);
            let slots = Slots::new(gpu, 2048);
            let mut e = gpu.encoder();
            let mut queued = 0.0;
            let mut before: Option<(super::Buf, u32, u32)> = None;
            let last = levels.len() - 1;
            let mut start = if second { AGAIN.1 } else { 1.0f32 };
            let given = again.map(|a| self.given(a, &levels[last][task.photo])).transpose()?;
            let mut out = None;
            for (li, photos) in levels.iter().enumerate().skip(if second { last } else { 0 }) {
                let (view, mw, mh) = &self.levels[li];
                let r = &photos[task.photo];
                let (w, h) = (r.w as u32, r.h as u32);
                let n = w as u64 * h as u64;
                let sweeps = if second { AGAIN.0 } else { plan.sweeps + (last - li) as u32 };
                let sources: Vec<Source> = task
                    .sources
                    .iter()
                    .map(|s| {
                        let p = &photos[*s];
                        let (rr, t) = relative(&r.pose, &p.pose);
                        Source { size: [p.w as u32, p.h as u32], layer: *s as i32, pad: 0, k: [p.f, p.f, p.cx, p.cy], r: rr.map(|v| [v[0], v[1], v[2], 0.0]), t: [t[0], t[1], t[2], 0.0] }
                    })
                    .collect();
                let first_seed: Vec<f32>;
                let (seed, has, size) = match &before {
                    _ if second => (given.as_ref().unwrap().1.part(0, n * 16), 3, [w, h]),
                    Some((b, pw, ph)) => (b.part(0, *pw as u64 * *ph as u64 * 16), 2, [*pw, *ph]),
                    None => {
                        first_seed = task.seed(r);
                        let b = gpu.filled(bytemuck::cast_slice(&first_seed), U::STORAGE);
                        before = Some((b, w, h));
                        (before.as_ref().unwrap().0.part(0, n * 4), 1, [w, h])
                    }
                };
                let params = Params {
                    size: [w, h],
                    radius: plan.radius,
                    has_seed: has,
                    k: [r.f, r.f, r.cx, r.cy],
                    range: task.range,
                    seed: 1 + li as u32,
                    n_src: sources.len() as u32,
                    best_k: plan.best_k(sources.len()) as u32,
                    most: [*mw, *mh],
                    acmh: thorough as u32,
                    bil: [0.5 / (plan.radius * plan.radius) as f32, 0.5 / (25.0 * 25.0)],
                    step: plan.step,
                    layer: task.photo as i32,
                    seed_size: size,
                    pad: [0; 2],
                };
                let params = gpu.uniform(&params);
                let list = gpu.filled(bytemuck::cast_slice(&sources), U::STORAGE);
                let state = gpu.buffer(n * 16, U::STORAGE | U::COPY_SRC);
                let cost = gpu.buffer(n * 4, U::STORAGE | U::COPY_SRC);
                let chosen = gpu.buffer(n * 4, U::STORAGE);
                let passes = std::iter::once((0, 0, 0)).chain((0..sweeps).flat_map(|i| [(1, 0, i), (1, 1, i)])).chain((thorough || second).then_some((2, 0, 0)));
                let rows = h.div_ceil(8);
                for (mode, parity, iter) in passes {
                    // How often each pixel compares its window with a photo, roughly.
                    let tries = match (mode, thorough) { (1, true) => 7.5, (1, false) => 3.5, _ => 1.0 };
                    let kind = if second { "depth-again" } else if thorough { "depth-thorough" } else { "depth" };
                    let per_row = tries * (w * 8) as f64 * sources.len() as f64 * plan.samples() as f64;
                    let mut row = 0;
                    while row < rows {
                        let most = gpu.ration(kind, 5e7);
                        if queued >= most || queued + per_row > 1.3 * most {
                            if queued > 0.0 {
                                slots.write();
                                let begun = Instant::now();
                                let t = gpu.hand_in(&mut e, &stamps);
                                gpu.wait(Some(t))?;
                                slots.reset();
                                gpu.learn(kind, queued, begun);
                                queued = 0.0;
                            }
                        }
                        let n = (((most - queued) / per_row) as u32).clamp(1, rows - row);
                        let c = slots.put(&Ctrl { mode, parity, iter, scale: start * 0.5f32.powi(iter as i32), row: row * 8, pad: [0; 3] });
                        let count = w as u64 * h as u64;
                        let mut bind = vec![
                                (0, params.as_entire_binding()),
                                (1, c),
                                (2, wgpu::BindingResource::TextureView(view)),
                                (3, wgpu::BindingResource::Sampler(&pipes.sampler)),
                                (4, list.as_entire_binding()),
                                (5, seed.clone()),
                                (6, state.part(0, count * 16)),
                                (7, cost.part(0, count * 4)),
                                (8, chosen.part(0, count * 4)),
                            ];
                        if let Some((there, _, bridge)) = &given {
                            bind.push((9, wgpu::BindingResource::TextureView(there)));
                            bind.push((10, bridge.part(0, count * 16)));
                        }
                        gpu.pass(
                            &mut e,
                            &pipes.main,
                            &bind,
                            (if mode == 1 { w.div_ceil(2).div_ceil(8) } else { w.div_ceil(8) }, n),
                        );
                        queued += per_row * n as f64;
                        row += n;
                    }
                }
                start = (2.0 * start * 0.5f32.powi(sweeps as i32 - 1)).min(1.0);
                // What this level used must outlive the jobs it is in.
                slots.write();
                if li == last {
                    let back = gpu.read(std::mem::replace(&mut e, gpu.encoder()), &stamps, &[(&state, 0, n * 16), (&cost, 0, n * 4)])?;
                    let n = n as usize;
                    let f = |i: usize| f32::from_le_bytes(back[i * 4..i * 4 + 4].try_into().unwrap());
                    out = Some(Raw {
                        depth: (0..n).map(|i| f(i * 4)).collect(),
                        normal: (0..n).map(|i| [f(i * 4 + 1), f(i * 4 + 2), f(i * 4 + 3)]).collect(),
                        cost: (0..n).map(|i| f(n * 4 + i)).collect(),
                    });
                } else {
                    let t = gpu.hand_in(&mut e, &stamps);
                    gpu.wait(Some(t))?;
                    slots.reset();
                    queued = 0.0;
                }
                before = Some((state, w, h));
            }
            Ok(out.unwrap())
        }))
    }

    /// What a second look starts from, on the card: the other photos' depth, this photo's own
    /// planes and the bridging ones.
    fn given(&self, a: &Again, f: &Flat) -> Result<(wgpu::TextureView, super::Buf<'_>, super::Buf<'_>)> {
        let gpu = self.gpu;
        let size = |f: fn(&(&Map, usize)) -> usize| a.there.iter().map(f).max().unwrap_or(1) as u32;
        let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: size(|m| m.1), height: size(|m| m.0.depth.len() / m.1), depth_or_array_layers: a.there.len() as u32 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (i, (m, w)) in a.there.iter().enumerate() {
            let (w, h) = (*w as u32, (m.depth.len() / w) as u32);
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &t, mip_level: 0, origin: wgpu::Origin3d { x: 0, y: 0, z: i as u32 }, aspect: wgpu::TextureAspect::All },
                bytemuck::cast_slice(&m.depth),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
        }
        let planes = |l: &[[f32; 3]]| -> Vec<[f32; 4]> {
            l.par_iter()
                .enumerate()
                .map(|(i, m)| {
                    let r = f.ray((i % f.w) as f32, (i / f.w) as f32);
                    let (iz, k) = (m[0] * r[0] + m[1] * r[1] + m[2] * r[2], (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt());
                    if *m == crate::confirm::SURE { [-1.0, 0.0, 0.0, 0.0] } else if iz > 0.0 { [1.0 / iz, -m[0] / k, -m[1] / k, -m[2] / k] } else { [0.0; 4] }
                })
                .collect()
        };
        let put = |l: &[[f32; 3]]| gpu.filled(bytemuck::cast_slice(&planes(l)), U::STORAGE);
        Ok((t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() }), put(&a.own), put(&a.bridge)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_window_makes_a_sound_shader() {
        use wgpu::naga;
        for half in [false, true] {
            for (radius, step, thorough, again) in [(2, 1, false, false), (3, 1, true, false), (5, 2, true, false), (3, 1, true, true)] {
                let c = code(half, &Plan { sources: 7, sweeps: 4, radius, step, thorough, again: 0 }, 7, again);
                let m = naga::front::wgsl::parse_str(&c).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&c)));
                let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
                v.validate(&m).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&c)));
            }
        }
    }
}
