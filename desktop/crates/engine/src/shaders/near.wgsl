// Which details of many pairs of photos belong together, in one job. The sums run in whole
// numbers small enough to be exact in f32, so the answer is the processor's.
//
// nearest: one workgroup takes 64 rows of photo A past all of photo B. Every thread reads
// what it multiplies straight from memory, 4 rows with 8, and waits for nobody: on Apple's
// chips that is several times as fast as sharing rows through workgroup memory. settle: a
// row that clearly has one nearest is checked the other way around, against all of photo A.
struct Pair {
  a: u32, na: u32, b: u32, nb: u32, // first row and rows of both photos in `words`
  rows: u32,                        // where its records start
};
@group(0) @binding(0) var<storage, read> pairs: array<Pair>;
@group(0) @binding(1) var<storage, read> work: array<vec2<u32>>; // pair, block of 64 rows
@group(0) @binding(2) var<storage, read> words: array<vec4<u32>>; // 8 a row
@group(0) @binding(3) var<storage, read> norms: array<f32>;
@group(0) @binding(4) var<storage, read_write> rows: array<vec2<u32>>; // nearest and its distance
@group(0) @binding(5) var<storage, read_write> out: array<atomic<u32>>;
struct Rule { ratio2: f32, count: u32 };
@group(0) @binding(6) var<uniform> rule: Rule;

const NONE = 0xffffffffu;
const FAR = 3.4e38;

// What a thread found for its four rows: nearest, its distance and the next one's.
var<workgroup> found: array<array<vec4<f32>, 4>, 64>;

struct Best { at: vec4<u32>, d: vec4<f32>, e: vec4<f32> };
fn join(x: Best, at: vec4<u32>, d: vec4<f32>) -> Best {
  let won = d < x.d;
  return Best(select(x.at, at, won), select(x.d, d, won), select(min(x.e, d), x.d, won));
}

@compute @workgroup_size(64)
fn nearest(@builtin(local_invocation_index) t: u32, @builtin(workgroup_id) wid: vec3<u32>) {
  let w = work[wid.x];
  let p = pairs[w.x];
  let ty = t / 4u;
  let tx = t % 4u;
  let a = p.a + w.y * 64u + ty * 4u;
  var best = Best(vec4<u32>(NONE), vec4<f32>(FAR), vec4<f32>(FAR));
  let own = vec4<f32>(norms[a], norms[a + 1u], norms[a + 2u], norms[a + 3u]);
  for (var j = tx * 8u; j < p.nb; j += 32u) {
    let b = p.b + j;
    var s0 = vec4<f32>(0.0); var s1 = vec4<f32>(0.0); var s2 = vec4<f32>(0.0); var s3 = vec4<f32>(0.0);
    var r0 = vec4<f32>(0.0); var r1 = vec4<f32>(0.0); var r2 = vec4<f32>(0.0); var r3 = vec4<f32>(0.0);
    for (var k = 0u; k < 32u; k++) {
      let at = k >> 2u;
      let c = k & 3u;
      let a0 = vec4<f32>(unpack4xU8(words[a * 8u + at][c]));
      let a1 = vec4<f32>(unpack4xU8(words[a * 8u + 8u + at][c]));
      let a2 = vec4<f32>(unpack4xU8(words[a * 8u + 16u + at][c]));
      let a3 = vec4<f32>(unpack4xU8(words[a * 8u + 24u + at][c]));
      let b0 = vec4<f32>(unpack4xU8(words[b * 8u + at][c]));
      let b1 = vec4<f32>(unpack4xU8(words[b * 8u + 8u + at][c]));
      let b2 = vec4<f32>(unpack4xU8(words[b * 8u + 16u + at][c]));
      let b3 = vec4<f32>(unpack4xU8(words[b * 8u + 24u + at][c]));
      let b4 = vec4<f32>(unpack4xU8(words[b * 8u + 32u + at][c]));
      let b5 = vec4<f32>(unpack4xU8(words[b * 8u + 40u + at][c]));
      let b6 = vec4<f32>(unpack4xU8(words[b * 8u + 48u + at][c]));
      let b7 = vec4<f32>(unpack4xU8(words[b * 8u + 56u + at][c]));
      s0 += vec4<f32>(dot(a0, b0), dot(a0, b1), dot(a0, b2), dot(a0, b3));
      s1 += vec4<f32>(dot(a1, b0), dot(a1, b1), dot(a1, b2), dot(a1, b3));
      s2 += vec4<f32>(dot(a2, b0), dot(a2, b1), dot(a2, b2), dot(a2, b3));
      s3 += vec4<f32>(dot(a3, b0), dot(a3, b1), dot(a3, b2), dot(a3, b3));
      r0 += vec4<f32>(dot(a0, b4), dot(a0, b5), dot(a0, b6), dot(a0, b7));
      r1 += vec4<f32>(dot(a1, b4), dot(a1, b5), dot(a1, b6), dot(a1, b7));
      r2 += vec4<f32>(dot(a2, b4), dot(a2, b5), dot(a2, b6), dot(a2, b7));
      r3 += vec4<f32>(dot(a3, b4), dot(a3, b5), dot(a3, b6), dot(a3, b7));
    }
    // The four rows side by side, one of B after the other.
    for (var q = 0u; q < 4u; q++) {
      if (j + q < p.nb) { best = join(best, vec4<u32>(j + q), own + norms[b + q] - 2.0 * vec4<f32>(s0[q], s1[q], s2[q], s3[q])); }
    }
    for (var q = 0u; q < 4u; q++) {
      if (j + 4u + q < p.nb) { best = join(best, vec4<u32>(j + 4u + q), own + norms[b + 4u + q] - 2.0 * vec4<f32>(r0[q], r1[q], r2[q], r3[q])); }
    }
  }
  for (var r = 0u; r < 4u; r++) { found[t][r] = vec4<f32>(select(f32(best.at[r]), -1.0, best.at[r] == NONE), best.d[r], best.e[r], 0.0); }
  workgroupBarrier();
  if (t < 16u) {
    for (var r = 0u; r < 4u; r++) {
      var v = found[t * 4u][r];
      for (var q = 1u; q < 4u; q++) {
        let o = found[t * 4u + q][r];
        if (o.y < v.y) { v = vec4<f32>(o.x, o.y, min(v.y, o.z), 0.0); } else { v.z = min(v.z, o.y); }
      }
      let i = w.y * 64u + t * 4u + r;
      // Two alike are never clearly apart, whichever came first.
      if (i < p.na) { rows[p.rows + i] = vec2<u32>(select(NONE, u32(max(v.x, 0.0)), v.x >= 0.0 && v.y < rule.ratio2 * v.z), bitcast<u32>(v.y)); }
    }
  }
}

