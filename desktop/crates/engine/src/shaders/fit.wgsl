// Fits all photos, points and lenses together, without leaving the graphics card: the
// equations of every photo pair with the points taken out, their solution, and the move.
//
// Ported from csrc/ba.cu and bundle_adjust in flashsfm/backend.py of FlashSfM
// (github.com/harryzhangzhx/FlashSfM, Copyright 2026 Hao Xuan Zhang, Zhengbo Zou, Apache
// License 2.0; see ../flash/LICENSE-APACHE). Changed: WGSL in place of CUDA and PyTorch; each
// block of the equations is summed by one thread from a list, so that no sums are shared; the
// full lens with three bends and its middle; and the equations are solved here as well.
struct Rule {
  n: u32, photos: u32, lenses: u32, tracks: u32,
  wide: u32,   // vec4s of a track in `v`
  free: u32,   // bits: which numbers of a lens move, and bit 8: the turns do
  chunks: u32, k: u32,
  damp: f32, s2: f32, pad0: f32, pad1: f32,
};
struct Ob { xy: vec2<f32>, photo: u32, track: u32 };
struct Photo { mid: vec2<f32>, size: f32, lens: u32, first: u32, count: u32, pad0: u32, pad1: u32 };
@group(0) @binding(0) var<uniform> p: Rule;
@group(0) @binding(1) var<storage, read> starts: array<u32>;
@group(0) @binding(2) var<storage, read> obs: array<Ob>;
@group(0) @binding(3) var<storage, read> photos: array<Photo>;
@group(0) @binding(4) var<storage, read> lists: array<u32>;
// Three rows a photo (turn | center), then two a lens: f, k1, dx, dy | k2, k3.
@group(0) @binding(5) var<storage, read> cams: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read> x: array<vec4<f32>>;
// For each observation twelve rows: its photo's six unknowns and its lens's six against the point.
@group(0) @binding(7) var<storage, read_write> w: array<vec4<f32>>;
// For each track: three rows (inverse | pull), its cost, and for each lens six sums of `w`.
@group(0) @binding(8) var<storage, read_write> v: array<vec4<f32>>;
@group(0) @binding(9) var<storage, read> blocks: array<vec4<u32>>;
@group(0) @binding(10) var<storage, read> links: array<vec2<u32>>;
// n rows of n, the right side, the weights, and the cost.
@group(0) @binding(11) var<storage, read_write> s: array<f32>;
@group(0) @binding(12) var<storage, read_write> sums: array<f32>;
@group(0) @binding(13) var<storage, read_write> a: array<f32>;
@group(0) @binding(14) var<storage, read_write> inverses: array<f32>;
@group(0) @binding(15) var<storage, read_write> go: array<f32>;
@group(0) @binding(16) var<storage, read_write> cams2: array<vec4<f32>>;
@group(0) @binding(17) var<storage, read_write> x2: array<vec4<f32>>;

