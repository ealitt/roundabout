import { describe, expect, it } from 'vitest'
import { heed } from '../../src/engine/watch.js'
import { linkPhotos } from '../../src/engine/sparse/links.js'
import { errorAt, pointFrom } from '../../src/engine/sparse/points.js'
import { bestPartners, chance, largest } from '../../src/engine/sparse/shortlist.js'
import { spreadScore } from '../../src/engine/sparse/spread.js'

const K = { fx: 800, fy: 800, cx: 400, cy: 300 }
// Cameras side by side, looking along z.
const at = (x) => ({ R: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], t: [-x, 0, 0], K })
const see = (cam, [x, y, z]) => ({ cam, x: (K.fx * (x + cam.t[0])) / z + K.cx, y: (K.fy * y) / z + K.cy })

describe('a point from several photos', () => {
  const P = [0.2, -0.1, 5]
  const gates = { gate: 3, minAngle: 1.5 }
  it('is found where it is, from all views that agree', () => {
    const r = pointFrom([0, 0.4, 0.8, 1.2].map((x) => see(at(x), P)), gates)
    expect(r.views).toHaveLength(4)
    r.at.forEach((v, k) => expect(v).toBeCloseTo(P[k], 4))
  })
  it('leaves a wrong match out', () => {
    const views = [0, 0.4, 0.8, 1.2].map((x) => see(at(x), P))
    views[2].y += 60
    const r = pointFrom(views, gates)
    expect(r.views).toHaveLength(3)
    r.at.forEach((v, k) => expect(v).toBeCloseTo(P[k], 4))
  })
  it('is refused when the views are too close together', () => {
    expect(pointFrom([0, 0.02].map((x) => see(at(x), P)), gates)).toBe(null)
  })
  it('is never behind a camera', () => {
    expect(errorAt(at(0), 0, 0, -5, 400, 300)).toBe(Infinity)
  })
})

it('links every feature with its partners, both ways', () => {
  const ids = { img: (u) => 'abc'.indexOf(u) }
  const pairs = [
    { idA: 'a', idB: 'b', matches: [[0, 3], [2, 1]] },
    { idA: 'b', idB: 'c', matches: [[3, 5]] },
  ]
  const l = linkPhotos({ pairs, ids, count: 3 })
  const of = (i) => {
    const out = {}
    l.forEachFeature(i, (kp, from, to) => (out[kp] = Array.from({ length: to - from }, (_, k) => [l.photo[from + k], l.feature[from + k]])))
    return out
  }
  expect(of(1)).toEqual({ 1: [[0, 2]], 3: [[0, 0], [2, 5]] })
  expect(of(2)).toEqual({ 5: [[1, 3]] })
  expect([...l.neighbors(1)].sort()).toEqual([0, 2])
})

it('prefers known points all over the photo to as many in a corner', () => {
  const set = (step) => ({ xy: Float32Array.from({ length: 50 }, (_, i) => (i % 2 ? Math.floor(i / 10) : (i / 2) % 5) * step + 5) })
  const all = Array.from({ length: 25 }, (_, i) => i)
  expect(spreadScore(all, set(150), [800, 800])).toBeGreaterThan(spreadScore(all, set(5), [800, 800]) * 1.5)
})

describe('which photos to compare', () => {
  it('takes the largest features first', () => {
    const kp = new Float32Array(18)
    kp[4] = 2
    kp[10] = 9
    kp[16] = 5
    expect([...largest(kp, 2)]).toEqual([1, 2])
  })
  it('keeps a pair if either photo wants it, and neighbors in the row', () => {
    const p = bestPartners(4, [[0, 2, 30], [0, 3, 20], [1, 3, 8], [0, 1, 0], [1, 2, 0], [2, 3, 0]], 1)
    expect(p).toEqual([[0, 1], [0, 2], [0, 3], [1, 2], [1, 3], [2, 3]].filter(([a, b]) => b === a + 1 || (a === 0 && b > 1) || (a === 1 && b === 3)))
  })
  it('drops partners that score no better than chance', () => {
    const scores = [[0, 2, 40], [0, 3, 4], [0, 4, 4], [1, 3, 4], [1, 4, 4], [2, 4, 4]]
    expect(chance(scores)).toBe(4)
    const p = bestPartners(5, scores, 4, { sure: 1, floor: 8 })
    expect(p.length).toBeLessThan(bestPartners(5, scores, 4).length)
    expect(p).toContainEqual([0, 2])
  })
})

describe('waiting for the graphics card', () => {
  it('passes an answer on', async () => {
    expect(await heed(Promise.resolve(3), { ms: 50, tick: 10 })).toBe(3)
  })
  it('gives up after a silence', async () => {
    let told = 0
    await expect(heed(new Promise(() => {}), { ms: 40, tick: 10, quiet: () => told++ })).rejects.toThrow('stopped answering')
    expect(told).toBe(1)
  })
})
