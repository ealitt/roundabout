// Depth maps on the processor, several times faster than the engine's own kernel. The code
// that does the work is Rust (wasm/kernels/src/depth.rs). A patch in
// scripts/sync-engine.mjs makes the engine call this one.
import { computeDepthMap as engineDepthMap } from '../../../engine/src/core/sfm/reconstruction.js'
import { kernels, withMemory } from './kernels.js'

/**
 * The starting depths, with −1 where the pixel's view never enters the box around the
 * object. Such a pixel can't add to the model, and a wide shot has many of them.
 */
export function skipOutside(seedDepth, w, h, K, cam, box) {
  if (!cam || !box) return seedDepth ?? null
  const seed = seedDepth?.length >= w * h ? seedDepth.slice(0, w * h) : new Float32Array(w * h)
  const { R, t } = cam
  // Along each world axis: the box from the camera's center, and how fast a view moves.
  const lo = [], hi = [], du = [], dv = [], d0 = []
  for (let a = 0; a < 3; a++) {
    const center = -(R[0][a] * t[0] + R[1][a] * t[1] + R[2][a] * t[2])
    lo[a] = box.min[a] - center
    hi[a] = box.max[a] - center
    du[a] = R[0][a] / K.fx
    dv[a] = R[1][a] / K.fy
    d0[a] = R[2][a] - du[a] * K.cx - dv[a] * K.cy
  }
  for (let v = 0, i = 0; v < h; v++) {
    for (let u = 0; u < w; u++, i++) {
      let near = 0
      let far = Infinity
      for (let a = 0; a < 3; a++) {
        const d = du[a] * u + dv[a] * v + d0[a]
        const t0 = lo[a] / d
        const t1 = hi[a] / d
        near = Math.max(near, Math.min(t0, t1))
        far = Math.min(far, Math.max(t0, t1))
      }
      if (!(near <= far)) seed[i] = -1
    }
  }
  return seed
}

/** Same call and result as the engine's computeDepthMap; what this kernel does not know goes there. */
export async function computeDepthMap(refGray, refW, refH, refK, sources, opts = {}) {
  const X = await kernels()
  const plain = opts.viewSelection !== 'acmh' && !opts.prior && !opts.seedNormals && !(opts.geomWeight > 0)
  const n = Math.min(16, sources.length)
  const npix = refW * refH
  if (!n || !npix) return null
  if (!X || !plain) return engineDepthMap(refGray, refW, refH, refK, sources, opts)

  const srcs = sources.slice(0, n)
  const seedDepth = skipOutside(opts.seedDepth, refW, refH, refK, opts.cam, opts.box)
  const total = srcs.reduce((sum, s) => sum + s.w * (s.h + 1), npix)
  const masked = srcs.some((s) => s.mask)
  const params = [
    refK.fx, refK.fy, refK.cx, refK.cy,
    opts.depthMin, opts.depthMax, opts.perturbStart ?? 1, opts.sigmaSpatial ?? 0, opts.sigmaColor ?? 0,
    ...srcs.flatMap(({ w, h, K, R, t }) => [w, h, K.fx, K.fy, K.cx, K.cy, ...R[0], ...R[1], ...R[2], ...t]),
  ]
  const seeded = seedDepth?.length >= npix
  return withMemory(X, (take) => {
    const pGray = take(total)
    const pMask = masked ? take(total - npix) : 0
    const pParams = take(4 * params.length)
    const pSeed = seeded ? take(4 * npix) : 0
    const pOut = take(20 * npix)
    // Views only now: an allocation can move the memory.
    const u8 = new Uint8Array(X.memory.buffer)
    u8.set(refGray.subarray(0, npix), pGray)
    let at = npix
    for (const s of srcs) {
      const len = s.w * s.h
      u8.set(s.gray.subarray(0, len), pGray + at)
      // One spare row, so that a sample on the last one can read the row below it.
      u8.copyWithin(pGray + at + len, pGray + at + len - s.w, pGray + at + len)
      if (pMask) {
        const m = pMask + at - npix
        if (s.mask) u8.set(s.mask.subarray(0, len), m)
        u8.fill(0, m + (s.mask ? len : 0), m + len + s.w)
      }
      at += len + s.w
    }
    const f32 = new Float32Array(X.memory.buffer)
    f32.set(params, pParams / 4)
    if (pSeed) f32.set(seedDepth.subarray(0, npix), pSeed / 4)
    const ok = X.depth_map(
      pGray, refW, refH, n, pMask, pParams, pSeed,
      opts.window ?? 3, Math.max(1, opts.windowStep | 0), opts.iterations ?? 3, opts.bestK ?? 3, (opts.seed ?? 1) | 0, pOut,
    )
    if (!ok) return null
    const out = new Float32Array(X.memory.buffer, pOut, 5 * npix)
    return {
      depth: out.slice(0, npix),
      cost: out.slice(npix, 2 * npix),
      normals: out.slice(2 * npix),
      width: refW,
      height: refH,
    }
  })
}
