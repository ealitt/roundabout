// How two photos stand to each other, for many pairs in one job: the five-point method inside
// a random search, then least squares on the best answer. One workgroup takes one pair.
//
// Ported from csrc/twoview.cu and csrc/mat.h of FlashSfM (github.com/harryzhangzhx/FlashSfM,
// Copyright 2026 Hao Xuan Zhang, Zhengbo Zou, Apache License 2.0; see ../flash/LICENSE-APACHE).
// Changed: WGSL in place of CUDA, each answer is judged as soon as it is found, sums over
// threads without atomics, and the bend of the lens is part of the job.
struct Job {
  first: u32, n: u32, // matches in `points`
  seed: u32, tries: u32, // in all, and rounds of least squares << 16
  f: f32, bend1: f32, bend2: f32, gate: f32, // gate: squared, over the focal length
};
@group(0) @binding(0) var<storage, read> jobs: array<Job>;
@group(0) @binding(1) var<storage, read> points: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> out: array<vec4<f32>>; // 4 a job: three rows of (turn | way), then count, angle, score
struct Rule { start: u32 };
@group(0) @binding(3) var<uniform> rule: Rule;

const T = 128u;
var<workgroup> some: array<vec4<f32>, 256>;
var<workgroup> lanes: array<f32, 2560>; // 20 for each thread
var<workgroup> best_e: array<f32, 9>;
var<workgroup> turn: mat3x3<f32>; // its columns are the rows of the turn
var<workgroup> way: vec3<f32>;
var<workgroup> found: u32;

var<private> job: Job;
fn load(i: u32) -> vec4<f32> {
  let p = points[job.first + i];
  let s1 = 1.0 / ((1.0 + job.bend1 * dot(p.xy, p.xy)) * job.f);
  let s2 = 1.0 / ((1.0 + job.bend2 * dot(p.zw, p.zw)) * job.f);
  return vec4<f32>(p.xy * s1, p.zw * s2);
}
var<private> state: u32;
fn random(n: u32) -> u32 {
  state = state * 747796405u + 2891336453u;
  let w = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
  return ((w >> 22u) ^ w) % n;
}

alias E9 = array<f32, 9>;
fn off(e: ptr<function, E9>, v: vec4<f32>) -> f32 {
  let l0 = (*e)[0] * v.x + (*e)[1] * v.y + (*e)[2];
  let l1 = (*e)[3] * v.x + (*e)[4] * v.y + (*e)[5];
  let l2 = (*e)[6] * v.x + (*e)[7] * v.y + (*e)[8];
  let m0 = (*e)[0] * v.z + (*e)[3] * v.w + (*e)[6];
  let m1 = (*e)[1] * v.z + (*e)[4] * v.w + (*e)[7];
  let r = v.z * l0 + v.w * l1 + l2;
  return r * r / (l0 * l0 + l1 * l1 + m0 * m0 + m1 * m1 + 1e-20);
}

