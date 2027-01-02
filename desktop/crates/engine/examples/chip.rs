//! Development only: how fast the chip multiplies, and forms of the comparing step.
use roundabout_engine::gpu::{wgpu, Gpu, Stamps};
use std::time::Instant;
const HEAD: &str = r#"
#include <metal_stdlib>
#include <metal_simdgroup_matrix>
using namespace metal;
"#;
fn main() {
    let only: Option<usize> = std::env::args().nth(1).and_then(|v| v.parse().ok());
    let Some(only) = only else {
        // Each in a process of its own, so that one that fails leaves the others alone.
        for k in 2..15 {
            let _ = std::process::Command::new(std::env::current_exe().unwrap()).arg(k.to_string()).status();
        }
        return;
    };
    let g = Gpu::open(true).unwrap();
    if only == 14 {
        return whole(&g);
    }
    let n = 2048usize; // rows a photo
    let photos = 12;
    let mut r = 1u32;
    let mut bytes = vec![0u8; n * photos * 128];
    bytes.iter_mut().for_each(|b| { r = r.wrapping_mul(747796405).wrapping_add(2891336453); *b = ((r >> 24) as u8) >> 2 });
    let floats: Vec<f32> = bytes.iter().map(|b| *b as f32).collect();
    let halves: Vec<u16> = bytes.iter().map(|b| half(*b as f32)).collect();
    let us = wgpu::BufferUsages::STORAGE;
    let (b, f, h) = (g.filled(&bytes, us), g.filled(bytemuck::cast_slice(&floats), us), g.filled(bytemuck::cast_slice(&halves), us));
    let out = g.buffer(64 << 20, us | wgpu::BufferUsages::COPY_SRC);
    let maker = g.maker();
    // (name, body, threads, groups, operations of a group)
    let peak = |t: &str, one: &str| format!("{HEAD} kernel void tile(device float* a [[buffer(0)]], device float* b [[buffer(1)]], device float* c [[buffer(2)]], device float* d [[buffer(3)]], device float* out [[buffer(4)]], uint id [[thread_position_in_grid]]) {{ {t} x = {t}(id) * {one}; {t} y = x + {one}; {t} z = y + {one}; {t} w = z + {one}; for (uint i = 0; i < 1024; i++) {{ x = fma(x, y, z); y = fma(y, z, w); z = fma(z, w, x); w = fma(w, x, y); x = fma(x, y, z); y = fma(y, z, w); z = fma(z, w, x); w = fma(w, x, y); }} {t} s = x + y + z + w; if (s.x == 12345) out[id & 7] = s.x; }}");
    let mut list: Vec<(String, String, u32, u32, f64)> = vec![
        ("f32 peak".into(), peak("float4", "1e-6f"), 64, 4096, 64.0 * 1024.0 * 8.0 * 4.0),
        ("f16 peak".into(), peak("half4", "1e-3h"), 64, 4096, 64.0 * 1024.0 * 8.0 * 4.0),
        ("matrix peak".into(), format!("{HEAD} kernel void tile(device float* a [[buffer(0)]], device float* out [[buffer(4)]], uint id [[threadgroup_position_in_grid]]) {{ simdgroup_float8x8 x(0.1f), y(0.2f), m[4]; for (uint i = 0; i < 4; i++) m[i] = simdgroup_float8x8(float(id) * 1e-6f); for (uint i = 0; i < 2048; i++) for (uint j = 0; j < 4; j++) simdgroup_multiply_accumulate(m[j], x, m[(j + 1) & 3], m[j]); simdgroup_store(m[0] + m[1] + m[2] + m[3], out + (id & 63) * 64, 8); }}"), 32, 4096, 2048.0 * 4.0 * 512.0),
    ];
    // 32 rows of A against all of B, straight from memory, with 32 threads and no waiting.
    for (name, ty, load, buffer) in [("matrix, floats from memory", "float", "simdgroup_float8x8", 1), ("matrix, halves from memory", "half", "simdgroup_half8x8", 2)] {
        let acc = if ty == "half" { "simdgroup_half8x8" } else { "simdgroup_float8x8" };
        list.push((name.into(), format!("{HEAD} kernel void tile(device const {ty}* v [[buffer({buffer})]], device float* out [[buffer(4)]], uint w [[threadgroup_position_in_grid]], uint t [[thread_index_in_threadgroup]]) {{
  const uint pair = w / 64, r0 = (w % 64) * 32; device const {ty}* A = v + (pair % 12 * 2048 + r0) * 128; device const {ty}* B = v + ((pair * 5 + 1) % 12 * 2048) * 128;
  threadgroup float s[32 * 32]; float best = 0;
  for (uint b0 = 0; b0 < 2048; b0 += 32) {{
    {acc} m[4][4]; for (uint i = 0; i < 4; i++) for (uint j = 0; j < 4; j++) m[i][j] = {acc}(0);
    for (uint k = 0; k < 128; k += 8) {{ {load} a[4], b[4];
      for (uint i = 0; i < 4; i++) {{ simdgroup_load(a[i], A + i * 8 * 128 + k, 128); simdgroup_load(b[i], B + (b0 + i * 8) * 128 + k, 128, ulong2(0), true); }}
      for (uint i = 0; i < 4; i++) for (uint j = 0; j < 4; j++) simdgroup_multiply_accumulate(m[i][j], a[i], b[j], m[i][j]); }}
    {store}
    threadgroup_barrier(mem_flags::mem_threadgroup); for (uint j = 0; j < 32; j++) best = max(best, s[t * 32 + j]); threadgroup_barrier(mem_flags::mem_threadgroup); }}
  out[w * 32 + t] = best; }}", store = if ty == "half" { "threadgroup half* hs = (threadgroup half*)s; for (uint i = 0; i < 4; i++) for (uint j = 0; j < 4; j++) simdgroup_store(m[i][j], hs + i * 8 * 32 + j * 8, 32);" } else { "for (uint i = 0; i < 4; i++) for (uint j = 0; j < 4; j++) simdgroup_store(m[i][j], s + i * 8 * 32 + j * 8, 32);" }), 32, 64 * 66, 32.0 * 2048.0 * 128.0));
    }
    // Plain sums of four, from bytes, 32 x 32 threads' worth of products a thread group.
    for (name, rows, cols) in [("plain, bytes, 1 row x 4 columns a thread", 1, 4), ("plain, bytes, 2 x 4", 2, 4)] {
        let threads = 128;
        let _ = cols;
        list.push((name.into(), format!("{HEAD} kernel void tile(device const uchar4* v [[buffer(0)]], device float* out [[buffer(4)]], uint w [[threadgroup_position_in_grid]], uint t [[thread_index_in_threadgroup]]) {{
  const uint R = {rows} * 16, pair = w / (2048 / R), r0 = (w % (2048 / R)) * R; device const uchar4* A = v + (pair % 12 * 2048 + r0) * 32; device const uchar4* B = v + ((pair * 5 + 1) % 12 * 2048) * 32;
  threadgroup float4 x[{rows} * 16 * 32]; threadgroup float4 y[32 * 8];
  for (uint i = t; i < R * 32; i += {threads}) x[i] = float4(A[i]);
  const uint ty = t / 8, tx = t % 8; float best = 0;
  for (uint b0 = 0; b0 < 2048; b0 += 32) {{ float4 acc[{rows}]; for (uint i = 0; i < {rows}; i++) acc[i] = 0;
    for (uint k = 0; k < 32; k += 8) {{ for (uint i = t; i < 256; i += {threads}) y[i] = float4(B[(b0 + i / 8) * 32 + k + i % 8]); threadgroup_barrier(mem_flags::mem_threadgroup);
      for (uint q = 0; q < 8; q++) {{ float4 b0_ = y[tx * 8 + q], b1 = y[(tx + 8) * 8 + q], b2 = y[(tx + 16) * 8 + q], b3 = y[(tx + 24) * 8 + q];
        for (uint i = 0; i < {rows}; i++) {{ float4 a = x[(ty + i * 16) * 32 + k + q]; acc[i] += float4(dot(a, b0_), dot(a, b1), dot(a, b2), dot(a, b3)); }} }}
      threadgroup_barrier(mem_flags::mem_threadgroup); }}
    for (uint i = 0; i < {rows}; i++) best = max(best, max(max(acc[i].x, acc[i].y), max(acc[i].z, acc[i].w))); }}
  out[w * 128 + t] = best; }}"), threads, (2048 / (rows * 16)) * 66, (rows * 16) as f64 * 2048.0 * 128.0));
    }
    for (name, ty, buffer, conv, rows, cols, threads) in [
        ("direct, floats, 4 x 4 a thread", "float4", 1, "", 4usize, 4usize, 64usize),
        ("direct, halves, 4 x 4 a thread", "half4", 2, "float4", 4, 4, 64),
        ("direct, bytes, 4 x 4 a thread", "uchar4", 0, "float4", 4, 4, 64),
        ("direct, bytes, 4 x 8 a thread", "uchar4", 0, "float4", 4, 8, 64),
        ("direct, bytes, 2 x 16 a thread", "uchar4", 0, "float4", 2, 16, 32),
        ("direct, bytes, 4 x 16 a thread", "uchar4", 0, "float4", 4, 16, 32),
        ("direct, bytes, 8 x 8 a thread", "uchar4", 0, "float4", 8, 8, 64),
    ] {
        // A group is 32 columns of B wide, so that all its threads walk the same lines of memory.
        let wide = 32 / cols;
        let high = threads / wide * rows;
        let sums = (0..rows).map(|i| (0..cols / 4).map(|j| format!("s{i}{j} += float4({});", (0..4).map(|c| format!("dot(a{i}, b{})", j * 4 + c)).collect::<Vec<_>>().join(", "))).collect::<String>()).collect::<String>();
        let decl = (0..rows).flat_map(|i| (0..cols / 4).map(move |j| format!("float4 s{i}{j} = 0;"))).collect::<String>();
        let la = (0..rows).map(|i| format!("float4 a{i} = {conv}(A[{i} * 32 + k]);")).collect::<String>();
        let lb = (0..cols).map(|i| format!("float4 b{i} = {conv}(B[{i} * 32 + k]);")).collect::<String>();
        let top = (0..rows).flat_map(|i| (0..cols / 4).map(move |j| format!("best = max(best, max(max(s{i}{j}.x, s{i}{j}.y), max(s{i}{j}.z, s{i}{j}.w)));"))).collect::<String>();
        list.push((name.into(), format!("{HEAD} kernel void tile(device const {ty}* v [[buffer({buffer})]], device float* out [[buffer(4)]], uint w [[threadgroup_position_in_grid]], uint t [[thread_index_in_threadgroup]]) {{
  const uint per = 2048 / {high}, pair = w / per, r0 = (w % per) * {high}; device const {ty}* A = v + (pair % 12 * 2048 + r0 + t / {wide} * {rows}) * 32; float best = 0;
  for (uint b0 = 0; b0 < 2048; b0 += 32) {{ device const {ty}* B = v + ((pair * 5 + 1) % 12 * 2048 + b0 + t % {wide} * {cols}) * 32; {decl}
    for (uint k = 0; k < 32; k++) {{ {la} {lb} {sums} }} {top} }}
  out[w * {threads} + t] = best; }}"), threads as u32, (2048 / high * 66) as u32, (high * 2048 * 128) as f64));
    }
    for (name, code, threads, groups, ops) in list.into_iter().skip(only).take(1) {
        let Some(pipe) = maker.native("tile", &code, threads, 5) else { if only == 0 { println!("no native programs here") }; return };
        let mut best = f64::MAX;
        for _ in 0..4 {
            let stamps = Stamps::new(&g);
            let mut e = g.encoder();
            g.pass(&mut e, &pipe, &[(0, b.as_entire_binding()), (1, f.as_entire_binding()), (2, h.as_entire_binding()), (3, f.as_entire_binding()), (4, out.as_entire_binding())], (groups, 1));
            let t = Instant::now();
            match g.read(e, &stamps, &[(&out, 0, 64)]) {
                Ok(_) => best = best.min(t.elapsed().as_secs_f64()),
                Err(x) => { println!("check: {name}: {x:#}"); break; }
            }
        }
        println!("check: {name}: {:.0} billion multiply-adds a second ({:.1} ms)", groups as f64 * ops / best / 1e9, best * 1e3);
    }
}
/// The real thing, at the two sizes it is used at and in jobs of several sizes.
fn whole(g: &Gpu) {
    use roundabout_engine::gpu::near::Near;
    let mut r = 1u32;
    for (photos, rows, sizes) in [(200usize, 512usize, [32usize, 128, 512, 2048]), (24, 3500, [2, 8, 32, 128])] {
        let all: Vec<Vec<[u8; 128]>> = (0..photos).map(|_| (0..rows).map(|_| std::array::from_fn(|_| { r = r.wrapping_mul(747796405).wrapping_add(2891336453); ((r >> 24) as u8) >> 2 })).collect()).collect();
        let t = Instant::now();
        let near = Near::new(g, &all).unwrap();
        println!("check: {photos} photos with {rows}: sent in {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
        let pairs: Vec<(usize, usize)> = (0..photos).flat_map(|a| (a + 1..photos).map(move |b| (a, b))).collect();
        for n in sizes {
            let _ = near.votes(&pairs[..n.min(pairs.len())], 0.8);
            let t = Instant::now();
            for _ in 0..3 { if near.votes(&pairs[..n.min(pairs.len())], 0.8).is_err() { println!("check: {n} pairs are too many"); return; } }
            let took = t.elapsed().as_secs_f64() / 3.0;
            println!("check: {rows} details, {n} pairs a job: {:.1} ms, {:.0} billion a second", took * 1e3, n.min(pairs.len()) as f64 * (rows * rows * 128) as f64 / took / 1e9);
        }
    }
}
fn half(v: f32) -> u16 {
    if v == 0.0 { return 0; }
    let b = v.to_bits();
    ((((b >> 23) & 255) as i32 - 112) as u16) << 10 | ((b >> 13) & 1023) as u16
}
