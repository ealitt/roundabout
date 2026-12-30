// Products of floats, for Apple's chips: they have no instruction for bytes, and whole numbers
// multiply at a fraction of the speed there. Every sum stays below 2^24, so floats are exact.
alias Acc = f32;
fn dec(v: vec4<u32>) -> mat4x4<f32> {
  return mat4x4<f32>(vec4<f32>(unpack4xU8(v.x)), vec4<f32>(unpack4xU8(v.y)), vec4<f32>(unpack4xU8(v.z)), vec4<f32>(unpack4xU8(v.w)));
}
fn dotv(a: mat4x4<f32>, b: mat4x4<f32>) -> Acc {
  return dot(a[0], b[0]) + dot(a[1], b[1]) + dot(a[2], b[2]) + dot(a[3], b[3]);
}
fn dots(acc: vec4<Acc>) -> vec4<f32> { return acc; }