// ── The five-point method ───────────────────────────────────────────────────────
// Products of x, y, z, 1 as places in xx xy xz x yy yz y zz z 1, and those times x, y, z, 1
// in x3 y3 x2y xy2 x2z x2 y2z y2 xyz xy | xz2 xz x yz2 yz y z3 z2 z 1.
const Q2 = array<u32, 16>(0, 1, 2, 3, 1, 4, 5, 6, 2, 5, 7, 8, 3, 6, 8, 9);
const C3 = array<u32, 40>(0, 2, 4, 5, 2, 3, 8, 9, 4, 8, 10, 11, 5, 9, 11, 12, 3, 1, 6, 7, 8, 6, 13, 14, 9, 7, 14, 15, 10, 13, 16, 17, 11, 14, 17, 18, 12, 15, 18, 19);
const GI = array<u32, 9>(0, 1, 2, 1, 3, 4, 2, 4, 5);
var<private> e: array<vec4<f32>, 9>;
var<private> g: array<f32, 60>;
var<private> a: array<f32, 200>;
fn cube(row: u32, src: u32, l: vec4<f32>) {
  var c3 = C3;
  for (var i = 0u; i < 10u; i++) {
    for (var j = 0u; j < 4u; j++) { a[row * 20u + c3[i * 4u + j]] += g[src + i] * l[j]; }
  }
}
fn prepare(ix: array<u32, 5>) -> bool {
  var at = ix;
  var m: array<f32, 45>;
  for (var i = 0u; i < 5u; i++) {
    let v = load(at[i]);
    let y = vec3<f32>(v.zw, 1.0);
    let x = vec3<f32>(v.xy, 1.0);
    for (var k = 0u; k < 9u; k++) { m[i * 9u + k] = y[k / 3u] * x[k % 3u]; }
  }
  var place = array<u32, 9>(0, 1, 2, 3, 4, 5, 6, 7, 8);
  for (var k = 0u; k < 5u; k++) {
    var r0 = k;
    var c0 = k;
    var most = 0.0;
    for (var r = k; r < 5u; r++) {
      for (var c = k; c < 9u; c++) {
        let v = abs(m[r * 9u + c]);
        if (v > most) { most = v; r0 = r; c0 = c; }
      }
    }
    if (most < 1e-9) { return false; }
    for (var c = 0u; c < 9u; c++) { let t = m[k * 9u + c]; m[k * 9u + c] = m[r0 * 9u + c]; m[r0 * 9u + c] = t; }
    for (var r = 0u; r < 5u; r++) { let t = m[r * 9u + k]; m[r * 9u + k] = m[r * 9u + c0]; m[r * 9u + c0] = t; }
    let t = place[k]; place[k] = place[c0]; place[c0] = t;
    let d = 1.0 / m[k * 10u];
    for (var c = k; c < 9u; c++) { m[k * 9u + c] *= d; }
    for (var r = 0u; r < 5u; r++) {
      if (r == k) { continue; }
      let f = m[r * 9u + k];
      for (var c = k; c < 9u; c++) { m[r * 9u + c] -= f * m[k * 9u + c]; }
    }
  }
  for (var i = 0u; i < 9u; i++) { e[i] = vec4<f32>(0.0); }
  for (var n = 0u; n < 4u; n++) {
    for (var k = 0u; k < 5u; k++) { e[place[k]][n] = -m[k * 9u + 5u + n]; }
    e[place[5u + n]][n] = 1.0;
  }
  for (var n = 0u; n < 4u; n++) {
    for (var p = 0u; p < n; p++) {
      var d = 0.0;
      for (var i = 0u; i < 9u; i++) { d += e[i][n] * e[i][p]; }
      for (var i = 0u; i < 9u; i++) { e[i][n] -= d * e[i][p]; }
    }
    var d = 0.0;
    for (var i = 0u; i < 9u; i++) { d += e[i][n] * e[i][n]; }
    d = inverseSqrt(d);
    for (var i = 0u; i < 9u; i++) { e[i][n] *= d; }
  }
  // E Et E - trace(E Et) E / 2 = 0 and det E = 0
  var q2 = Q2;
  var gi = GI;
  for (var i = 0u; i < 60u; i++) { g[i] = 0.0; }
  for (var i = 0u; i < 200u; i++) { a[i] = 0.0; }
  for (var r = 0u; r < 3u; r++) {
    for (var c = r; c < 3u; c++) {
      let at = gi[r * 3u + c] * 10u;
      for (var k = 0u; k < 3u; k++) {
        for (var i = 0u; i < 4u; i++) { for (var j = 0u; j < 4u; j++) { g[at + q2[i * 4u + j]] += e[r * 3u + k][i] * e[c * 3u + k][j]; } }
      }
    }
  }
  for (var i = 0u; i < 10u; i++) {
    let half = 0.5 * (g[i] + g[30u + i] + g[50u + i]);
    g[i] -= half;
    g[30u + i] -= half;
    g[50u + i] -= half;
  }
  for (var r = 0u; r < 3u; r++) {
    for (var c = 0u; c < 3u; c++) { for (var k = 0u; k < 3u; k++) { cube(r * 3u + c, gi[r * 3u + k] * 10u, e[k * 3u + c]); } }
  }
  for (var k = 0u; k < 3u; k++) {
    let x = 3u + (k + 1u) % 3u;
    let y = 3u + (k + 2u) % 3u;
    for (var i = 0u; i < 10u; i++) { g[i] = 0.0; }
    for (var i = 0u; i < 4u; i++) { for (var j = 0u; j < 4u; j++) { g[q2[i * 4u + j]] += e[x][i] * e[y + 3u][j] - e[y][i] * e[x + 3u][j]; } }
    cube(9u, 0u, e[k]);
  }
  for (var k = 0u; k < 10u; k++) {
    var p = k;
    for (var r = k + 1u; r < 10u; r++) { if (abs(a[r * 20u + k]) > abs(a[p * 20u + k])) { p = r; } }
    if (abs(a[p * 20u + k]) < 1e-12) { return false; }
    let d = 1.0 / a[p * 20u + k];
    for (var c = k; c < 20u; c++) { let t = a[k * 20u + c]; a[k * 20u + c] = a[p * 20u + c] * d; if (p != k) { a[p * 20u + c] = t; } }
    for (var r = select(0u, k + 1u, k < 4u); r < 10u; r++) {
      if (r == k) { continue; }
      let f = a[r * 20u + k];
      for (var c = k; c < 20u; c++) { a[r * 20u + c] -= f * a[k * 20u + c]; }
    }
  }
  return true;
}
// Three rows that hold for (x, y, 1), each entry a polynomial in z.
var<private> b: array<f32, 45>;
var<private> p11: array<f32, 11>;
fn rows() {
  for (var i = 0u; i < 3u; i++) {
    let x = (4u + 2u * i) * 20u;
    let y = x + 20u;
    for (var v = 0u; v < 2u; v++) {
      let o = 10u + 3u * v;
      let t = i * 15u + v * 5u;
      b[t] = a[x + o + 2u];
      b[t + 1u] = a[x + o + 1u] - a[y + o + 2u];
      b[t + 2u] = a[x + o] - a[y + o + 1u];
      b[t + 3u] = -a[y + o];
      b[t + 4u] = 0.0;
    }
    let t = i * 15u + 10u;
    b[t] = a[x + 19u];
    b[t + 1u] = a[x + 18u] - a[y + 19u];
    b[t + 2u] = a[x + 17u] - a[y + 18u];
    b[t + 3u] = a[x + 16u] - a[y + 17u];
    b[t + 4u] = -a[y + 16u];
  }
  for (var i = 0u; i < 11u; i++) { p11[i] = 0.0; }
  for (var k = 0u; k < 3u; k++) {
    let x = ((k + 1u) % 3u) * 15u;
    let y = ((k + 2u) % 3u) * 15u;
    var s: array<f32, 7>;
    for (var i = 0u; i < 4u; i++) { for (var j = 0u; j < 4u; j++) { s[i + j] += b[x + i] * b[y + 5u + j] - b[y + i] * b[x + 5u + j]; } }
    for (var i = 0u; i < 7u; i++) { for (var j = 0u; j < 5u; j++) { p11[i + j] += s[i] * b[k * 15u + 10u + j]; } }
  }
}
fn whole(z: f32) -> f32 {
  var v = p11[10];
  for (var i = 10u; i > 0u; i--) { v = v * z + p11[i - 1u]; }
  return v;
}
fn entry(at: u32, z: f32) -> f32 { return (((b[at + 4u] * z + b[at + 3u]) * z + b[at + 2u]) * z + b[at + 1u]) * z + b[at]; }
fn answer(z: f32, to: ptr<function, E9>) -> bool {
  var r: array<vec3<f32>, 3>;
  for (var u = 0u; u < 3u; u++) { r[u] = vec3<f32>(entry(u * 15u, z), entry(u * 15u + 5u, z), entry(u * 15u + 10u, z)); }
  let c0 = cross(r[0], r[1]);
  let c1 = cross(r[0], r[2]);
  let c2 = cross(r[1], r[2]);
  let n = vec3<f32>(dot(c0, c0), dot(c1, c1), dot(c2, c2));
  var c = c2;
  if (n.x > n.y && n.x > n.z) { c = c0; } else if (n.y > n.z) { c = c1; }
  if (abs(c.z) <= 1e-12) { return false; }
  let w = vec4<f32>(c.x / c.z, c.y / c.z, z, 1.0);
  var s = 0.0;
  for (var k = 0u; k < 9u; k++) { let v = dot(w, e[k]); (*to)[k] = v; s += v * v; }
  s = sqrt(2.0 / s);
  for (var k = 0u; k < 9u; k++) { (*to)[k] *= s; }
  return true;
}

