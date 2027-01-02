// Nearest neighbors of byte descriptors for many pairs of photos in one job. The sums run in
// whole numbers small enough to be exact in f32, so the answer is the processor's.
//
// tile: one workgroup takes 64 rows of photo A and streams all of photo B past them, 64 at a
// time. Apple's chips use near.metal for this step. columns: joins what the workgroups of a
// pair found for each column. settle: keeps what is nearest both ways and clearly so.
struct Pair {
  a: u32, na: u32, b: u32, nb: u32, // first row and rows of both photos in `words`
  rows: u32, cols: u32, parts: u32, // where its records start
  blocks: u32,                      // of 64 rows of A
};
@group(0) @binding(0) var<storage, read> pairs: array<Pair>;
@group(0) @binding(1) var<storage, read> work: array<vec2<u32>>; // pair, block of 64
@group(0) @binding(2) var<storage, read> words: array<vec4<u32>>; // 8 a row
@group(0) @binding(3) var<storage, read> norms: array<f32>;
@group(0) @binding(4) var<storage, read_write> rows: array<vec4<u32>>;  // best, its distance, the next one's
@group(0) @binding(5) var<storage, read_write> parts: array<vec4<u32>>;
@group(0) @binding(6) var<storage, read_write> cols: array<vec4<u32>>;
@group(0) @binding(7) var<storage, read_write> out: array<atomic<u32>>;
struct Rule { ratio2: f32, count: u32 };
@group(0) @binding(8) var<uniform> rule: Rule;

const NONE = 0xffffffffu;
const FAR = 3.4e38;
struct Two { at: u32, d: f32, e: f32 };
fn join(x: Two, y: Two) -> Two {
  let won = y.d < x.d || (y.d == x.d && y.at < x.at);
  return Two(select(x.at, y.at, won), min(x.d, y.d), min(min(x.e, y.e), max(x.d, y.d)));
}
fn pack(t: Two) -> vec4<u32> { return vec4<u32>(t.at, bitcast<u32>(t.d), bitcast<u32>(t.e), 0u); }
fn unpack(v: vec4<u32>) -> Two { return Two(v.x, bitcast<f32>(v.y), bitcast<f32>(v.z)); }

// Products: [0, 256) 64 rows of A, [256, 512) of B, 16 numbers of each. Then records.
var<workgroup> sh: array<vec4<f32>, 1024>;
fn keep(at: u32, t: Two) { sh[at] = vec4<f32>(select(f32(t.at), -1.0, t.at == NONE), t.d, t.e, 0.0); }
fn held(at: u32) -> Two { let v = sh[at]; return Two(select(NONE, u32(max(v.x, 0.0)), v.x >= 0.0), v.y, v.z); }

