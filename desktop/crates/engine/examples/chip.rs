//! Development only: how fast the chip multiplies, and forms of the comparing step.
use roundabout_engine::gpu::{wgpu, Gpu, Stamps};
use std::time::Instant;
const HEAD: &str = r#"
#include <metal_stdlib>
#include <metal_simdgroup_matrix>
using namespace metal;
"#;
fn main() {
    let g = Gpu::open(true).unwrap();
    println!("{:?}", g.card());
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
    for (name, code, threads, groups, ops) in list {
        let Some(pipe) = maker.native("tile", &code, threads, 5) else { println!("no native programs here"); return };
        let mut best = f64::MAX;
        for _ in 0..4 {
            let stamps = Stamps::new(&g);
            let mut e = g.encoder();
            g.pass(&mut e, &pipe, &[(0, b.as_entire_binding()), (1, f.as_entire_binding()), (2, h.as_entire_binding()), (3, f.as_entire_binding()), (4, out.as_entire_binding())], (groups, 1));
            let t = Instant::now();
            let ok = g.read(e, &stamps, &[(&out, 0, 64)]).is_ok();
            if ok { best = best.min(t.elapsed().as_secs_f64()); }
        }
        println!("check: {name}: {:.0} billion multiply-adds a second ({:.1} ms)", groups as f64 * ops / best / 1e9, best * 1e3);
    }
}
fn half(v: f32) -> u16 {
    if v == 0.0 { return 0; }
    let b = v.to_bits();
    ((((b >> 23) & 255) as i32 - 112) as u16) << 10 | ((b >> 13) & 1023) as u16
}