// ── Turns ───────────────────────────────────────────────────────────────────────
// A turn is kept as its three rows.
fn upright(m: mat3x3<f32>) -> mat3x3<f32> {
  let x = normalize(m[0]);
  let y = normalize(m[1] - dot(x, m[1]) * x);
  return mat3x3<f32>(x, y, cross(x, y));
}
fn essential(r: mat3x3<f32>, t: vec3<f32>) -> E9 {
  let m = transpose(r);
  let c0 = cross(t, m[0]);
  let c1 = cross(t, m[1]);
  let c2 = cross(t, m[2]);
  return E9(c0.x, c1.x, c2.x, c0.y, c1.y, c2.y, c0.z, c1.z, c2.z);
}
fn rodrigues(w: vec3<f32>) -> mat3x3<f32> {
  let t2 = dot(w, w);
  let t = sqrt(t2);
  var s = 1.0 - t2 / 6.0;
  var c = 0.5 - t2 / 24.0;
  if (t > 1e-3) { s = sin(t) / t; c = (1.0 - cos(t)) / t2; }
  return mat3x3<f32>(
    vec3<f32>(1.0 - c * (w.y * w.y + w.z * w.z), c * w.x * w.y - s * w.z, c * w.x * w.z + s * w.y),
    vec3<f32>(c * w.x * w.y + s * w.z, 1.0 - c * (w.x * w.x + w.z * w.z), c * w.y * w.z - s * w.x),
    vec3<f32>(c * w.x * w.z - s * w.y, c * w.y * w.z + s * w.x, 1.0 - c * (w.x * w.x + w.y * w.y)));
}
// Rows of x times y, both as rows.
fn times(x: mat3x3<f32>, y: mat3x3<f32>) -> mat3x3<f32> { return mat3x3<f32>(y * x[0], y * x[1], y * x[2]); }

