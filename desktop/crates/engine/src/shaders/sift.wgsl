// SIFT on the graphics card: the same steps and constants as WebSfM's detector
// (crates/sift), so its keypoints match the ones found on the processor. One module, one
// entry point per step. gpu/sift.rs runs them.

struct Level {
  w : u32, h : u32,
  octave : u32,
  read_ : u32,       // blur, halve, describe: where in `src` the picture starts
  first : u32,       // blur, halve: where in `dst` it goes; describe: the first keypoint in `picks`
  count : u32,       // describe: how many; halve: the larger picture's width
  radius : u32,      // blur: half the kernel
  threshold : f32,   // find: least contrast
};
@group(0) @binding(0) var<uniform> level : Level;

// ── gray: photo → brightness 0..1 ───────────────────────────────────────────
@group(0) @binding(1) var<storage, read> rgba : array<u32>;
@group(0) @binding(2) var<storage, read_write> dst : array<f32>;

@compute @workgroup_size(8, 8)
fn gray(@builtin(global_invocation_id) g : vec3<u32>) {
  if (g.x >= level.w || g.y >= level.h) { return; }
  let i = g.y * level.w + g.x;
  dst[level.first + i] = dot(unpack4x8unorm(rgba[i]).rgb, vec3<f32>(0.299, 0.587, 0.114));
}

// ── blur: one direction, edges clamped ──────────────────────────────────────
@group(0) @binding(3) var<storage, read> src : array<f32>;
@group(0) @binding(4) var<storage, read> kernel : array<f32>;

@compute @workgroup_size(8, 8)
fn blurX(@builtin(global_invocation_id) g : vec3<u32>) {
  if (g.x >= level.w || g.y >= level.h) { return; }
  let r = i32(level.radius); let row = level.read_ + g.y * level.w; let last = i32(level.w) - 1;
  var sum = kernel[0] * src[row + g.x];
  for (var k = 1; k <= r; k = k + 1) {
    let a = u32(max(i32(g.x) - k, 0)); let b = u32(min(i32(g.x) + k, last));
    sum += kernel[k] * (src[row + a] + src[row + b]);
  }
  dst[level.first + g.y * level.w + g.x] = sum;
}
@compute @workgroup_size(8, 8)
fn blurY(@builtin(global_invocation_id) g : vec3<u32>) {
  if (g.x >= level.w || g.y >= level.h) { return; }
  let r = i32(level.radius); let last = i32(level.h) - 1;
  let col = level.read_ + g.x;
  var sum = kernel[0] * src[col + g.y * level.w];
  for (var k = 1; k <= r; k = k + 1) {
    let a = u32(max(i32(g.y) - k, 0)); let b = u32(min(i32(g.y) + k, last));
    sum += kernel[k] * (src[col + a * level.w] + src[col + b * level.w]);
  }
  dst[level.first + g.y * level.w + g.x] = sum;
}

// ── halve: every other pixel, the next octave's start ───────────────────────
@compute @workgroup_size(8, 8)
fn halve(@builtin(global_invocation_id) g : vec3<u32>) {
  if (g.x >= level.w || g.y >= level.h) { return; }
  dst[level.first + g.y * level.w + g.x] = src[level.read_ + 2u * g.y * level.count + 2u * g.x];
}

// ── find: extrema of the differences between levels ─────────────────────────
struct Found { x : f32, y : f32, s : f32, contrast : f32, octave : u32, layer : u32, pad0 : u32, pad1 : u32 };
struct FoundList { count : atomic<u32>, pad0 : u32, pad1 : u32, pad2 : u32, at : array<Found> };
@group(0) @binding(5) var<storage, read_write> found : FoundList;

// `src` holds the octave's six blurred levels, one after the other.
fn dog(s : i32, x : i32, y : i32) -> f32 {
  let n = level.w * level.h;
  let i = u32(s) * n + u32(y) * level.w + u32(x);
  return src[i + n] - src[i];
}

fn extremum(s : i32, x : i32, y : i32, v : f32) -> bool {
  var highest = true; var lowest = true;
  for (var d = 0; d < 3; d = d + 1) {
    let layer = s + select(select(-1, 1, d == 2), 0, d == 0); // its own layer first: most fail there
    for (var dy = -1; dy <= 1; dy = dy + 1) {
      for (var dx = -1; dx <= 1; dx = dx + 1) {
        if (d == 0 && dx == 0 && dy == 0) { continue; }
        let n = dog(layer, x + dx, y + dy);
        if (n >= v) { highest = false; }
        if (n <= v) { lowest = false; }
        if (!highest && !lowest) { return false; }
      }
    }
  }
  return true;
}

