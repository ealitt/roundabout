import { describe, expect, it } from 'vitest'
import { trimHalo } from '../../src/engine/halo.js'

/** A brown square at depth 1 before a red wall at depth 2, with its depth spilled `rim` px outwards. */
function scene({ rim, wall = [200, 30, 30], square = [90, 60, 40] }) {
  const [w, h] = [80, 60]
  const depth = new Float32Array(w * h)
  const rgb = new Uint8Array(w * h * 3)
  const inside = (x, y, m) => x >= 25 - m && x < 55 + m && y >= 18 - m && y < 42 + m
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    depth[y * w + x] = inside(x, y, rim) ? 1 : 2
    rgb.set(inside(x, y, 0) ? square : wall, (y * w + x) * 3)
  }
  const count = (m) => depth.reduce((n, d, i) => n + (d === 1 && inside(i % w, Math.floor(i / w), m) ? 1 : 0), 0)
  return { depth, rgb, w, h, count }
}

describe('background glued to an outline', () => {
  it('is taken off, and the object stays whole', () => {
    const s = scene({ rim: 4 })
    trimHalo(s.depth, s.rgb, s.w, s.h)
    expect(s.count(0)).toBe(30 * 24)
    expect(s.depth.filter((d) => d === 1).length).toBeLessThan(30 * 24 * 1.02)
  })
  it('leaves a clean outline alone', () => {
    const s = scene({ rim: 0 })
    expect(trimHalo(s.depth, s.rgb, s.w, s.h)).toBe(0)
  })
  it('leaves an object alone that looks like its background', () => {
    const s = scene({ rim: 0, wall: [92, 63, 41] })
    expect(trimHalo(s.depth, s.rgb, s.w, s.h)).toBe(0)
  })
})
