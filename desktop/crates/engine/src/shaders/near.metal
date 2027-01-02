// The `tile` step of near.wgsl for Apple's own graphics chips, with their matrix instructions.
// Four groups of 32 threads each multiply 32 rows of A with 32 of B.
#include <metal_stdlib>
#include <metal_simdgroup_matrix>
using namespace metal;
struct Pair { uint a, na, b, nb, rows, cols, parts, blocks; };
struct Two { uint at; float d, e; };
constant uint NONE = 0xffffffffu;
constant float FAR = 3.4e38f;
static Two with(Two x, uint at, float d) {
  // In rising order of `at`, so the first of equals stays.
  if (d < x.d) { return {at, d, x.d}; }
  return {x.at, x.d, min(x.e, d)};
}
static uint4 pack(Two t) { return uint4(t.at, as_type<uint>(t.d), as_type<uint>(t.e), 0u); }

kernel void tile(device const Pair* pairs [[buffer(0)]], device const uint2* work [[buffer(1)]], device const uchar4* bytes [[buffer(2)]],
                 device const float* norms [[buffer(3)]], device uint4* rows [[buffer(4)]], device uint4* parts [[buffer(5)]],
                 uint wid [[threadgroup_position_in_grid]], uint t [[thread_index_in_threadgroup]], uint sg [[simdgroup_index_in_threadgroup]]) {
  threadgroup float x[64 * 16];
  threadgroup float y[64 * 16];
  threadgroup float s[64 * 64];
  const uint2 w = work[wid];
  const Pair p = pairs[w.x];
  const uint row0 = w.y * 64;
  const uint r0 = (sg & 1) * 32, c0 = (sg >> 1) * 32;
  const uint line = t & 63;
  Two run = {NONE, FAR, FAR};
  for (uint b0 = 0; b0 < p.nb; b0 += 64) {
    simdgroup_float8x8 m[4][4];
    for (uint i = 0; i < 4; i++) for (uint j = 0; j < 4; j++) m[i][j] = simdgroup_float8x8(0.0f);
    for (uint k = 0; k < 32; k += 4) {
      // 128 threads: 64 lines of each photo, 16 numbers a line.
      const bool left = t < 64;
      const uint n = left ? p.na : p.nb, at = (left ? row0 : b0) + line, first = left ? p.a : p.b;
      threadgroup float* to = (left ? x : y) + line * 16;
      for (uint q = 0; q < 4; q++) {
        const float4 v = at < n ? float4(bytes[(first + at) * 32 + k + q]) : float4(0.0f);
        to[q * 4] = v.x; to[q * 4 + 1] = v.y; to[q * 4 + 2] = v.z; to[q * 4 + 3] = v.w;
      }
      threadgroup_barrier(mem_flags::mem_threadgroup);
      for (uint h = 0; h < 16; h += 8) {
        simdgroup_float8x8 a[4], b[4];
        for (uint i = 0; i < 4; i++) {
          simdgroup_load(a[i], x + (r0 + i * 8) * 16 + h, 16);
          simdgroup_load(b[i], y + (c0 + i * 8) * 16 + h, 16, ulong2(0), true);
        }
        for (uint i = 0; i < 4; i++) for (uint j = 0; j < 4; j++) simdgroup_multiply_accumulate(m[i][j], a[i], b[j], m[i][j]);
      }
      threadgroup_barrier(mem_flags::mem_threadgroup);
    }
    for (uint i = 0; i < 4; i++) for (uint j = 0; j < 4; j++) simdgroup_store(m[i][j], s + (r0 + i * 8) * 64 + c0 + j * 8, 64);
    threadgroup_barrier(mem_flags::mem_threadgroup);
    if (t < 64) {
      if (row0 + line < p.na) {
        const float own = norms[p.a + row0 + line];
        const uint n = min(64u, p.nb - b0);
        for (uint j = 0; j < n; j++) run = with(run, b0 + j, own + norms[p.b + b0 + j] - 2.0f * s[line * 64 + j]);
      }
    } else if (b0 + line < p.nb) {
      const float own = norms[p.b + b0 + line];
      const uint n = min(64u, p.na - row0);
      Two two = {NONE, FAR, FAR};
      for (uint i = 0; i < n; i++) two = with(two, row0 + i, own + norms[p.a + row0 + i] - 2.0f * s[i * 64 + line]);
      parts[p.parts + w.y * p.nb + b0 + line] = pack(two);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
  }
  if (t < 64 && row0 + line < p.na) rows[p.rows + row0 + line] = pack(run);
}
