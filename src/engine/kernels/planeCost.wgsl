// Roundabout's own cost of a plane, in place of the engine's (scripts/sync-engine.mjs).
// Everything about the reference window is worked out once per pixel instead of once per
// plane and photo: the weights, the centered values and their variance. That leaves one
// texture read per sample instead of two, and no exponential.
var<private> winW : array<f32, 121>; // weights, summing to 1
var<private> winR : array<f32, 121>; // weight × (value − weighted mean)
var<private> winVar : f32;
var<private> winMid : f32;

fn prepareWindow(u : u32, v : u32) {
  let w0 = -((params.radius / params.wstep) * params.wstep);
  let mid = textureLoad(refTex, vec2<i32>(i32(u), i32(v)), 0).r * 255.0;
  var sum = 0.0; var mean = 0.0; var k = 0u;
  for (var y = w0; y <= -w0; y = y + params.wstep) {
    for (var x = w0; x <= -w0; x = x + params.wstep) {
      let xi = i32(u) + x; let yi = i32(v) + y;
      var w = 0.0; var d = 0.0;
      if (xi >= 0 && yi >= 0 && xi < i32(params.refW) && yi < i32(params.refH)) {
        d = textureLoad(refTex, vec2<i32>(xi, yi), 0).r * 255.0 - mid;
        w = 1.0;
        if (params.bilOn == 1u) { w = exp(-f32(x * x + y * y) * params.bilS - d * d * params.bilC); }
      }
      winW[k] = w; winR[k] = d;
      sum += w; mean += w * d;
      k = k + 1u;
    }
  }
  mean = mean / sum;
  var variance = 0.0;
  for (var j = 0u; j < k; j = j + 1u) {
    let w = winW[j] / sum;
    let d = winR[j] - mean;
    winW[j] = w; winR[j] = w * d;
    variance += w * d * d;
  }
  winVar = variance; winMid = mid;
}

// ZNCC cost of plane (depth at (u,v), normal n) against source `si`. `prepareWindow(u, v)` first.
fn planeCost(si : u32, u : u32, v : u32, depth : f32, n : vec3<f32>) -> f32 {
  if (winVar < VAR_FLOOR) { return INVALID; } // textureless REFERENCE patch → no measurement
  let s = srcs[si];
  let P = vec3<f32>((f32(u) - params.rcx) / params.rfx * depth, (f32(v) - params.rcy) / params.rfy * depth, depth);
  let d = dot(n, P);
  if (abs(d) < 1e-9) { return 2.0; }

  // The plane-induced homography R + t·nᵀ/d with both cameras' intrinsics folded in: the
  // source point of window offset (x, y) is (H + X·x + Y·y), divided by its z.
  let tn = s.t.xyz / d;
  let M0 = s.r0.xyz + tn.x * n; let M1 = s.r1.xyz + tn.y * n; let M2 = s.r2.xyz + tn.z * n;
  let H0 = M0 * s.fx + M2 * s.cx; let H1 = M1 * s.fy + M2 * s.cy;
  let X = vec3<f32>(H0.x, H1.x, M2.x) / params.rfx;
  let Y = vec3<f32>(H0.y, H1.y, M2.y) / params.rfy;
  let C = vec3<f32>(H0.z, H1.z, M2.z) + X * (f32(u) - params.rcx) + Y * (f32(v) - params.rcy);

  // The warped window is convex, so its corners bound it: one test instead of one a sample.
  let w0 = -((params.radius / params.wstep) * params.wstep);
  let r = f32(-w0);
  let c00 = C - X * r - Y * r; let c10 = C + X * r - Y * r;
  let c01 = C - X * r + Y * r; let c11 = C + X * r + Y * r;
  if (min(min(c00.z, c10.z), min(c01.z, c11.z)) <= 1e-9) { return INVALID; } // behind the source
  let p00 = c00.xy / c00.z; let p10 = c10.xy / c10.z; let p01 = c01.xy / c01.z; let p11 = c11.xy / c11.z;
  let lo = min(min(p00, p10), min(p01, p11));
  let hi = max(max(p00, p10), max(p01, p11));
  let size = vec2<f32>(f32(s.w), f32(s.h));
  if (lo.x < 0.0 || lo.y < 0.0 || hi.x >= size.x || hi.y >= size.y) { return INVALID; } // warp left the source
  let clear = lo.x >= f32(s.clearX & 0xffffu) && hi.x <= f32(s.clearX >> 16u)
           && lo.y >= f32(s.clearY & 0xffffu) && hi.y <= f32(s.clearY >> 16u);
  let checkMask = params.hasMask == 1u && !clear;

  let layer = i32(si);
  let toUv = 1.0 / vec2<f32>(f32(params.maxW), f32(params.maxH));
  let top = size - 1.0;
  var mean = 0.0; var square = 0.0; var cov = 0.0; var k = 0u;
  for (var y = w0; y <= -w0; y = y + params.wstep) {
    let row = C + Y * f32(y);
    for (var x = w0; x <= -w0; x = x + params.wstep) {
      let xs = row + X * f32(x);
      // Clamp to the valid region so bilinear never reaches the layer's zero pad.
      let at = clamp(xs.xy / xs.z, vec2<f32>(0.0), top);
      if (checkMask && maskHit(s, layer, at.x, at.y)) { return INVALID; }
      let g = textureSampleLevel(srcTexArr, samp, (at + 0.5) * toUv, layer, 0.0).r * 255.0 - winMid;
      let w = winW[k];
      mean += w * g; square += w * g * g; cov += winR[k] * g;
      k = k + 1u;
    }
  }
  let vs = square - mean * mean;
  if (vs < VAR_FLOOR) { return 2.0; } // textured reference onto a flat source → bad hypothesis
  return 1.0 - clamp(cov / sqrt(winVar * vs), -1.0, 1.0);
}

