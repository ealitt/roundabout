// Depth for one photo by PatchMatch: from WebSfM (MIT, Felix Dahle; see
// ../../../solvers/LICENSE), with Roundabout's faster window and all photos in one stack.
// A plane per pixel starts at random or from the coarser picture, spreads to its neighbors
// in red-black sweeps, and is refined by ever smaller changes. The view selection is ACMH's
// (Xu and Tao 2019), or the mean of the best K photos.

// In front of this go, from gpu/depth.rs: Kept (the kind of number), REACH and STEP of
// the window, WINDOW (its samples), MAX_SRC (photos compared), ACMH (which way to sweep),
// AGAIN (a second look) with what depth-again.wgsl has for it, or stand-ins.

const PI : f32 = 3.14159265359;
const HALF_PI : f32 = 1.57079632679;
// Sentinel: a source that provides no measurement (warp OOB / masked / <4 px /
// textureless REFERENCE patch). aggCost excludes these instead of averaging a max cost 2.0 in
// (Step 1 — adaptive best-K over *valid* sources). Test with >= INVALID_THRESH.
const INVALID : f32 = 1e9;
const INVALID_THRESH : f32 = 1e8;
// Per-patch intensity-variance floor (0..255 scale). Flat REFERENCE patch ⇒
// INVALID; textured ref onto a flat SOURCE patch ⇒ max cost 2.0
// (bad hypothesis, never dropped from best-K).
const VAR_FLOOR : f32 = 1e-6;

struct Params {
  refW : u32, refH : u32, radius : i32, hasSeed : u32,
  rfx : f32, rfy : f32, rcx : f32, rcy : f32,
  depthMin : f32, depthMax : f32, seed : u32, nSrc : u32,
  bestK : u32, maxW : u32, maxH : u32, acmh : u32,
  // Bilateral weights: 1/(2 sigma^2) over distance and over brightness.
  bilS : f32, bilC : f32, wstep : i32, refLayer : i32,
  seedW : u32, seedH : u32, pad0 : u32, pad1 : u32,
};

struct Src {
  w : u32, h : u32, layer : i32, pad : u32,
  fx : f32, fy : f32, cx : f32, cy : f32,
  r0 : vec4<f32>, r1 : vec4<f32>, r2 : vec4<f32>, t : vec4<f32>,
};

// mode 0 = first guess, 1 = one color of a sweep, 2 = the final cost. `rowOffset`: the first
// row of this dispatch. A pass goes out in bands of rows, so that no single job runs long
// enough for the system to think the card has hung.
struct Ctrl { mode : u32, parity : u32, iter : u32, scale : f32, rowOffset : u32, pad0 : u32, pad1 : u32, pad2 : u32 };

// Depth-proposal half-span as a fraction of the current depth at scale 1.
const DEPTH_PERTURB_REL : f32 = 0.5;

@group(0) @binding(0) var<uniform> params : Params;
@group(0) @binding(1) var<uniform> ctrl   : Ctrl;
// Every photo of this size, one layer each.
@group(0) @binding(2) var photos : texture_2d_array<f32>;
@group(0) @binding(3) var samp   : sampler;
@group(0) @binding(4) var<storage, read>       srcs      : array<Src>;
// hasSeed 1: a depth per pixel, 0 = none, below 0 = leave this pixel out.
// hasSeed 2: the `state` of the picture half this size (seedW x seedH).
// hasSeed 3: the `state` of this picture from the look before.
@group(0) @binding(5) var<storage, read>       seedDepth : array<f32>;
@group(0) @binding(6) var<storage, read_write> state     : array<vec4<f32>>; // depth, normal
@group(0) @binding(7) var<storage, read_write> costBuf   : array<f32>;
// Each pixel's most telling photo of the sweep before.
@group(0) @binding(8) var<storage, read_write> selView   : array<u32>;