@compute @workgroup_size(8, 8)
fn find(@builtin(global_invocation_id) gid : vec3<u32>) {
  let w = i32(level.w); let h = i32(level.h);
  let x0 = i32(gid.x) + 1; let y0 = i32(gid.y) + 1;
  if (x0 >= w - 1 || y0 >= h - 1) { return; }
  for (var s0 = 1; s0 <= 3; s0 = s0 + 1) {
    let v = dog(s0, x0, y0);
    if (abs(v) < level.threshold || !extremum(s0, x0, y0, v)) { continue; }

    // The peak between samples: a quadratic fit, moved to the next sample while the peak
    // lies nearer to it, at most five times.
    var x = x0; var y = y0; var s = s0;
    var off = vec3<f32>(0.0); var contrast = 0.0; var settled = false;
    for (var it = 0; it < 5; it = it + 1) {
      let c = dog(s, x, y);
      let xp = dog(s, x + 1, y); let xm = dog(s, x - 1, y);
      let yp = dog(s, x, y + 1); let ym = dog(s, x, y - 1);
      let sp = dog(s + 1, x, y); let sm = dog(s - 1, x, y);
      let grad = 0.5 * vec3<f32>(xp - xm, yp - ym, sp - sm);
      let dxx = xp + xm - 2.0 * c; let dyy = yp + ym - 2.0 * c; let dss = sp + sm - 2.0 * c;
      let dxy = 0.25 * (dog(s, x + 1, y + 1) - dog(s, x - 1, y + 1) - dog(s, x + 1, y - 1) + dog(s, x - 1, y - 1));
      let dxs = 0.25 * (dog(s + 1, x + 1, y) - dog(s + 1, x - 1, y) - dog(s - 1, x + 1, y) + dog(s - 1, x - 1, y));
      let dys = 0.25 * (dog(s + 1, x, y + 1) - dog(s + 1, x, y - 1) - dog(s - 1, x, y + 1) + dog(s - 1, x, y - 1));
      // Scaled up first: the products of three small numbers would lose their digits.
      let k = 256.0;
      let A = vec3<f32>(dxx, dxy, dxs) * k; let B = vec3<f32>(dxy, dyy, dys) * k; let C = vec3<f32>(dxs, dys, dss) * k;
      let det = dot(A, cross(B, C));
      if (abs(det) < 1e-12 * k * k * k) { break; }
      let b = -grad * k;
      off = vec3<f32>(dot(b, cross(B, C)), dot(A, cross(b, C)), dot(A, cross(B, b))) / det;
      if (all(abs(off) < vec3<f32>(0.5))) {
        contrast = c + 0.5 * dot(grad, off);
        settled = true;
        break;
      }
      x += i32(off.x > 0.5) - i32(off.x < -0.5);
      y += i32(off.y > 0.5) - i32(off.y < -0.5);
      s += i32(off.z > 0.5) - i32(off.z < -0.5);
      if (x < 1 || x >= w - 1 || y < 1 || y >= h - 1 || s < 1 || s > 3) { break; }
    }
    if (!settled || abs(contrast) < level.threshold) { continue; }

    // Not along an edge.
    let c = dog(s, x, y);
    let dxx = dog(s, x + 1, y) + dog(s, x - 1, y) - 2.0 * c;
    let dyy = dog(s, x, y + 1) + dog(s, x, y - 1) - 2.0 * c;
    let dxy = 0.25 * (dog(s, x + 1, y + 1) - dog(s, x - 1, y + 1) - dog(s, x + 1, y - 1) + dog(s, x - 1, y - 1));
    let tr = dxx + dyy; let det = dxx * dyy - dxy * dxy;
    if (det <= 0.0 || tr * tr >= 12.1 * det) { continue; }

    let at = atomicAdd(&found.count, 1u);
    if (at < arrayLength(&found.at)) {
      found.at[at] = Found(f32(x) + off.x, f32(y) + off.y, f32(s) + off.z, abs(contrast), level.octave, u32(s), 0u, 0u);
    }
  }
}

// ── describe: direction and 128 numbers per keypoint ────────────────────────
@group(0) @binding(6) var<storage, read> picks : array<vec4<f32>>; // x, y, scale in this octave
@group(0) @binding(7) var<storage, read_write> described : array<f32>; // 129 each: angle, descriptor

const PI = 3.14159265358979;
var<private> bins : array<f32, 36>;
var<private> cells : array<f32, 128>;

// atan2 that is defined at (0, 0), as the processor's is.
fn direction(g : vec2<f32>) -> f32 {
  if (g.x == 0.0 && g.y == 0.0) { return 0.0; }
  return atan2(g.y, g.x);
}
fn slope(x : i32, y : i32) -> vec2<f32> {
  let i = level.read_ + u32(y) * level.w + u32(x);
  return vec2<f32>(src[i + 1u] - src[i - 1u], src[i + level.w] - src[i - level.w]);
}