@compute @workgroup_size(16, 16)
fn tile(@builtin(local_invocation_id) id: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>) {
  let w = work[wid.x];
  let p = pairs[w.x];
  let tx = id.x;
  let ty = id.y;
  let t = ty * 16u + tx;
  let row0 = w.y * 64u;
  var run = Two(NONE, FAR, FAR);
  let row = t / 4u;
  let word = t % 4u;
  for (var b0 = 0u; b0 < p.nb; b0 += 64u) {
    var s0 = vec4<f32>(0.0);
    var s1 = vec4<f32>(0.0);
    var s2 = vec4<f32>(0.0);
    var s3 = vec4<f32>(0.0);
    for (var k = 0u; k < 8u; k++) {
      var x = vec4<f32>(0.0);
      var y = vec4<f32>(0.0);
      if (row0 + row < p.na) { x = vec4<f32>(unpack4xU8(words[(p.a + row0 + row) * 8u + k][word])); }
      if (b0 + row < p.nb) { y = vec4<f32>(unpack4xU8(words[(p.b + b0 + row) * 8u + k][word])); }
      sh[t] = x;
      sh[256u + t] = y;
      workgroupBarrier();
      for (var q = 0u; q < 4u; q++) {
        let y0 = sh[256u + tx * 4u + q];
        let y1 = sh[256u + (tx + 16u) * 4u + q];
        let y2 = sh[256u + (tx + 32u) * 4u + q];
        let y3 = sh[256u + (tx + 48u) * 4u + q];
        let x0 = sh[ty * 4u + q];
        let x1 = sh[(ty + 16u) * 4u + q];
        let x2 = sh[(ty + 32u) * 4u + q];
        let x3 = sh[(ty + 48u) * 4u + q];
        s0 += vec4<f32>(dot(x0, y0), dot(x0, y1), dot(x0, y2), dot(x0, y3));
        s1 += vec4<f32>(dot(x1, y0), dot(x1, y1), dot(x1, y2), dot(x1, y3));
        s2 += vec4<f32>(dot(x2, y0), dot(x2, y1), dot(x2, y2), dot(x2, y3));
        s3 += vec4<f32>(dot(x3, y0), dot(x3, y1), dot(x3, y2), dot(x3, y3));
      }
      workgroupBarrier();
    }
    var s = array<vec4<f32>, 4>(s0, s1, s2, s3);
    // Each thread's four columns of a row, then a row's sixteen threads.
    for (var r = 0u; r < 4u; r++) {
      var two = Two(NONE, FAR, FAR);
      let i = ty + 16u * r;
      for (var c = 0u; c < 4u; c++) {
        let j = b0 + tx + 16u * c;
        if (j < p.nb && row0 + i < p.na) { two = join(two, Two(j, norms[p.a + row0 + i] + norms[p.b + j] - 2.0 * s[r][c], FAR)); }
      }
      keep(i * 16u + tx, two);
    }
    workgroupBarrier();
    if (t < 64u) { for (var q = 0u; q < 16u; q++) { run = join(run, held(t * 16u + q)); } }
    workgroupBarrier();
    for (var c = 0u; c < 4u; c++) {
      var two = Two(NONE, FAR, FAR);
      let j = tx + 16u * c;
      for (var r = 0u; r < 4u; r++) {
        let i = row0 + ty + 16u * r;
        if (i < p.na && b0 + j < p.nb) { two = join(two, Two(i, norms[p.a + i] + norms[p.b + b0 + j] - 2.0 * s[r][c], FAR)); }
      }
      keep(j * 16u + ty, two);
    }
    workgroupBarrier();
    if (t < 64u && b0 + t < p.nb) {
      var two = Two(NONE, FAR, FAR);
      for (var q = 0u; q < 16u; q++) { two = join(two, held(t * 16u + q)); }
      parts[p.parts + w.y * p.nb + b0 + t] = pack(two);
    }
    workgroupBarrier();
  }
  if (t < 64u && row0 + t < p.na) { rows[p.rows + row0 + t] = pack(run); }
}

@compute @workgroup_size(64)
fn columns(@builtin(local_invocation_id) id: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>) {
  let w = work[wid.x];
  let p = pairs[w.x];
  let j = w.y * 64u + id.x;
  if (j >= p.nb) { return; }
  var two = Two(NONE, FAR, FAR);
  for (var k = 0u; k < p.blocks; k++) { two = join(two, unpack(parts[p.parts + k * p.nb + j])); }
  cols[p.cols + j] = pack(two);
}

@compute @workgroup_size(64)
fn settle(@builtin(local_invocation_id) id: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>) {
  let w = work[wid.x];
  let p = pairs[w.x];
  let i = w.y * 64u + id.x;
  if (i >= p.na) { return; }
  let x = unpack(rows[p.rows + i]);
  var found = false;
  if (x.at < p.nb && x.d < rule.ratio2 * x.e) {
    let y = unpack(cols[p.cols + x.at]);
    found = y.at == i && y.d < rule.ratio2 * y.e;
  }
  if (rule.count == 1u) {
    if (found) { atomicAdd(&out[w.x], 1u); }
  } else {
    atomicStore(&out[p.rows + i], select(NONE, x.at, found));
  }
}