// ── One observation ─────────────────────────────────────────────────────────────
var<private> e: vec2<f32>;
var<private> weight: f32;
var<private> rho: f32;
var<private> jp: array<vec3<f32>, 2>;       // by the point
var<private> jc: array<array<f32, 12>, 2>;  // by the photo's turn and center, then by the lens
fn see(o: u32) {
  let ob = obs[o];
  let ph = photos[ob.photo];
  let r0 = cams[ob.photo * 3u];
  let r1 = cams[ob.photo * 3u + 1u];
  let r2 = cams[ob.photo * 3u + 2u];
  let l0 = cams[p.photos * 3u + ph.lens * 2u];
  let l1 = cams[p.photos * 3u + ph.lens * 2u + 1u];
  let d = x[ob.track].xyz - vec3<f32>(r0.w, r1.w, r2.w);
  let q3 = vec3<f32>(dot(r0.xyz, d), dot(r1.xyz, d), dot(r2.xyz, d));
  e = vec2<f32>(0.0);
  weight = 0.0;
  rho = 8.0 * p.s2;
  jp = array<vec3<f32>, 2>();
  jc = array<array<f32, 12>, 2>();
  if (q3.z <= 1e-4) { return; }
  let f = l0.x * ph.size;
  let iz = 1.0 / q3.z;
  let uv = q3.xy * iz;
  let q = dot(uv, uv);
  let b = 1.0 + q * (l0.y + q * (l1.x + q * l1.y));
  let k = l0.y + q * (2.0 * l1.x + q * 3.0 * l1.y);
  e = f * b * uv + (ph.mid - ob.xy) + l0.zw * ph.size;
  let m = vec3<f32>(f * (b + 2.0 * k * uv.x * uv.x), f * 2.0 * k * uv.x * uv.y, f * (b + 2.0 * k * uv.y * uv.y));
  var g = array<vec3<f32>, 2>(vec3<f32>(m.x, m.y, -(m.x * uv.x + m.y * uv.y)) * iz, vec3<f32>(m.y, m.z, -(m.y * uv.x + m.z * uv.y)) * iz);
  let turns = f32((p.free >> 8u) & 1u);
  for (var i = 0u; i < 2u; i++) {
    let gi = g[i];
    let t = r0.xyz * gi.x + r1.xyz * gi.y + r2.xyz * gi.z;
    jp[i] = t;
    let c = cross(q3, gi) * turns;
    jc[i][0] = c.x;
    jc[i][1] = c.y;
    jc[i][2] = c.z;
    jc[i][3] = -t.x;
    jc[i][4] = -t.y;
    jc[i][5] = -t.z;
    var lens = array<f32, 6>(f * b * uv[i], f * q * uv[i], select(0.0, ph.size, i == 0u), select(0.0, ph.size, i == 1u), f * q * q * uv[i], f * q * q * q * uv[i]);
    for (var j = 0u; j < 6u; j++) { jc[i][6u + j] = lens[j] * f32((p.free >> j) & 1u); }
  }
  let t = dot(e, e) / p.s2;
  weight = 1.0 / (1.0 + t);
  rho = p.s2 * log(1.0 + t);
}

