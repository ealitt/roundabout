// A second look at a photo (ACMM's geometric consistency, Xu and Tao 2019): a plane also
// costs something when the other photos measured another depth at that place.
const APART : f32 = 0.2;
const MOST_APART : f32 = 3.0;

// The depth measured for each of the photos compared, one layer each, as the bits of a
// 32-bit number. Below 0: measured, but not sure.
@group(0) @binding(9)  var there  : texture_2d_array<u32>;
// The plane that bridges the sure points around each pixel: depth, normal. Depth 0: none.
// Below 0: this pixel is sure already.
@group(0) @binding(10) var<storage, read> bridges : array<vec4<f32>>;

// How many pixels off this one comes back, after going to the other photo's surface.
fn apart(si : u32, u : u32, v : u32, depth : f32) -> f32 {
  let s = srcs[si];
  let P = vec3<f32>((f32(u) - params.rcx) / params.rfx, (f32(v) - params.rcy) / params.rfy, 1.0) * depth;
  let c = vec3<f32>(dot(s.r0.xyz, P), dot(s.r1.xyz, P), dot(s.r2.xyz, P)) + s.t.xyz;
  if (c.z <= 1e-6) { return MOST_APART; }
  let q = floor(vec2<f32>(s.fx * c.x, s.fy * c.y) / c.z + vec2<f32>(s.cx, s.cy) + 0.5);
  if (q.x < 0.0 || q.y < 0.0 || q.x >= f32(s.w) || q.y >= f32(s.h)) { return MOST_APART; }
  let d = abs(bitcast<f32>(textureLoad(there, vec2<i32>(q), i32(si), 0).r));
  if (d == 0.0) { return MOST_APART; }
  let g = vec3<f32>((q.x - s.cx) / s.fx, (q.y - s.cy) / s.fy, 1.0) * d - s.t.xyz;
  let b = s.r0.xyz * g.x + s.r1.xyz * g.y + s.r2.xyz * g.z;
  if (b.z <= 1e-6) { return MOST_APART; }
  let o = vec2<f32>(params.rfx * b.x, params.rfy * b.y) / b.z + vec2<f32>(params.rcx - f32(u), params.rcy - f32(v));
  return min(length(o), MOST_APART);
}
fn bridged(i : u32) -> vec4<f32> { return bridges[i]; }
