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

/// The shader for one size of window, with both of its loops over the window written out.
/// Each pixel keeps that window to itself. Half-size numbers do for that, and leave the card
/// more room to work on many pixels at once.
fn code(half: bool, radius: i32, step: i32, thorough: bool, sources: usize) -> String {
    use std::fmt::Write;
    let reach = radius / step * step;
    let line: Vec<i32> = (-reach..=reach).step_by(step as usize).collect();
    let spots: Vec<(i32, i32)> = line.iter().flat_map(|y| line.iter().map(move |x| (*x, *y))).collect();
    let mut c = String::from(if half { "enable f16;\nalias Kept = f16;\n" } else { "alias Kept = f32;\n" });
    let _ = writeln!(c, "const WINDOW = {}u;\nconst REACH = {reach}.0;\nconst ACMH = {thorough};\nconst MAX_SRC = {sources}u;", spots.len());
    c += include_str!("../shaders/depth.wgsl");
    if super::tuning("loops") {
        return c + &LOOPS.replace("STEP", &step.to_string());
    }
    // The weight of every sample and its brightness around the weighted mean.
    c += "fn prepareWindow(u : u32, v : u32) {
  let at = vec2<i32>(i32(u), i32(v)); let size = vec2<i32>(i32(params.refW), i32(params.refH));
  let mid = textureLoad(photos, at, params.refLayer, 0).r * 255.0;
  var sum = 0.0; var mean = 0.0;\n";
    for (k, (x, y)) in spots.iter().enumerate() {
        let _ = writeln!(c, "  let p{k} = at + vec2<i32>({x}, {y});\n  let d{k} = textureLoad(photos, clamp(p{k}, vec2<i32>(0), size - 1), params.refLayer, 0).r * 255.0 - mid;");
        let _ = writeln!(c, "  let w{k} = select(0.0, exp(-{}.0 * params.bilS - d{k} * d{k} * params.bilC), all(p{k} >= vec2<i32>(0)) && all(p{k} < size));\n  sum += w{k}; mean += w{k} * d{k};", x * x + y * y);
    }
    c += "  let by = 1.0 / sum; mean *= by;\n  var variance = 0.0;\n";
    for k in 0..spots.len() {
        let _ = writeln!(c, "  let e{k} = d{k} - mean; let r{k} = w{k} * by * e{k}; winW[{k}] = Kept(w{k} * by); winR[{k}] = Kept(r{k}); variance += r{k} * e{k};");
    }
    c += "  winVar = variance; winMid = mid;\n}\n";
    // The sums over the window's picture in another photo, a row at a time.
    c += "fn windowSums(C : vec3<f32>, X : vec3<f32>, Y : vec3<f32>, lo : vec2<f32>, hi : vec2<f32>, layer : i32) -> vec3<f32> {\n  var m = vec3<f32>(0.0);\n";
    for (j, y) in line.iter().enumerate() {
        let _ = writeln!(c, "  let row{j} = C + Y * {y}.0;");
        let row = j * line.len()..(j + 1) * line.len();
        for (k, x) in row.clone().zip(&line) {
            let _ = writeln!(c, "  let q{k} = row{j} + X * {x}.0;\n  let g{k} = textureSampleLevel(photos, samp, clamp(q{k}.xy / q{k}.z, lo, hi), layer, 0.0).r * 255.0 - winMid;");
        }
        for k in row {
            let _ = writeln!(c, "  let t{k} = f32(winW[{k}]) * g{k}; m += vec3<f32>(t{k}, t{k} * g{k}, f32(winR[{k}]) * g{k});");
        }
    }
    c + "  return m;\n}\n"
}

const LOOPS: &str = "
fn prepareWindow(u : u32, v : u32) {
  let w0 = -i32(REACH);
  let mid = textureLoad(photos, vec2<i32>(i32(u), i32(v)), params.refLayer, 0).r * 255.0;
  var sum = 0.0; var mean = 0.0; var k = 0u;
  for (var y = w0; y <= -w0; y = y + STEP) {
    for (var x = w0; x <= -w0; x = x + STEP) {
      let xi = i32(u) + x; let yi = i32(v) + y;
      var w = 0.0; var d = 0.0;
      if (xi >= 0 && yi >= 0 && xi < i32(params.refW) && yi < i32(params.refH)) {
        d = textureLoad(photos, vec2<i32>(xi, yi), params.refLayer, 0).r * 255.0 - mid;
        w = exp(-f32(x * x + y * y) * params.bilS - d * d * params.bilC);
      }
      winW[k] = Kept(w); winR[k] = Kept(d);
      sum += w; mean += w * d;
      k = k + 1u;
    }
  }
  mean = mean / sum;
  var variance = 0.0;
  for (var j = 0u; j < WINDOW; j = j + 1u) {
    let w = f32(winW[j]) / sum;
    let d = f32(winR[j]) - mean;
    winW[j] = Kept(w); winR[j] = Kept(w * d);
    variance += w * d * d;
  }
  winVar = variance; winMid = mid;
}
fn windowSums(C : vec3<f32>, X : vec3<f32>, Y : vec3<f32>, lo : vec2<f32>, hi : vec2<f32>, layer : i32) -> vec3<f32> {
  let w0 = -i32(REACH);
  var mean = 0.0; var square = 0.0; var cov = 0.0; var k = 0u;
  for (var y = w0; y <= -w0; y = y + STEP) {
    let row = C + Y * f32(y);
    for (var x = w0; x <= -w0; x = x + STEP) {
      let q = row + X * f32(x);
      let g = textureSampleLevel(photos, samp, clamp(q.xy / q.z, lo, hi), layer, 0.0).r * 255.0 - winMid;
      let w = f32(winW[k]);
      mean += w * g; square += w * g * g; cov += f32(winR[k]) * g;
      k = k + 1u;
    }
  }
  return vec3<f32>(mean, square, cov);
}
";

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
        let slot = gpu.depth.lock().unwrap().entry((radius, step, thorough, sources)).or_default().clone();
        let pipes = gpu.compiled(&slot, move |gpu| Pipes {
            main: gpu.pipeline(&gpu.module(&code(gpu.half, radius, step, thorough, sources)), "main"),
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