fn total(lane: u32) -> f32 {
  var s = 0.0;
  for (var i = 0u; i < T; i++) { s += lanes[i * 20u + lane]; }
  return s;
}

@compute @workgroup_size(128)
fn search(@builtin(local_invocation_index) id: u32, @builtin(workgroup_id) wid: vec3<u32>) {
  let at = rule.start + wid.x;
  job = jobs[at];
  let n = job.n;
  let few = min(n, 256u);
  for (var i = id; i < few; i += T) { some[i] = load(select(i * n / 256u, i, n <= 256u)); }
  workgroupBarrier();
  state = (job.seed * 2654435761u) ^ ((id * 40503u + 1u) * 2246822519u);
  var top = 0.0;
  var mine = E9();
  for (var h = id; h < (job.tries & 0xffffu); h += T) {
    // Five different ones.
    var ix: array<u32, 5>;
    for (var i = 0u; i < 5u; i++) {
      var k = random(n - i);
      var j = 0u;
      for (; j < i; j++) { if (k >= ix[j]) { k++; } else { break; } }
      for (var s = i; s > j; s--) { ix[s] = ix[s - 1u]; }
      ix[j] = k;
    }
    if (!prepare(ix)) { continue; }
    rows();
    // Real roots: where the sign changes along z = tan(angle), then halving.
    var z0 = 0.0;
    var f0 = 0.0;
    for (var i = 0u; i <= 48u; i++) {
      let angle = -1.5607963 + 3.1215926 * f32(i) / 48.0;
      let sn = sin(angle);
      let cs = cos(angle);
      var f = p11[10];
      var c = cs;
      for (var k = 10u; k > 0u; k--) { f = f * sn + p11[k - 1u] * c; c *= cs; }
      let z = sn / cs;
      if (i > 0u && (f > 0.0) != (f0 > 0.0)) {
        var lo = z0;
        var hi = z;
        let side = whole(lo) > 0.0;
        for (var s = 0u; s < 18u; s++) {
          let mid = 0.5 * (lo + hi);
          if ((whole(mid) > 0.0) == side) { lo = mid; } else { hi = mid; }
        }
        var one: E9;
        if (answer(0.5 * (lo + hi), &one)) {
          var score = 0.0;
          for (var k = 0u; k < few; k++) { score += max(0.0, 1.0 - off(&one, some[k]) / job.gate); }
          if (score > top) { top = score; mine = one; }
        }
      }
      z0 = z;
      f0 = f;
    }
  }
  lanes[id] = top;
  workgroupBarrier();
  var first = 0u;
  for (var i = 1u; i < T; i++) { if (lanes[i] > lanes[first]) { first = i; } }
  if (id == first) {
    found = select(0u, 1u, top > 0.0);
    for (var k = 0u; k < 9u; k++) { best_e[k] = mine[k]; }
  }
  workgroupBarrier();
  let any = found == 1u;
  // Horn's closed form: two turns and a direction, both ways.
  for (var k = 0u; k < 9u; k++) { mine[k] = best_e[k]; }
  let c0 = vec3<f32>(mine[0], mine[3], mine[6]);
  let c1 = vec3<f32>(mine[1], mine[4], mine[7]);
  let c2 = vec3<f32>(mine[2], mine[5], mine[8]);
  let k0 = cross(c0, c1);
  let k1 = cross(c1, c2);
  let k2 = cross(c2, c0);
  var big = k2;
  if (dot(k0, k0) > dot(k1, k1) && dot(k0, k0) > dot(k2, k2)) { big = k0; } else if (dot(k1, k1) > dot(k2, k2)) { big = k1; }
  let long = normalize(big) * sqrt(0.5 * (dot(c0, c0) + dot(c1, c1) + dot(c2, c2)));
  let d = dot(long, long);
  var turns: array<mat3x3<f32>, 2>;
  for (var s = 0u; s < 2u; s++) {
    let u = select(-long, long, s == 0u);
    turns[s] = upright(transpose(mat3x3<f32>((k1 - cross(u, c0)) / d, (k2 - cross(u, c1)) / d, (k0 - cross(u, c2)) / d)));
  }
  let dir = normalize(long);
  for (var k = 0u; k < 4u; k++) { lanes[id * 20u + k] = 0.0; }
  for (var i = id; i < n; i += T) {
    let v = load(i);
    if (off(&mine, v) > job.gate) { continue; }
    for (var k = 0u; k < 4u; k++) {
      let t = select(dir, -dir, (k & 1u) == 1u);
      let x = vec3<f32>(v.xy, 1.0) * turns[k >> 1u];
      let y = vec3<f32>(v.zw, 1.0);
      let xy = cross(x, y);
      if (dot(cross(y, t), xy) > 0.0 && dot(cross(x, t), xy) > 0.0) { lanes[id * 20u + k] += 1.0; }
    }
  }
  workgroupBarrier();
  if (id == 0u) {
    var c = 0u;
    var most = total(0u);
    for (var k = 1u; k < 4u; k++) { let s = total(k); if (s > most) { most = s; c = k; } }
    turn = turns[c >> 1u];
    way = select(dir, -dir, (c & 1u) == 1u);
  }
  workgroupBarrier();
  // Least squares on the turn and the direction; matches far off count less and less.
  let rounds = min(job.tries >> 16u, 12u);
  for (var it = 0u; it < rounds; it++) {
    let r = turn;
    let t = way;
    let u = normalize(cross(t, select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(t.x) < 0.6)));
    let w = cross(t, u);
    var now = essential(r, t);
    var de: array<E9, 5>;
    let m = transpose(r);
    for (var k = 0u; k < 3u; k++) {
      var axis = vec3<f32>(0.0);
      axis[k] = 1.0;
      de[k] = essential(transpose(mat3x3<f32>(cross(axis, m[0]), cross(axis, m[1]), cross(axis, m[2]))), t);
    }
    de[3] = essential(r, u);
    de[4] = essential(r, w);
    var l: array<f32, 20>;
    let far = job.gate * select(4.0, 16.0, it * 2u < rounds);
    for (var i = id; i < n; i += T) {
      let v = load(i);
      let l0 = now[0] * v.x + now[1] * v.y + now[2];
      let l1 = now[3] * v.x + now[4] * v.y + now[5];
      let l2 = now[6] * v.x + now[7] * v.y + now[8];
      let m0 = now[0] * v.z + now[3] * v.w + now[6];
      let m1 = now[1] * v.z + now[4] * v.w + now[7];
      let s = inverseSqrt(l0 * l0 + l1 * l1 + m0 * m0 + m1 * m1 + 1e-20);
      let x = (v.z * l0 + v.w * l1 + l2) * s;
      if (x * x > far) { continue; }
      let weight = 1.0 / (1.0 + x * x / (job.gate * 0.25)) / job.gate;
      var j: array<f32, 5>;
      for (var k = 0u; k < 5u; k++) {
        let a0 = de[k][0] * v.x + de[k][1] * v.y + de[k][2];
        let a1 = de[k][3] * v.x + de[k][4] * v.y + de[k][5];
        let a2 = de[k][6] * v.x + de[k][7] * v.y + de[k][8];
        let b0 = de[k][0] * v.z + de[k][3] * v.w + de[k][6];
        let b1 = de[k][1] * v.z + de[k][4] * v.w + de[k][7];
        j[k] = (v.z * a0 + v.w * a1 + a2) * s - x * s * s * (l0 * a0 + l1 * a1 + m0 * b0 + m1 * b1);
      }
      var c = 0u;
      for (var p = 0u; p < 5u; p++) { for (var o = 0u; o <= p; o++) { l[c] += weight * j[p] * j[o]; c++; } }
      for (var p = 0u; p < 5u; p++) { l[15u + p] += weight * j[p] * x; }
    }
    for (var k = 0u; k < 20u; k++) { lanes[id * 20u + k] = l[k]; }
    workgroupBarrier();
    // Each column by one thread, and then the small system by the first.
    if (id < 20u) { let s = total(id); l[0] = s; }
    workgroupBarrier();
    if (id < 20u) { lanes[id] = l[0]; }
    workgroupBarrier();
    if (id == 0u) {
      var x: array<array<f32, 5>, 5>;
      var y: array<f32, 5>;
      var c = 0u;
      for (var p = 0u; p < 5u; p++) { for (var o = 0u; o <= p; o++) { x[p][o] = lanes[c]; c++; } }
      for (var p = 0u; p < 5u; p++) { y[p] = -lanes[15u + p]; x[p][p] = x[p][p] * 1.0001 + 1e-6; }
      var good = true;
      for (var p = 0u; p < 5u; p++) {
        var s = x[p][p];
        for (var k = 0u; k < p; k++) { s -= x[p][k] * x[p][k] * x[k][k]; }
        if (!(s > 1e-20)) { good = false; break; }
        x[p][p] = s;
        for (var o = p + 1u; o < 5u; o++) {
          var v = x[o][p];
          for (var k = 0u; k < p; k++) { v -= x[o][k] * x[p][k] * x[k][k]; }
          x[o][p] = v / s;
        }
      }
      if (good) {
        for (var p = 0u; p < 5u; p++) { for (var k = 0u; k < p; k++) { y[p] -= x[p][k] * y[k]; } }
        for (var p = 0u; p < 5u; p++) { y[p] /= x[p][p]; }
        for (var p = 4i; p >= 0; p--) { for (var k = p + 1; k < 5; k++) { y[p] -= x[k][p] * y[k]; } }
        var size = 0.0;
        for (var p = 0u; p < 5u; p++) { size += y[p] * y[p]; }
        let k = select(1.0, 0.2 / sqrt(max(size, 1e-20)), size > 0.04);
        turn = upright(times(rodrigues(vec3<f32>(y[0], y[1], y[2]) * k), r));
        way = normalize(t + y[3] * k * u + y[4] * k * w);
      }
    }
    workgroupBarrier();
  }
  // How many agree in the end, how well, and at which angles.
  let r = turn;
  let t = way;
  var now = essential(r, t);
  var sums = vec3<f32>(0.0);
  for (var i = id; i < n; i += T) {
    let v = load(i);
    let s = off(&now, v);
    if (s >= job.gate) { continue; }
    let x = normalize(vec3<f32>(v.xy, 1.0) * r);
    let y = normalize(vec3<f32>(v.zw, 1.0));
    let xy = cross(x, y);
    let angle = asin(min(1.0, length(xy)));
    if ((dot(cross(y, t), xy) > 0.0 && dot(cross(x, t), xy) > 0.0) || angle <= 0.003) { sums += vec3<f32>(1.0, angle, 1.0 - s / job.gate); }
  }
  for (var k = 0u; k < 3u; k++) { lanes[id * 20u + k] = sums[k]; }
  workgroupBarrier();
  if (id == 0u) {
    let count = total(0u);
    for (var k = 0u; k < 3u; k++) { out[at * 4u + k] = vec4<f32>(r[k], t[k]); }
    out[at * 4u + 3u] = select(vec4<f32>(0.0), vec4<f32>(count, total(1u) / max(count, 1.0), total(2u), 1.0), any);
  }
}