var<workgroup> list: array<u32, 64>; // rows of the block that have one clearly nearest
var<workgroup> many: atomic<u32>;
var<workgroup> all: u32;
var<workgroup> next: array<vec4<f32>, 64>;

@compute @workgroup_size(64)
fn settle(@builtin(local_invocation_index) t: u32, @builtin(workgroup_id) wid: vec3<u32>) {
  let w = work[wid.x];
  let p = pairs[w.x];
  let row0 = w.y * 64u;
  if (row0 + t < p.na) {
    if (rows[p.rows + row0 + t].x != NONE) { list[atomicAdd(&many, 1u)] = row0 + t; }
    else if (rule.count == 0u) { atomicStore(&out[p.rows + row0 + t], NONE); }
  }
  workgroupBarrier();
  if (t == 0u) { all = atomicLoad(&many); }
  let n = workgroupUniformLoad(&all);
  for (var g = 0u; g < n; g += 4u) {
    // Up to four of them against all of A, which the threads share out.
    var i: vec4<u32>; var j: vec4<u32>; var d: vec4<f32>;
    for (var q = 0u; q < 4u; q++) {
      i[q] = list[min(g + q, n - 1u)];
      let r = rows[p.rows + i[q]];
      j[q] = p.b + r.x;
      d[q] = bitcast<f32>(r.y);
    }
    let own = vec4<f32>(norms[j.x], norms[j.y], norms[j.z], norms[j.w]);
    var least = vec4<f32>(FAR);
    for (var k = t * 4u; k < p.na; k += 256u) {
      let a = p.a + k;
      var s0 = vec4<f32>(0.0); var s1 = vec4<f32>(0.0); var s2 = vec4<f32>(0.0); var s3 = vec4<f32>(0.0);
      for (var h = 0u; h < 32u; h++) {
        let at = h >> 2u;
        let c = h & 3u;
        let x = vec4<f32>(unpack4xU8(words[j.x * 8u + at][c]));
        let y = vec4<f32>(unpack4xU8(words[j.y * 8u + at][c]));
        let z = vec4<f32>(unpack4xU8(words[j.z * 8u + at][c]));
        let v = vec4<f32>(unpack4xU8(words[j.w * 8u + at][c]));
        let a0 = vec4<f32>(unpack4xU8(words[a * 8u + at][c]));
        let a1 = vec4<f32>(unpack4xU8(words[a * 8u + 8u + at][c]));
        let a2 = vec4<f32>(unpack4xU8(words[a * 8u + 16u + at][c]));
        let a3 = vec4<f32>(unpack4xU8(words[a * 8u + 24u + at][c]));
        s0 += vec4<f32>(dot(a0, x), dot(a0, y), dot(a0, z), dot(a0, v));
        s1 += vec4<f32>(dot(a1, x), dot(a1, y), dot(a1, z), dot(a1, v));
        s2 += vec4<f32>(dot(a2, x), dot(a2, y), dot(a2, z), dot(a2, v));
        s3 += vec4<f32>(dot(a3, x), dot(a3, y), dot(a3, z), dot(a3, v));
      }
      least = min(least, select(own + norms[a] - 2.0 * s0, vec4<f32>(FAR), vec4<u32>(k) == i));
      if (k + 1u < p.na) { least = min(least, select(own + norms[a + 1u] - 2.0 * s1, vec4<f32>(FAR), vec4<u32>(k + 1u) == i)); }
      if (k + 2u < p.na) { least = min(least, select(own + norms[a + 2u] - 2.0 * s2, vec4<f32>(FAR), vec4<u32>(k + 2u) == i)); }
      if (k + 3u < p.na) { least = min(least, select(own + norms[a + 3u] - 2.0 * s3, vec4<f32>(FAR), vec4<u32>(k + 3u) == i)); }
    }
    next[t] = least;
    workgroupBarrier();
    if (t < 4u && g + t < n) {
      var e = FAR;
      for (var q = 0u; q < 64u; q++) { e = min(e, next[q][t]); }
      let good = d[t] < rule.ratio2 * e;
      if (rule.count == 1u) {
        if (good) { atomicAdd(&out[w.x], 1u); }
      } else {
        atomicStore(&out[p.rows + i[t]], select(NONE, j[t] - p.b, good));
      }
    }
    workgroupBarrier();
  }
}
