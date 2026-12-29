import { readFileSync } from 'node:fs'
import { beforeAll, describe, expect, it } from 'vitest'
import { depthScene } from '../fixtures/depthScene.js'
import { kernels, loadKernels } from '../../src/engine/kernels/kernels.js'
import { computeDepthMap, skipOutside } from '../../src/engine/kernels/depth.js'
import { matchBytes } from '../../src/engine/kernels/matching.js'
import { agreement, halfKernel, thin } from '../../src/engine/sift/siftGpu.js'

beforeAll(() => loadKernels(readFileSync(new URL('../../src/engine/kernels/kernels.wasm', import.meta.url))))

describe('depth kernel', () => {
  const s = depthScene({ width: 120, height: 90 })
  const run = (opts) => computeDepthMap(s.gray, s.w, s.h, s.K, s.sources, { ...s.opts, ...opts })

  it('finds the depth of a known scene', async () => {
    const r = await run()
    let seen = 0
    let right = 0
    s.truth.forEach((d, i) => {
      if (!(d > 0) || r.cost[i] > 0.4) return
      seen++
      if (Math.abs(r.depth[i] / d - 1) < 0.02) right++
    })
    expect(seen).toBeGreaterThan(s.truth.length * 0.5)
    expect(right / seen).toBeGreaterThan(0.9)
    // Normals are unit length and face the camera.
    const i = 45 * 120 + 60
    const n = r.normals.subarray(3 * i, 3 * i + 3)
    expect(Math.hypot(...n)).toBeCloseTo(1, 4)
    expect(n[2]).toBeLessThan(0)
  })

  it('leaves out what a mask covers', async () => {
    const mask = new Uint8Array(s.w * s.h).fill(1)
    const r = await computeDepthMap(s.gray, s.w, s.h, s.K, s.sources.map((v) => ({ ...v, mask })), s.opts)
    expect(Math.min(...r.cost)).toBe(2)
  })

  it('leaves out pixels that never see the box', async () => {
    const cam = { R: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], t: [0, 0, 0] }
    const box = { min: [-1, -1, 4], max: [1, 1, 6] }
    const seed = skipOutside(null, s.w, s.h, s.K, cam, box)
    expect(seed[0]).toBe(-1)
    expect(seed[45 * 120 + 60]).toBe(0)
    const r = await run({ cam, box })
    expect(r.depth[0]).toBe(0)
    expect(r.cost[0]).toBe(2)
    expect(r.depth[45 * 120 + 60]).toBeGreaterThan(3)
  })
})

describe('byte matching', () => {
  // The plain rule, in whole numbers.
  const slow = (a, b, ratio) => {
    const n = (d) => d.length / 128
    const dist = (i, j) => {
      let t = 0
      for (let k = 0; k < 128; k++) t += (a[i * 128 + k] - b[j * 128 + k]) ** 2
      return t
    }
    const best = (count, d) => {
      let [b1, d1, d2] = [-1, Infinity, Infinity]
      for (let j = 0; j < count; j++) {
        const t = d(j)
        if (t < d1) [b1, d1, d2] = [j, t, d1]
        else if (t < d2) d2 = t
      }
      return d1 < ratio * ratio * d2 ? [b1, d1] : null
    }
    const out = []
    for (let i = 0; i < n(a); i++) {
      const f = best(n(b), (j) => dist(i, j))
      if (!f || best(n(a), (k) => dist(k, f[0]))?.[0] !== i) continue
      out.push(i, f[0], Math.sqrt(f[1]) / 512)
    }
    return out
  }

  it('gives the matches of the plain rule, whatever the counts', async () => {
    let s = 7
    const rnd = () => (s = (s * 48271) % 2147483647) / 2147483647
    for (const [na, nb] of [[61, 70], [4, 1], [1, 3], [66, 131]]) {
      const a = Uint8Array.from({ length: na * 128 }, () => rnd() ** 3 * 200)
      const b = Uint8Array.from({ length: nb * 128 }, (_, i) => (i < na * 64 ? a[i] * 0.9 : rnd() ** 3 * 200))
      const got = await matchBytes(a, b, { dim: 128, ratioThreshold: 0.8, crossCheck: true })
      const want = slow(a, b, 0.8)
      expect(got.length).toBe(want.length)
      want.forEach((v, i) => expect(got[i]).toBeCloseTo(v, 4))
    }
  })

  it('leaves other descriptors to the engine', async () => {
    expect(await matchBytes(new Float32Array(128), new Float32Array(128), { dim: 128, ratioThreshold: 0.8 })).toBe(null)
  })

  it('gives its memory back', async () => {
    const X = await kernels()
    const d = Uint8Array.from({ length: 400 * 128 }, (_, i) => i % 251)
    const go = () => matchBytes(d, d, { dim: 128, ratioThreshold: 0.8, crossCheck: true })
    for (let i = 0; i < 5; i++) await go()
    const size = X.memory.buffer.byteLength
    for (let i = 0; i < 200; i++) await go()
    expect(X.memory.buffer.byteLength).toBe(size)
  })
})

describe('keypoints on the graphics card, the parts beside it', () => {
  it('blurs with a kernel that adds up to one', () => {
    const k = halfKernel(1.6)
    expect(k.length).toBe(6)
    expect(k[0] + 2 * k.slice(1).reduce((a, b) => a + b)).toBeCloseTo(1, 6)
  })
  it('keeps the strongest of near doubles', () => {
    const p = (px, py, contrast) => ({ px, py, contrast })
    const { kept, dropped } = thin([p(10, 10, 0.1), p(11, 10, 0.3), p(30, 30, 0.2)])
    expect(kept.map((k) => k.contrast)).toEqual([0.3, 0.2])
    expect(dropped).toBe(1)
  })
  it('sees when two answers differ', () => {
    const one = new Float32Array(135)
    one.set([5, 5, 2, 0.1, 0])
    one[5] = 1
    const other = one.slice()
    expect(agreement(one, other)).toBe(1)
    other[0] = 9
    expect(agreement(one, other)).toBe(0)
  })
})