fn pcg(s : ptr<function, u32>) -> u32 {
  let x = (*s) * 747796405u + 2891336453u;
  *s = x;
  let word = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
  return (word >> 22u) ^ word;
}
fn randf(s : ptr<function, u32>) -> f32 { return f32(pcg(s)) * (1.0 / 4294967296.0); }
fn seedRng(i : u32, a : u32, b : u32, salt : u32) -> u32 {
  var s = i * 747796405u + a * 2654435761u + b * 40503u + salt + 1u;
  s = s ^ (s >> 16u); s = s * 2246822519u; s = s ^ (s >> 13u);
  return s;
}
// The pixel's viewing ray (unit, camera frame). A plane faces the camera when its normal
// points against the ray (n·ray < 0), not merely along −z.
fn rayAt(u : u32, v : u32) -> vec3<f32> {
  return normalize(vec3<f32>((f32(u) - params.rcx) / params.rfx, (f32(v) - params.rcy) / params.rfy, 1.0));
}
// A random unit normal facing the camera: over the whole hemisphere n·ray < 0,
// cosine-weighted about −ray (two draws)..
fn randNormal(s : ptr<function, u32>, ray : vec3<f32>) -> vec3<f32> {
  let rr = sqrt(randf(s));
  let phi = randf(s) * 2.0 * PI;
  let z = sqrt(max(0.0, 1.0 - rr * rr));
  let helper = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(ray.x) < 0.9);
  let t1 = normalize(cross(helper, ray));
  let t2 = cross(ray, t1);
  return t1 * (rr * cos(phi)) + t2 * (rr * sin(phi)) - ray * z;
}
// A normal perturbed from `n`, pulled towards the camera along the ray; one that would
// no longer face the camera by a margin keeps `n` (three draws)..
fn perturbNormal(s : ptr<function, u32>, n : vec3<f32>, ray : vec3<f32>, shrink : f32) -> vec3<f32> {
  let ex = (randf(s) * 2.0 - 1.0) * 0.5 * shrink;
  let ey = (randf(s) * 2.0 - 1.0) * 0.5 * shrink;
  let pull = randf(s) * 0.3 * shrink;
  let p = normalize(vec3<f32>(n.x + ex, n.y + ey, n.z) - pull * ray);
  return select(n, p, dot(p, ray) < -0.1);
}

// Roundabout's own cost of a plane, in place of the engine's (scripts/sync-engine.mjs).
// Everything about the reference window is worked out once per pixel instead of once per
// plane and photo: the weights, the centered values and their variance. That leaves one
// texture read per sample instead of two, and no exponential.
// weight, summing to 1; weight × (value − weighted mean). Together, one read gets both.
var<private> win : array<vec2<Kept>, WINDOW>;
var<private> winVar : f32;
var<private> winMid : f32;

