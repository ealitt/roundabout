// Products of bytes, for cards with an instruction for four at once.
alias Acc = u32;
fn dec(v: vec4<u32>) -> vec4<u32> { return v; }
fn dotv(a: vec4<u32>, b: vec4<u32>) -> Acc {
  return dot4U8Packed(a.x, b.x) + dot4U8Packed(a.y, b.y) + dot4U8Packed(a.z, b.z) + dot4U8Packed(a.w, b.w);
}
fn dots(acc: vec4<Acc>) -> vec4<f32> { return vec4<f32>(acc); }