// ── The equations ───────────────────────────────────────────────────────────────
@compute @workgroup_size(32)
fn points(@builtin(global_invocation_id) id: vec3<u32>) {
  let t = id.x;
  if (t >= p.tracks) { return; }
  var m0 = vec3<f32>(0.0);
  var m1 = vec3<f32>(0.0);
  var m2 = vec3<f32>(0.0);
  var g = vec3<f32>(0.0);
  var cost = 0.0;
  let at = t * p.wide;
  for (var k = 4u; k < p.wide; k++) { v[at + k] = vec4<f32>(0.0); }
  for (var o = starts[t]; o < starts[t + 1u]; o++) {
    see(o);
    cost += rho;
    for (var i = 0u; i < 2u; i++) {
      let j = jp[i];
      m0 += weight * j.x * j;
      m1 += weight * j.y * j;
      m2 += weight * j.z * j;
      g += weight * e[i] * j;
    }
    let sum = at + 4u + photos[obs[o].photo].lens * 6u;
    for (var i = 0u; i < 12u; i++) {
      let r = vec4<f32>(weight * (jc[0][i] * jp[0] + jc[1][i] * jp[1]), 0.0);
      w[o * 12u + i] = r;
      if (i >= 6u) { v[sum + i - 6u] += r; }
    }
  }
  let tr = (m0.x + m1.y + m2.z) * 1e-6 + 1e-12;
  m0.x += m0.x * p.damp + tr;
  m1.y += m1.y * p.damp + tr;
  m2.z += m2.z * p.damp + tr;
  let c0 = cross(m1, m2);
  let c1 = cross(m2, m0);
  let c2 = cross(m0, m1);
  let d = 1.0 / dot(m0, c0);
  v[at] = vec4<f32>(c0 * d, g.x);
  v[at + 1u] = vec4<f32>(c1 * d, g.y);
  v[at + 2u] = vec4<f32>(c2 * d, g.z);
  v[at + 3u] = vec4<f32>(cost, 0.0, 0.0, 0.0);
}
fn inverse(t: u32, y: vec3<f32>) -> vec3<f32> {
  let at = t * p.wide;
  return vec3<f32>(dot(v[at].xyz, y), dot(v[at + 1u].xyz, y), dot(v[at + 2u].xyz, y));
}
fn pull(t: u32) -> vec3<f32> {
  let at = t * p.wide;
  return vec3<f32>(v[at].w, v[at + 1u].w, v[at + 2u].w);
}
// What two photos have in common through the points that both see.
@compute @workgroup_size(32)
fn shared_by(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) all: vec3<u32>) {
  let b = id.x + id.y * all.x * 32u;
  if (b >= p.k) { return; }
  let block = blocks[b];
  var m: array<f32, 36>;
  for (var c = block.z; c < block.z + block.w; c++) {
    let l = links[c];
    let t = obs[l.x].track;
    var u: array<vec3<f32>, 6>;
    for (var j = 0u; j < 6u; j++) { u[j] = w[l.y * 12u + j].xyz; }
    for (var i = 0u; i < 6u; i++) {
      let y = inverse(t, w[l.x * 12u + i].xyz);
      for (var j = 0u; j < 6u; j++) { m[i * 6u + j] -= dot(y, u[j]); }
    }
  }
  for (var i = 0u; i < 6u; i++) { for (var j = 0u; j < 6u; j++) { s[(block.x * 6u + i) * p.n + block.y * 6u + j] = m[i * 6u + j]; } }
}
// A photo's own part, and what it has in common with the lenses.
@compute @workgroup_size(32)
fn alone(@builtin(global_invocation_id) id: vec3<u32>) {
  let k = id.x;
  if (k >= p.photos) { return; }
  let ph = photos[k];
  var m: array<f32, 36>;
  var right: array<f32, 6>;
  for (var c = ph.first; c < ph.first + ph.count; c++) {
    let o = lists[c];
    see(o);
    let t = obs[o].track;
    let ig = inverse(t, pull(t));
    for (var i = 0u; i < 6u; i++) {
      let j0 = weight * jc[0][i];
      let j1 = weight * jc[1][i];
      right[i] += dot(w[o * 12u + i].xyz, ig) - j0 * e.x - j1 * e.y;
      for (var j = 0u; j <= i; j++) { m[i * 6u + j] += j0 * jc[0][j] + j1 * jc[1][j]; }
    }
  }
  for (var i = 0u; i < 6u; i++) {
    let row = k * 6u + i;
    for (var j = 0u; j <= i; j++) { s[row * p.n + k * 6u + j] += m[i * 6u + j]; }
    s[p.n * p.n + row] = right[i];
    s[(p.n + 1u) * p.n + row] = m[i * 7u];
  }
  for (var h = 0u; h < p.lenses; h++) {
    m = array<f32, 36>();
    for (var c = ph.first; c < ph.first + ph.count; c++) {
      let o = lists[c];
      let t = obs[o].track;
      let own = ph.lens == h;
      if (own) { see(o); }
      for (var i = 0u; i < 6u; i++) {
        let y = inverse(t, w[o * 12u + i].xyz);
        for (var j = 0u; j < 6u; j++) {
          var d = -dot(y, v[t * p.wide + 4u + h * 6u + j].xyz);
          if (own) { d += weight * (jc[0][6u + j] * jc[0][i] + jc[1][6u + j] * jc[1][i]); }
          m[j * 6u + i] += d;
        }
      }
    }
    for (var j = 0u; j < 6u; j++) { for (var i = 0u; i < 6u; i++) { s[(p.photos * 6u + h * 6u + j) * p.n + k * 6u + i] = m[j * 6u + i]; } }
  }
}
// Two lenses with each other: 64 tracks a thread, then the sum. 50 numbers each: the block,
// the right side, the weights, and the cost.
const PART = 50u;
@compute @workgroup_size(32)
fn lens_parts(@builtin(global_invocation_id) id: vec3<u32>) {
  let c = id.x;
  if (c >= p.chunks) { return; }
  for (var pair = 0u; pair < p.lenses * p.lenses; pair++) {
    let h = pair / p.lenses;
    let l = pair % p.lenses;
    if (l > h) { continue; }
    var m: array<f32, 50>;
    for (var t = c * 64u; t < min(c * 64u + 64u, p.tracks); t++) {
      let at = t * p.wide;
      let g = pull(t);
      for (var i = 0u; i < 6u; i++) {
        let y = inverse(t, v[at + 4u + h * 6u + i].xyz);
        for (var j = 0u; j < 6u; j++) { m[i * 6u + j] -= dot(y, v[at + 4u + l * 6u + j].xyz); }
        m[36u + i] += dot(y, g);
      }
      m[48] += v[at + 3u].x;
      if (h != l) { continue; }
      for (var o = starts[t]; o < starts[t + 1u]; o++) {
        if (photos[obs[o].photo].lens != h) { continue; }
        see(o);
        for (var i = 0u; i < 6u; i++) {
          let j0 = weight * jc[0][6u + i];
          let j1 = weight * jc[1][6u + i];
          m[36u + i] -= j0 * e.x + j1 * e.y;
          m[42u + i] += j0 * jc[0][6u + i] + j1 * jc[1][6u + i];
          for (var j = 0u; j < 6u; j++) { m[i * 6u + j] += j0 * jc[0][6u + j] + j1 * jc[1][6u + j]; }
        }
      }
    }
    for (var i = 0u; i < PART; i++) { sums[(pair * p.chunks + c) * PART + i] = m[i]; }
  }
}
@compute @workgroup_size(1)
fn lens_whole(@builtin(global_invocation_id) id: vec3<u32>) {
  let h = id.x / p.lenses;
  let l = id.x % p.lenses;
  if (l > h) { return; }
  var m: array<f32, 50>;
  for (var c = 0u; c < p.chunks; c++) { for (var i = 0u; i < PART; i++) { m[i] += sums[(id.x * p.chunks + c) * PART + i]; } }
  let first = p.photos * 6u;
  for (var i = 0u; i < 6u; i++) {
    for (var j = 0u; j < 6u; j++) { s[(first + h * 6u + i) * p.n + first + l * 6u + j] = m[i * 6u + j]; }
    if (h == l) {
      s[p.n * p.n + first + h * 6u + i] = m[36u + i];
      s[(p.n + 1u) * p.n + first + h * 6u + i] = m[42u + i];
    }
  }
  if (id.x == 0u) { s[(p.n + 2u) * p.n] = m[48]; }
}