fn prepareWindow(u : u32, v : u32) {
  let mid = textureLoad(photos, vec2<i32>(i32(u), i32(v)), params.refLayer, 0).r * 255.0;
  var sum = 0.0; var mean = 0.0; var k = 0u;
  for (var y = -REACH; y <= REACH; y = y + STEP) {
    for (var x = -REACH; x <= REACH; x = x + STEP) {
      let xi = i32(u) + x; let yi = i32(v) + y;
      var w = 0.0; var d = 0.0;
      if (xi >= 0 && yi >= 0 && xi < i32(params.refW) && yi < i32(params.refH)) {
        d = textureLoad(photos, vec2<i32>(xi, yi), params.refLayer, 0).r * 255.0 - mid;
        w = exp(-f32(x * x + y * y) * params.bilS - d * d * params.bilC);
      }
      win[k] = vec2<Kept>(vec2<f32>(w, d));
      sum += w; mean += w * d;
      k = k + 1u;
    }
  }
  mean = mean / sum;
  var variance = 0.0;
  for (var j = 0u; j < WINDOW; j = j + 1u) {
    let w = f32(win[j].x) / sum;
    let d = f32(win[j].y) - mean;
    win[j] = vec2<Kept>(vec2<f32>(w, w * d));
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
  let r = f32(REACH);
  let c00 = C - X * r - Y * r; let c10 = C + X * r - Y * r;
  let c01 = C - X * r + Y * r; let c11 = C + X * r + Y * r;
  if (min(min(c00.z, c10.z), min(c01.z, c11.z)) <= 1e-9) { return INVALID; } // behind the source
  let p00 = c00.xy / c00.z; let p10 = c10.xy / c10.z; let p01 = c01.xy / c01.z; let p11 = c11.xy / c11.z;
  let lo = min(min(p00, p10), min(p01, p11));
  let hi = max(max(p00, p10), max(p01, p11));
  let size = vec2<f32>(f32(s.w), f32(s.h));
  if (lo.x < 0.0 || lo.y < 0.0 || hi.x >= size.x || hi.y >= size.y) { return INVALID; } // warp left the source
  // Straight to where the sampler reads. The clamp keeps it off the empty border of the layer.
  let toUv = 1.0 / vec2<f32>(f32(params.maxW), f32(params.maxH));
  let first = 0.5 * toUv; let last = (size - 0.5) * toUv;
  let Cu = vec3<f32>((C.xy + 0.5 * C.z) * toUv, C.z);
  let Xu = vec3<f32>((X.xy + 0.5 * X.z) * toUv, X.z);
  let Yu = vec3<f32>((Y.xy + 0.5 * Y.z) * toUv, Y.z);
  var mean = 0.0; var square = 0.0; var cov = 0.0; var k = 0u;
  for (var y = -REACH; y <= REACH; y = y + STEP) {
    let row = Cu + Yu * f32(y);
    for (var x = -REACH; x <= REACH; x = x + STEP) {
      let q = row + Xu * f32(x);
      let g = textureSampleLevel(photos, samp, clamp(q.xy / q.z, first, last), s.layer, 0.0).r * 255.0 - winMid;
      let w = vec2<f32>(win[k]);
      mean += w.x * g; square += w.x * g * g; cov += w.y * g;
      k = k + 1u;
    }
  }
  let vs = square - mean * mean;
  if (vs < VAR_FLOOR) { return 2.0; } // textured reference onto a flat source → bad hypothesis
  return 1.0 - clamp(cov / sqrt(winVar * vs), -1.0, 1.0);
}

// The mean cost of the best K photos that measure this pixel. A photo without a measurement
// (INVALID) doesn't count. It stops as soon as the plane can't score below `beat` any more,
// even if every photo still to come were perfect: most planes tried are bad, so that is most
// of the work.
fn aggCost(u : u32, v : u32, depth : f32, n : vec3<f32>, beat : f32) -> f32 {
  if (depth <= 0.0) { return 2.0; }
  let ns = min(params.nSrc, MAX_SRC);
  let best = clamp(params.bestK, 1u, 4u);
  var low = vec4<f32>(1e30); // the lowest so far, in order
  var kept = 0u;
  for (var s = 0u; s < ns; s = s + 1u) {
    let left = ns - s;
    if (left < best && kept > 0u) {
      let sure = min(kept, best - left);
      var sum = 0.0;
      for (var a = 0u; a < sure; a = a + 1u) { sum += low[a]; }
      if (sum >= beat * f32(sure + left)) { return 2.0; }
    }
    let c = planeCost(s, u, v, depth, n);
    if (c >= INVALID_THRESH) { continue; }
    var x = c;
    // In the end only how alike the photos look there counts.
    if (AGAIN && ctrl.mode != 2u) { x += APART * apart(s, u, v, depth); }
    for (var a = 0u; a < best; a = a + 1u) {
      let y = low[a];
      low[a] = min(x, y);
      x = max(x, y);
    }
    kept = min(kept + 1u, best);
  }
  if (kept == 0u) { return 2.0; }
  var sum = 0.0;
  for (var a = 0u; a < kept; a = a + 1u) { sum += low[a]; }
  return sum / f32(kept);
}

// ── ACMH (Xu & Tao, CVPR 2019) ───────────────────────────────────────────────
// Candidate planes from 8 regions of the other checkerboard colour — 4 near V-shapes
// (7 samples each) and 4 far strips (11 samples, out to 23 px) — each region giving the
// sample with the lowest stored cost. Then the 9 hypotheses (own + 8) are scored against
// every source, a source is selected when > ACMH_N1 hypotheses match well in it
// (cost < τ(t)) and < ACMH_N2 badly (> ACMH_BAD), and weighted by the mean importance
// exp(−c²/2β²) of its good costs. The pixel's most important view of the previous sweep
// keeps weight: doubled when selected again, 0.2 when not (the paper's w′, eq. 5). A
// hypothesis' cost is the w′-weighted mean over the sources (eq. 6); the 8 sampled ones
// vote, the pixel's own plane is scored as the incumbent. Refinement draws a random and
// a perturbed depth and normal and tests the 6 combinations with the current ones (§4.4),
// under the same weights. Parameters are the paper's {τ0, τ1, α, β, n1, n2} =
// {0.8, 1.2, 90, 0.3, 2, 3} (Xu & Tao 2019, §7.1).
const ACMH_H : u32 = 9u;
const ACMH_TAU0 : f32 = 0.8;
const ACMH_ALPHA : f32 = 90.0;
const ACMH_BAD : f32 = 1.2;
const ACMH_N1 : u32 = 2u;
const ACMH_N2 : u32 = 3u;
const ACMH_BETA : f32 = 0.3;

// The k-th sample offset of region r (0..3 near V up/down/left/right, 4..7 far strips),
// for k < regionSize(r). Every offset has dx + dy odd: the other checkerboard colour.
fn regionSize(r : u32) -> u32 { return select(11u, 7u, r < 4u); }
fn regionOffset(r : u32, k : u32) -> vec2<i32> {
  var o : vec2<i32>;
  if (r < 4u) {
    // V: (0,-1), (±1,-2), (±2,-3), (±3,-4), pointing up; rotated for the others.
    let kk = i32(k);
    let row = (kk + 1) / 2;                       // 0,1,1,2,2,3,3
    let side = select(-1, 1, (kk & 1) == 1);      // alternate left/right
    o = vec2<i32>(select(side * row, 0, kk == 0), -(row + 1));
  } else {
    o = vec2<i32>(0, -(3 + 2 * i32(k)));          // (0,-3), (0,-5), …, (0,-23)
  }
  let d = r % 4u;
  if (d == 1u) { o = vec2<i32>(-o.x, -o.y); }      // down
  if (d == 2u) { o = vec2<i32>(o.y, o.x); }        // left
  if (d == 3u) { o = vec2<i32>(-o.y, -o.x); }      // right
  return o;
}

// Per-source photometric costs of one hypothesis (INVALID → the max cost 2).
fn sourceCosts(u : u32, v : u32, depth : f32, n : vec3<f32>, out : ptr<function, array<f32, MAX_SRC>>) {
  let ns = min(params.nSrc, MAX_SRC);
  for (var s = 0u; s < ns; s = s + 1u) {
    var c = 2.0;
    if (depth > 0.0) {
      c = planeCost(s, u, v, depth, n);
      if (c >= INVALID_THRESH) { c = 2.0; }
    }
    (*out)[s] = c;
  }
}

fn weightedCost(c : ptr<function, array<f32, MAX_SRC>>, w : ptr<function, array<f32, MAX_SRC>>) -> f32 {
  let ns = min(params.nSrc, MAX_SRC);
  var sw = 0.0; var sc = 0.0;
  for (var s = 0u; s < ns; s = s + 1u) { sw += (*w)[s]; sc += (*w)[s] * (*c)[s]; }
  return select(2.0, sc / sw, sw > 0.0);
}

// The photos that have a say for this pixel, the weightiest first.
struct Say { count : u32, sum : f32, id : array<u32, MAX_SRC>, w : array<f32, MAX_SRC> };

// weightedCost of a plane that is only of use below `beat`: photos without weight aren't
// looked at, and it stops as soon as `beat` is out of reach. A random plane mostly fails
// at the first photo.
fn costBelow(u : u32, v : u32, depth : f32, n : vec3<f32>, say : ptr<function, Say>, beat : f32) -> f32 {
  if (depth <= 0.0) { return 2.0; }
  let most = beat * (*say).sum * 1.00001;
  var sum = 0.0;
  for (var a = 0u; a < (*say).count; a = a + 1u) {
    let c = planeCost((*say).id[a], u, v, depth, n);
    sum += (*say).w[a] * min(c, 2.0);
    if (sum > most) { return 2.0; }
  }
  return sum / (*say).sum;
}

fn acmhSweep(u : u32, v : u32, i : u32) {
  let W = i32(params.refW);
  let H = i32(params.refH);
  let ns = min(params.nSrc, MAX_SRC);
  let rxI = (f32(u) - params.rcx) / params.rfx;
  let ryI = (f32(v) - params.rcy) / params.rfy;

  // 1. Hypotheses: own plane, then the cheapest sample of each region, intersected with
  // this pixel's ray (the same plane transfer as the 4-neighbour propagation).
  var hD : array<f32, 9>;
  var hN : array<vec3<f32>, 9>;
  hD[0] = state[i].x; hN[0] = state[i].yzw;
  var nh = 1u;
  for (var r = 0u; r < 8u; r = r + 1u) {
    var best = 1e30; var bj = -1;
    for (var k = 0u; k < regionSize(r); k = k + 1u) {
      let o = regionOffset(r, k);
      let nu = i32(u) + o.x; let nv = i32(v) + o.y;
      if (nu < 0 || nv < 0 || nu >= W || nv >= H) { continue; }
      let j = nv * W + nu;
      if (costBuf[j] < best && state[j].x > 0.0) { best = costBuf[j]; bj = j; }
    }
    if (bj < 0) { continue; }
    let j = u32(bj);
    let candN = state[j].yzw;
    let nu = f32(j % params.refW); let nv = f32(j / params.refW);
    let dPlane = state[j].x * (candN.x * (nu - params.rcx) / params.rfx + candN.y * (nv - params.rcy) / params.rfy + candN.z);
    let denom = candN.x * rxI + candN.y * ryI + candN.z;
    if (abs(denom) < 1e-9) { continue; }
    let candD = dPlane / denom;
    if (candD <= params.depthMin || candD >= params.depthMax) { continue; }
    hD[nh] = candD; hN[nh] = candN; nh = nh + 1u;
  }

  // 2. The cost matrix, then the view weights (eqs. 2–5).
  var C : array<array<f32, MAX_SRC>, 9>;
  for (var h = 0u; h < nh; h = h + 1u) {
    var row : array<f32, MAX_SRC>;
    sourceCosts(u, v, hD[h], hN[h], &row);
    C[h] = row;
  }
  let t = f32(ctrl.iter);
  let tau = ACMH_TAU0 * exp(-t * t / ACMH_ALPHA);
  let prev = selView[i];
  var w : array<f32, MAX_SRC>;
  var anySel = false;
  for (var s = 0u; s < ns; s = s + 1u) {
    var good = 0u; var bad = 0u; var sumImp = 0.0;
    for (var h = 1u; h < nh; h = h + 1u) {
      let c = C[h][s];
      if (c < tau) { good = good + 1u; sumImp += exp(-c * c / (2.0 * ACMH_BETA * ACMH_BETA)); }
      if (c > ACMH_BAD) { bad = bad + 1u; }
    }
    let isPrev = select(0.0, 1.0, s == prev);
    if (good > ACMH_N1 && bad < ACMH_N2) {
      w[s] = (isPrev + 1.0) * sumImp / f32(good);
      anySel = true;
    } else {
      w[s] = 0.2 * isPrev;
    }
  }
  if (!anySel) {
    // No view passes the vote (early sweeps, weak texture): weigh each by its best match
    // among the hypotheses, the remembered view still doubled, rather than score the
    // pixel on that one view alone.
    for (var s = 0u; s < ns; s = s + 1u) {
      var m = 2.0;
      for (var h = 0u; h < nh; h = h + 1u) { m = min(m, C[h][s]); }
      let isPrev = select(0.0, 1.0, s == prev);
      w[s] = (isPrev + 1.0) * exp(-m * m / (2.0 * ACMH_BETA * ACMH_BETA));
    }
  }
  // This sweep's most important view: the next sweep's temporal prior.
  var top = 0xFFFFFFFFu; var topW = 0.0;
  for (var s = 0u; s < ns; s = s + 1u) { if (w[s] > topW) { topW = w[s]; top = s; } }
  selView[i] = top;

  // 3. The cheapest hypothesis under those weights (eq. 6).
  var bestH = 0u;
  var row0 = C[0];
  var bestC = weightedCost(&row0, &w);
  for (var h = 1u; h < nh; h = h + 1u) {
    var rowh = C[h];
    let c = weightedCost(&rowh, &w);
    if (c < bestC) { bestC = c; bestH = h; }
  }
  var bestD = hD[bestH];
  var bestN = hN[bestH];

  // 4. Refinement (§4.4): a random and a perturbed depth and normal, combined with the
  // current ones into 6 hypotheses, scored with the same weights.
  var rng = seedRng(i, ctrl.iter + 1u, ctrl.parity + 1u, params.seed);
  let shrink = ctrl.scale;
  let dspan = min(bestD, params.depthMax - params.depthMin) * DEPTH_PERTURB_REL * shrink;
  let dRand = params.depthMin + randf(&rng) * (params.depthMax - params.depthMin);
  let ray = rayAt(u, v);
  let nRand = randNormal(&rng, ray);
  let dPert = clamp(bestD + (randf(&rng) * 2.0 - 1.0) * dspan, params.depthMin, params.depthMax);
  let nPert = perturbNormal(&rng, bestN, ray, shrink);
  var pD = array<f32, 6>(dRand, bestD, dRand, dPert, bestD, dPert);
  var pN = array<vec3<f32>, 6>(bestN, nRand, nRand, bestN, nPert, nPert);
  let d0 = bestD; let n0 = bestN;
  var say : Say;
  say.count = 0u; say.sum = 0.0;
  if (top < ns) { say.id[0] = top; say.w[0] = w[top]; say.sum = w[top]; say.count = 1u; }
  for (var s = 0u; s < ns; s = s + 1u) {
    if (s == top || w[s] <= 0.0) { continue; }
    say.id[say.count] = s; say.w[say.count] = w[s];
    say.sum += w[s]; say.count = say.count + 1u;
  }
  if (say.count == 0u) { return; }
  for (var k = 0u; k < 6u; k = k + 1u) {
    let dk = select(pD[k], d0, k == 1u || k == 4u);
    let nk = select(pN[k], n0, k == 0u || k == 3u);
    let c = costBelow(u, v, dk, nk, &say, bestC);
    if (c < bestC) { bestC = c; bestD = dk; bestN = nk; }
  }

  state[i]   = vec4<f32>(bestD, bestN.x, bestN.y, bestN.z);
  costBuf[i] = bestC;
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid : vec3<u32>) {
  let v = gid.y + ctrl.rowOffset;
  // A sweep (mode 1) updates one checkerboard colour, so it is dispatched over half the
  // columns and thread x takes the x-th pixel of this row in that colour. One thread per
  // pixel with the other colour returning at once left every warp half idle.
  var u = gid.x;
  if (ctrl.mode == 1u) { u = 2u * gid.x + ((v + ctrl.parity) & 1u); }
  if (u >= params.refW || v >= params.refH) { return; }
  let i = v * params.refW + u;
  // A pixel left out has no depth.
  if (ctrl.mode != 0u && state[i].x <= 0.0) { return; }
  // Sure already: one sweep of a second look does for it.
  if (AGAIN && ctrl.mode == 1u && ctrl.iter > 0u && bridged(i).x < 0.0) { return; }
  var seeded = 0.0;
  var seedN = vec3<f32>(0.0);
  if (ctrl.mode == 0u) {
    if (params.hasSeed == 1u) { seeded = seedDepth[i]; }
    if (params.hasSeed == 2u) {
      let k = 4u * (min(v / 2u, params.seedH - 1u) * params.seedW + min(u / 2u, params.seedW - 1u));
      seeded = seedDepth[k];
      seedN = vec3<f32>(seedDepth[k + 1u], seedDepth[k + 2u], seedDepth[k + 3u]);
      if (seeded <= 0.0) { seeded = -1.0; }
    }
    if (params.hasSeed == 3u) {
      seeded = seedDepth[4u * i];
      seedN = vec3<f32>(seedDepth[4u * i + 1u], seedDepth[4u * i + 2u], seedDepth[4u * i + 3u]);
      if (seeded <= 0.0) { seeded = -1.0; }
    }
    selView[i] = 0xFFFFFFFFu;
    if (seeded < 0.0) {
      state[i] = vec4<f32>(0.0, 0.0, 0.0, -1.0);
      costBuf[i] = 2.0;
      return;
    }
  }
  prepareWindow(u, v);

  if (ctrl.mode == 0u) {
    var rng = seedRng(i, 0u, 0u, params.seed);
    var d0 : f32;
    if (seeded > 0.0) { d0 = clamp(seeded, params.depthMin, params.depthMax); }
    else { d0 = params.depthMin + randf(&rng) * (params.depthMax - params.depthMin); }
    let ray = rayAt(u, v);
    var n0 = randNormal(&rng, ray);
    if (dot(seedN, ray) < 0.0) { n0 = seedN; }
    state[i]   = vec4<f32>(d0, n0.x, n0.y, n0.z);
    costBuf[i] = aggCost(u, v, d0, n0, 1e30);
    if (AGAIN) {
      let b = bridged(i);
      if (b.x > params.depthMin && b.x < params.depthMax) {
        let c = aggCost(u, v, b.x, b.yzw, costBuf[i]);
        if (c < costBuf[i]) { state[i] = b; costBuf[i] = c; }
      }
    }
    return;
  }

  // mode 2, after the last sweep: the plain cost of the final plane, which the filter reads.
  if (ctrl.mode == 2u) {
    costBuf[i] = aggCost(u, v, state[i].x, state[i].yzw, 1e30);
    return;
  }

  if (ACMH) {
    acmhSweep(u, v, i);
    return;
  }
  let it = ctrl.iter;

  var bestD = state[i].x;
  var bestN = state[i].yzw;
  var bestC = costBuf[i];

  let W = i32(params.refW);
  let H = i32(params.refH);
  // 1. Spatial propagation from the 4-neighbours' PLANES: intersect THIS pixel's
  // viewing ray with the neighbour's plane rather than copying its raw depth (which
  // only holds fronto-parallel — the depth-map "freckle" bug).
  let rxI = (f32(u) - params.rcx) / params.rfx;
  let ryI = (f32(v) - params.rcy) / params.rfy;
  var off = array<vec2<i32>, 4>(vec2<i32>(-1, 0), vec2<i32>(1, 0), vec2<i32>(0, -1), vec2<i32>(0, 1));
  for (var k = 0; k < 4; k = k + 1) {
    let nu = i32(u) + off[k].x;
    let nv = i32(v) + off[k].y;
    if (nu < 0 || nv < 0 || nu >= W || nv >= H) { continue; }
    let j = u32(nv) * params.refW + u32(nu);
    if (state[j].x <= 0.0) { continue; }
    let candN = state[j].yzw;
    let rxJ = (f32(nu) - params.rcx) / params.rfx;
    let ryJ = (f32(nv) - params.rcy) / params.rfy;
    let dPlane = state[j].x * (candN.x * rxJ + candN.y * ryJ + candN.z);
    let denom = candN.x * rxI + candN.y * ryI + candN.z;
    if (abs(denom) < 1e-9) { continue; }
    let candD = dPlane / denom;
    if (candD <= params.depthMin || candD >= params.depthMax) { continue; }
    let c = aggCost(u, v, candD, candN, bestC);
    if (c < bestC) { bestC = c; bestD = candD; bestN = candN; }
  }

  // 2. Refinement: decoupled (a) random normal, (b) depth-only, then (c) joint.
  var rng = seedRng(i, it + 1u, ctrl.parity + 1u, params.seed);
  // Relative to this pixel's depth, decaying across iterations AND pyramid levels

  let shrink = ctrl.scale;
  let dspan = min(bestD, params.depthMax - params.depthMin) * DEPTH_PERTURB_REL * shrink;
  // (a) current depth + random new normal.
  let ray = rayAt(u, v);
  let randN = randNormal(&rng, ray);
  let ca = aggCost(u, v, bestD, randN, bestC);
  if (ca < bestC) { bestC = ca; bestN = randN; }
  // (b) current normal + perturbed depth.
  let pertDonly = clamp(bestD + (randf(&rng) * 2.0 - 1.0) * dspan, params.depthMin, params.depthMax);
  let cb = aggCost(u, v, pertDonly, bestN, bestC);
  if (cb < bestC) { bestC = cb; bestD = pertDonly; }
  // (c) joint perturbation.
  let pertD = clamp(bestD + (randf(&rng) * 2.0 - 1.0) * dspan, params.depthMin, params.depthMax);
  let pertN = perturbNormal(&rng, bestN, ray, shrink);
  let pc = aggCost(u, v, pertD, pertN, bestC);
  if (pc < bestC) { bestC = pc; bestD = pertD; bestN = pertN; }

  state[i]   = vec4<f32>(bestD, bestN.x, bestN.y, bestN.z);
  costBuf[i] = bestC;
}