@compute @workgroup_size(8)
fn describe(@builtin(global_invocation_id) gid : vec3<u32>) {
  if (gid.x >= level.count) { return; }
  let at = level.first + gid.x;
  let k = picks[at];
  let w = i32(level.w); let h = i32(level.h);
  let mid = vec2<i32>(floor(k.xy + 0.5));
  let part = k.xy - vec2<f32>(mid);
  let scale = k.z;

  for (var i = 0; i < 36; i = i + 1) { bins[i] = 0.0; }
  let r1 = i32(max(floor(3.0 * scale + 0.5), 1.0));
  let spread = 1.0 / (2.0 * (1.5 * scale) * (1.5 * scale));
  for (var dy = -r1; dy <= r1; dy = dy + 1) {
    let y = mid.y + dy;
    if (y < 1 || y >= h - 1) { continue; }
    for (var dx = -r1; dx <= r1; dx = dx + 1) {
      let x = mid.x + dx;
      if (x < 1 || x >= w - 1) { continue; }
      let g = slope(x, y);
      let d = vec2<f32>(f32(dx), f32(dy)) - part;
      let bin = min(i32((direction(g) + PI) / (2.0 * PI) * 36.0), 35);
      bins[bin] += length(g) * exp(-dot(d, d) * spread);
    }
  }
  for (var pass_ = 0; pass_ < 6; pass_ = pass_ + 1) {
    let first = bins[0];
    var before = bins[35];
    for (var i = 0; i < 36; i = i + 1) {
      let here = bins[i];
      let after = select(bins[(i + 1) % 36], first, i == 35);
      bins[i] = 0.25 * before + 0.5 * here + 0.25 * after;
      before = here;
    }
  }
  var peak = 0;
  for (var i = 1; i < 36; i = i + 1) { if (bins[i] > bins[peak]) { peak = i; } }
  let l = bins[(peak + 35) % 36]; let r = bins[(peak + 1) % 36];
  let bend = l - 2.0 * bins[peak] + r;
  let shift = select(0.0, 0.5 * (l - r) / bend, abs(bend) > 1e-6);
  let angle = (f32(peak) + 0.5 + shift) / 36.0 * 2.0 * PI - PI;

  for (var i = 0; i < 128; i = i + 1) { cells[i] = 0.0; }
  let cell = 3.0 * scale;
  let c = cos(angle); let s = sin(angle);
  let r2 = i32(ceil(cell * 2.5 * 1.41421356));
  let fall = 1.0 / (2.0 * (2.0 * cell) * (2.0 * cell));
  for (var dy = -r2; dy <= r2; dy = dy + 1) {
    let y = mid.y + dy;
    if (y < 1 || y >= h - 1) { continue; }
    for (var dx = -r2; dx <= r2; dx = dx + 1) {
      let x = mid.x + dx;
      if (x < 1 || x >= w - 1) { continue; }
      let d = vec2<f32>(f32(dx), f32(dy)) - part;
      let q = vec2<f32>(c * d.x + s * d.y, -s * d.x + c * d.y) / cell;
      if (any(q < vec2<f32>(-3.0)) || any(q >= vec2<f32>(3.0))) { continue; }
      let g = slope(x, y);
      var turn = (direction(g) - angle) / (2.0 * PI);
      turn = (turn - floor(turn)) * 8.0;
      let amount = length(g) * exp(-dot(d, d) * fall);
      let p = q + 1.5;
      let base = vec2<i32>(floor(p)); let f = p - vec2<f32>(base);
      let o = i32(floor(turn)); let fo = turn - f32(o);
      for (var j = 0; j < 2; j = j + 1) {
        let row = base.y + j;
        if (row < 0 || row > 3) { continue; }
        let wy = select(1.0 - f.y, f.y, j == 1);
        for (var i = 0; i < 2; i = i + 1) {
          let col = base.x + i;
          if (col < 0 || col > 3) { continue; }
          let wx = select(1.0 - f.x, f.x, i == 1);
          let where_ = (row * 4 + col) * 8;
          cells[where_ + (o & 7)] += amount * wy * wx * (1.0 - fo);
          cells[where_ + ((o + 1) & 7)] += amount * wy * wx * fo;
        }
      }
    }
  }
  var total = 0.0;
  for (var i = 0; i < 128; i = i + 1) { total += cells[i] * cells[i]; }
  let n1 = 1.0 / max(sqrt(total), 1e-10);
  total = 0.0;
  for (var i = 0; i < 128; i = i + 1) { cells[i] = min(cells[i] * n1, 0.2); total += cells[i] * cells[i]; }
  let n2 = 1.0 / max(sqrt(total), 1e-10);
  let o = at * 129u;
  described[o] = angle;
  for (var i = 0u; i < 128u; i = i + 1u) { described[o + 1u + i] = cells[i] * n2; }
}