// ── Solving them ────────────────────────────────────────────────────────────────
// Each unknown in its own measure, so that pixels and angles go together. What nothing
// depends on stays where it is.
fn measure(i: u32) -> f32 {
  let d = s[(p.n + 1u) * p.n + i];
  return select(0.0, inverseSqrt(max(d, 1e-20)), d > 1e-20);
}
@compute @workgroup_size(32)
fn prepare(@builtin(global_invocation_id) id: vec3<u32>) {
  let i = id.x;
  if (i > p.n) { return; }
  if (i == 0u) { a[(p.n + 1u) * p.n] = 0.0; }
  if (i == p.n) {
    for (var j = 0u; j < p.n; j++) { a[i * p.n + j] = s[i * p.n + j] * measure(j); }
    return;
  }
  let d = measure(i);
  for (var j = 0u; j < i; j++) { a[i * p.n + j] = s[i * p.n + j] * d * measure(j); }
  a[i * p.n + i] = select(1.0, s[i * p.n + i] * d * d + p.damp + 1e-6, d > 0.0);
}
const B = 32u;
var<workgroup> m: array<f32, 1024>;
var<workgroup> n32: array<f32, 1024>;
// A = L Lt, 32 columns at a time. First their top, and its inverse for the rest.
@compute @workgroup_size(32)
fn top(@builtin(local_invocation_index) r: u32) {
  let many = min(B, p.n - p.k);
  for (var c = 0u; c < B; c++) {
    var d = select(0.0, 1.0, c == r);
    if (r < many && c <= r) { d = a[(p.k + r) * p.n + p.k + c]; }
    m[r * B + c] = d;
  }
  workgroupBarrier();
  for (var j = 0u; j < B; j++) {
    if (r == j) {
      let d = m[j * 33u];
      if (!(d > 0.0)) { a[(p.n + 1u) * p.n] = 1.0; }
      m[j * 33u] = sqrt(max(d, 1e-12));
    }
    workgroupBarrier();
    if (r > j) { m[r * B + j] /= m[j * 33u]; }
    workgroupBarrier();
    if (r > j) { for (var c = j + 1u; c <= r; c++) { m[r * B + c] -= m[r * B + j] * m[c * B + j]; } }
    workgroupBarrier();
  }
  var y: array<f32, 32>;
  for (var i = 0u; i < B; i++) {
    var d = select(0.0, 1.0, i == r);
    for (var c = 0u; c < i; c++) { d -= m[i * B + c] * y[c]; }
    y[i] = d / m[i * 33u];
    inverses[(p.k / B) * 1024u + i * B + r] = y[i];
  }
  if (r < many) { for (var c = 0u; c <= r; c++) { a[(p.k + r) * p.n + p.k + c] = m[r * B + c]; } }
}
// Then the rows below.
@compute @workgroup_size(32)
fn below(@builtin(local_invocation_index) q: u32, @builtin(global_invocation_id) id: vec3<u32>) {
  for (var c = 0u; c < B; c++) { m[q * B + c] = inverses[(p.k / B) * 1024u + q * B + c]; }
  workgroupBarrier();
  let r = min(p.k + B, p.n) + id.x;
  let many = min(B, p.n - p.k);
  if (r > p.n) { return; }
  var y: array<f32, 32>;
  for (var c = 0u; c < many; c++) { y[c] = a[r * p.n + p.k + c]; }
  for (var c = 0u; c < many; c++) {
    var d = 0.0;
    for (var i = 0u; i <= c; i++) { d += y[i] * m[c * B + i]; }
    a[r * p.n + p.k + c] = d;
  }
}
// And what is left, in squares of 32.
@compute @workgroup_size(8, 8)
fn rest(@builtin(local_invocation_id) id: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>) {
  if (wid.x > wid.y) { return; }
  let r0 = p.k + B + wid.y * B;
  let c0 = p.k + B + wid.x * B;
  let t = id.y * 8u + id.x;
  for (var i = t; i < 1024u; i += 64u) {
    let r = i / B;
    let c = i % B;
    var x0 = 0.0;
    var x1 = 0.0;
    if (r0 + r <= p.n) { x0 = a[(r0 + r) * p.n + p.k + c]; }
    if (c0 + r < p.n) { x1 = a[(c0 + r) * p.n + p.k + c]; }
    m[i] = x0;
    n32[i] = x1;
  }
  workgroupBarrier();
  for (var i = 0u; i < 4u; i++) {
    for (var j = 0u; j < 4u; j++) {
      let r = id.y * 4u + i;
      let c = id.x * 4u + j;
      if (r0 + r > p.n || c0 + c >= p.n || c0 + c > r0 + r) { continue; }
      var d = 0.0;
      for (var k = 0u; k < B; k += 4u) {
        d += dot(vec4<f32>(m[r * B + k], m[r * B + k + 1u], m[r * B + k + 2u], m[r * B + k + 3u]), vec4<f32>(n32[c * B + k], n32[c * B + k + 1u], n32[c * B + k + 2u], n32[c * B + k + 3u]));
      }
      a[(r0 + r) * p.n + c0 + c] -= d;
    }
  }
}
// The last row now holds the right side on its way; from the last 32 back to the first.
@compute @workgroup_size(128)
fn back(@builtin(local_invocation_index) id: u32) {
  for (var i = id; i < p.n; i += 128u) { go[i] = a[p.n * p.n + i]; }
  storageBarrier();
  let all = (p.n + B - 1u) / B;
  for (var q = all; q > 0u; q--) {
    let k = (q - 1u) * B;
    let many = min(B, p.n - k);
    if (id < many) {
      var d = 0.0;
      for (var i = id; i < many; i++) { d += inverses[(q - 1u) * 1024u + i * B + id] * go[k + i]; }
      m[id] = d;
    }
    workgroupBarrier();
    if (id < many) { go[k + id] = m[id]; }
    for (var j = id; j < k; j += 128u) {
      var d = 0.0;
      for (var i = 0u; i < many; i++) { d += a[(k + i) * p.n + j] * m[i]; }
      go[j] -= d;
    }
    workgroupBarrier();
    storageBarrier();
  }
  for (var i = id; i < p.n; i += 128u) { go[i] *= measure(i); }
}

