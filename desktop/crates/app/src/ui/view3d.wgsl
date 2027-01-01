struct Look {
    all: mat4x4<f32>,
    turn: mat4x4<f32>,
    lo: vec4<f32>,
    hi: vec4<f32>,
    light: vec4<f32>,
    page: vec4<f32>,
    ground: vec4<f32>,
}
@group(0) @binding(0) var<uniform> look: Look;
@group(1) @binding(0) var skin: texture_2d<f32>;
@group(1) @binding(1) var how: sampler;
// Directions finer than the surface, as the clean-up keeps them; one flat dot otherwise.
@group(1) @binding(2) var bumps: texture_2d<f32>;

struct In {
    @location(0) pos: vec3<f32>,
    @location(1) nrm: vec3<f32>,
    @location(2) col: vec4<f32>,
    @location(3) uv: vec2<f32>,
}
struct Out {
    @builtin(position) at: vec4<f32>,
    @location(0) nrm: vec3<f32>,
    @location(1) col: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) here: vec3<f32>,
}

@vertex fn solid(v: In) -> Out {
    var o: Out;
    let p = (look.turn * vec4(v.pos, 1.0)).xyz;
    o.at = look.all * vec4(p, 1.0);
    o.nrm = (look.turn * vec4(v.nrm, 0.0)).xyz;
    o.col = v.col;
    o.uv = v.uv;
    o.here = p;
    return o;
}
@fragment fn shade(o: Out, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let tint = textureSample(skin, how, o.uv).rgb * o.col.rgb;
    if (any(o.here < look.lo.xyz) || any(o.here > look.hi.xyz)) {
        discard;
    }
    let fine = textureSample(bumps, how, o.uv).xyz * 2.0 - 1.0;
    // Which way the picture runs across the surface here.
    let ax = dpdx(o.here); let ay = dpdy(o.here);
    let ux = dpdx(o.uv); let uy = dpdy(o.uv);
    var n = normalize(o.nrm);
    let turn = ux.x * uy.y - uy.x * ux.y;
    if (look.page.w < 0.5 && turn != 0.0 && dot(fine.xy, fine.xy) > 0.0002) {
        let along = (ax * uy.y - ay * ux.y) * sign(turn);
        let down = (ay * ux.x - ax * uy.x) * sign(turn);
        let t = along - n * dot(n, along);
        if (dot(t, t) > 0.0) {
            let r = normalize(t);
            var u = cross(n, r);
            if (dot(u, down) > 0.0) { u = -u; }
            n = normalize(r * fine.x + u * fine.y + n * fine.z);
        }
    }
    let l = max(dot(n, look.light.xyz), 0.0);
    // The inside shows only where the crop box cuts: a flat, plain color, as the cap will be.
    if (!front) {
        return vec4(vec3(0.62, 0.66, 0.65), 1.0);
    }
    if (look.page.w > 0.5) {
        return vec4(vec3(0.80, 0.80, 0.78) * (0.3 + 0.75 * l), 1.0);
    }
    return vec4(tint * (0.68 + 0.38 * l), 1.0);
}

@vertex fn speck(v: In, @builtin(vertex_index) i: u32) -> Out {
    var o: Out;
    let c = vec2(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
    let p = look.all * vec4(v.pos, 1.0);
    // Places photos were taken from come with a direction, and are drawn larger.
    let s = look.page.z * select(0.5, 1.6, v.nrm.x > 0.5);
    o.at = p + vec4(c * s / look.page.xy * 2.0 * p.w, 0.0, 0.0);
    o.col = v.col;
    o.here = v.pos;
    return o;
}
@vertex fn thread(v: In) -> Out {
    var o: Out;
    o.at = look.all * vec4(v.pos, 1.0);
    o.col = vec4(look.ground.rgb, look.ground.a * v.col.a);
    o.here = v.pos;
    return o;
}
// The edges of the faces, drawn a hair in front of them.
@vertex fn edge(v: In) -> Out {
    var o: Out;
    let p = (look.turn * vec4(v.pos, 1.0)).xyz;
    o.at = look.all * vec4(p, 1.0);
    o.at.z -= 0.0002 * o.at.w;
    o.nrm = (look.turn * vec4(v.nrm, 0.0)).xyz;
    o.here = p;
    return o;
}
@fragment fn ink(o: Out) -> @location(0) vec4<f32> {
    if (any(o.here < look.lo.xyz) || any(o.here > look.hi.xyz)) {
        discard;
    }
    return vec4(0.05, 0.16, 0.14, 0.3);
}
@fragment fn plain(o: Out) -> @location(0) vec4<f32> {
    return o.col;
}
