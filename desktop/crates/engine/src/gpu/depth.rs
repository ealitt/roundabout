//! Depth pictures on the graphics card. All photos sit in one stack of pictures there, so
//! measuring one photo sends only a few numbers over.
use super::{Gpu, Slots};
use crate::depth::{relative, Plan, Raw, Task};
use crate::views::Flat;
use anyhow::{bail, Result};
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
fn code(half: bool, plan: &Plan, sources: usize) -> String {
    let Plan { radius, step, thorough, .. } = plan;
    let reach = radius / step * step;
    let cost = if half && super::tuning("halfcosts") { "f16" } else { "f32" };
    format!(
        "{}alias Cost = {cost};\nconst REACH = {reach};\nconst STEP = {step};\nconst WINDOW = {}u;\nconst MAX_SRC = {sources}u;\nconst ACMH = {thorough};\n{}",
        if half { "enable f16;\nalias Kept = f16;\n" } else { "alias Kept = f32;\n" },
        plan.samples(),
        include_str!("../shaders/depth.wgsl"),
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
        let made = gpu.guarded(|| {
            levels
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
                .collect::<Result<Vec<_>>>()
        })?;
        Ok(Stack { gpu, levels: made })
    }

    /// One photo, from the coarsest size to the finest.
    pub fn measure(&self, levels: &[Vec<Flat>], task: &Task, plan: &Plan) -> Result<Raw> {
        let gpu = self.gpu;
        let (radius, step, thorough, sources) = (plan.radius, plan.step, plan.thorough, plan.sources.max(task.sources.len()));
        let made = *plan;
        let slot = gpu.depth.lock().unwrap().entry((radius, step, thorough, sources)).or_default().clone();
        let pipes = gpu.compiled(&slot, move |gpu| Pipes {
            main: gpu.pipeline(&gpu.module(&code(gpu.half, &made, sources)), "main"),
            sampler: gpu.device().create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() }),
        })?;
        let _seat = gpu.seat();
        gpu.guarded(|| {
            let slots = Slots::new(gpu, 2048);
            let mut e = gpu.encoder();
            let mut queued = 0.0;
            let mut before: Option<(super::Buf, u32, u32)> = None;
            let mut start = 1.0f32;
            let last = levels.len() - 1;
            let mut out = None;
            for (li, photos) in levels.iter().enumerate() {
                let (view, mw, mh) = &self.levels[li];
                let r = &photos[task.photo];
                let (w, h) = (r.w as u32, r.h as u32);
                let n = w as u64 * h as u64;
                let sweeps = plan.sweeps + (last - li) as u32;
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
                    acmh: plan.thorough as u32,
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
                let passes = std::iter::once((0, 0, 0)).chain((0..sweeps).flat_map(|i| [(1, 0, i), (1, 1, i)])).chain(plan.thorough.then_some((2, 0, 0)));
                let rows = h.div_ceil(8);
                for (mode, parity, iter) in passes {
                    // How often each pixel compares its window with a photo, roughly.
                    let tries = match (mode, plan.thorough) { (1, true) => 7.5, (1, false) => 3.5, _ => 1.0 };
                    let kind = if plan.thorough { "depth-thorough" } else { "depth" };
                    let per_row = tries * (w * 8) as f64 * sources.len() as f64 * plan.samples() as f64;
                    let mut row = 0;
                    while row < rows {
                        let most = gpu.ration(kind, 2e8);
                        if queued >= most || queued + per_row > 1.3 * most {
                            if queued > 0.0 {
                                slots.write();
                                let begun = Instant::now();
                                let t = gpu.queue.submit([std::mem::replace(&mut e, gpu.encoder()).finish()]);
                                gpu.wait(Some(t))?;
                                slots.reset();
                                gpu.learn(kind, queued, begun);
                                queued = 0.0;
                            }
                        }
                        let n = (((most - queued) / per_row) as u32).clamp(1, rows - row);
                        let c = slots.put(&Ctrl { mode, parity, iter, scale: start * 0.5f32.powi(iter as i32), row: row * 8, pad: [0; 3] });
                        let count = w as u64 * h as u64;
                        gpu.pass(
                            &mut e,
                            &pipes.main,
                            &[
                                (0, params.as_entire_binding()),
                                (1, c),
                                (2, wgpu::BindingResource::TextureView(view)),
                                (3, wgpu::BindingResource::Sampler(&pipes.sampler)),
                                (4, list.as_entire_binding()),
                                (5, seed.clone()),
                                (6, state.part(0, count * 16)),
                                (7, cost.part(0, count * 4)),
                                (8, chosen.part(0, count * 4)),
                            ],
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
                    let back = gpu.read(std::mem::replace(&mut e, gpu.encoder()), &[(&state, 0, n * 16), (&cost, 0, n * 4)])?;
                    let n = n as usize;
                    let f = |i: usize| f32::from_le_bytes(back[i * 4..i * 4 + 4].try_into().unwrap());
                    out = Some(Raw {
                        depth: (0..n).map(|i| f(i * 4)).collect(),
                        normal: (0..n).map(|i| [f(i * 4 + 1), f(i * 4 + 2), f(i * 4 + 3)]).collect(),
                        cost: (0..n).map(|i| f(n * 4 + i)).collect(),
                    });
                } else {
                    let t = gpu.queue.submit([std::mem::replace(&mut e, gpu.encoder()).finish()]);
                    gpu.wait(Some(t))?;
                    slots.reset();
                    queued = 0.0;
                }
                before = Some((state, w, h));
            }
            Ok(out.unwrap())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_window_makes_a_sound_shader() {
        use wgpu::naga;
        for half in [false, true] {
            for (radius, step, thorough) in [(2, 1, false), (3, 1, true), (5, 2, true)] {
                let c = code(half, &Plan { sources: 7, sweeps: 4, radius, step, thorough }, 7);
                let m = naga::front::wgsl::parse_str(&c).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&c)));
                let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
                v.validate(&m).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&c)));
            }
        }
    }
}