// ── The move ────────────────────────────────────────────────────────────────────
@compute @workgroup_size(32)
fn move_cams(@builtin(global_invocation_id) id: vec3<u32>) {
  let i = id.x;
  if (i < p.photos) {
    let d = i * 6u;
    let u = vec3<f32>(go[d], go[d + 1u], go[d + 2u]);
    let t2 = dot(u, u);
    let t = sqrt(t2);
    var f = 1.0 - t2 / 6.0;
    var g = 0.5 - t2 / 24.0;
    if (t > 1e-2) { f = sin(t) / t; g = (1.0 - cos(t)) / t2; }
    let r0 = cams[i * 3u];
    let r1 = cams[i * 3u + 1u];
    let r2 = cams[i * 3u + 2u];
    // Of each column c: c + f u x c + g u x (u x c), written as rows.
    let n0 = r0.xyz + f * (u.y * r2.xyz - u.z * r1.xyz) + g * (u.x * (u.x * r0.xyz + u.y * r1.xyz + u.z * r2.xyz) - t2 * r0.xyz);
    let n1 = r1.xyz + f * (u.z * r0.xyz - u.x * r2.xyz) + g * (u.y * (u.x * r0.xyz + u.y * r1.xyz + u.z * r2.xyz) - t2 * r1.xyz);
    let y0 = normalize(n0);
    let y1 = normalize(n1 - dot(y0, n1) * y0);
    cams2[i * 3u] = vec4<f32>(y0, r0.w + go[d + 3u]);
    cams2[i * 3u + 1u] = vec4<f32>(y1, r1.w + go[d + 4u]);
    cams2[i * 3u + 2u] = vec4<f32>(cross(y0, y1), r2.w + go[d + 5u]);
  }
  if (i < p.lenses) {
    let d = p.photos * 6u + i * 6u;
    let at = p.photos * 3u + i * 2u;
    let l = cams[at];
    cams2[at] = vec4<f32>(l.x * exp(clamp(go[d], -1.0, 1.0)), l.y + go[d + 1u], l.z + go[d + 2u], l.w + go[d + 3u]);
    cams2[at + 1u] = cams[at + 1u] + vec4<f32>(go[d + 4u], go[d + 5u], 0.0, 0.0);
  }
}
@compute @workgroup_size(32)
fn move_points(@builtin(global_invocation_id) id: vec3<u32>) {
  let t = id.x;
  if (t >= p.tracks) { return; }
  var g = pull(t);
  for (var o = starts[t]; o < starts[t + 1u]; o++) {
    let k = obs[o].photo;
    let l = p.photos * 6u + photos[k].lens * 6u;
    for (var i = 0u; i < 6u; i++) { g += w[o * 12u + i].xyz * go[k * 6u + i] + w[o * 12u + 6u + i].xyz * go[l + i]; }
  }
  x2[t] = x[t] - vec4<f32>(inverse(t, g), 0.0);
}
