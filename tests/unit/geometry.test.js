import { describe, expect, it } from 'vitest'
import { focusOf, spreadViews } from '../../src/geometry/cameras.js'
import { prepareObject, spreadColor } from '../../src/geometry/finish.js'
import { cutPlane, dropCrumbs, inspect, weld } from '../../src/geometry/solid.js'
import { findTable, footprint, seeded } from '../../src/geometry/table.js'

export function box(sx, sy, sz, n = 4) {
  // A closed box made of n×n quads a side, welded.
  const pos = []
  const idx = []
  const face = (o, u, v) => {
    const start = pos.length / 3
    for (let i = 0; i <= n; i++) for (let j = 0; j <= n; j++) pos.push(...o.map((c, a) => c + (u[a] * i) / n + (v[a] * j) / n))
    for (let i = 0; i < n; i++)
      for (let j = 0; j < n; j++) {
        const a = start + i * (n + 1) + j
        idx.push(a, a + n + 1, a + n + 2, a, a + n + 2, a + 1)
      }
  }
  face([0, 0, 0], [0, sy, 0], [sx, 0, 0])
  face([0, 0, sz], [sx, 0, 0], [0, sy, 0])
  face([0, 0, 0], [sx, 0, 0], [0, 0, sz])
  face([0, sy, 0], [0, 0, sz], [sx, 0, 0])
  face([0, 0, 0], [0, 0, sz], [0, sy, 0])
  face([sx, 0, 0], [0, sy, 0], [0, 0, sz])
  return weld({ pos: Float64Array.from(pos), idx: Uint32Array.from(idx) }, 1e-6)
}

// Cameras in a ring around the origin, in a frame turned by a fixed rotation.
function scene({ tilt = 0.7 } = {}) {
  const random = seeded(3)
  const [c, s] = [Math.cos(tilt), Math.sin(tilt)]
  const world = ([x, y, z]) => [x, c * y - s * z + 2, s * y + c * z - 1]
  const turn = ([x, y, z]) => [x, c * y - s * z, s * y + c * z]
  const pos = []
  const nrm = []
  const col = []
  const add = (p, n, k) => {
    pos.push(...world(p.map((v) => v + (random() - 0.5) * 0.004)))
    nrm.push(...turn(n))
    col.push(...k)
  }
  for (let i = 0; i < 40000; i++) {
    const [x, y] = [(random() - 0.5) * 4, (random() - 0.5) * 4]
    if (x * x + y * y > 0.45 ** 2) add([x, y, 0], [0, 0, 1], [200, 200, 200])
  }
  // A cylinder, radius 0.5, height 0.8, on the table.
  for (let i = 0; i < 20000; i++) {
    const a = random() * 2 * Math.PI
    add([0.5 * Math.cos(a), 0.5 * Math.sin(a), random() * 0.8], [Math.cos(a), Math.sin(a), 0], [150, 60, 40])
    const r = 0.5 * Math.sqrt(random())
    if (i % 2) add([r * Math.cos(a), r * Math.sin(a), 0.8], [0, 0, 1], [150, 60, 40])
  }
  // Something else on the table, far from the middle.
  for (let i = 0; i < 3000; i++) add([1.6 + random() * 0.2, 1.6 + random() * 0.2, random() * 0.3], [0, 0, 1], [0, 0, 255])
  const cameras = Array.from({ length: 30 }, (_, i) => {
    const a = (i / 30) * 2 * Math.PI
    const at = [3 * Math.cos(a), 3 * Math.sin(a), 1.8]
    const d = [-at[0], -at[1], 0.35 - at[2]]
    const l = Math.hypot(...d)
    return { center: world(at), dir: turn(d.map((v) => v / l)), up: turn([0, 0, 1]), f: 1000, half: 450 }
  })
  return { cloud: { count: pos.length / 3, pos: Float64Array.from(pos), nrm: Float32Array.from(nrm), col: Uint8Array.from(col) }, cameras }
}

describe('finding the object', () => {
  it('finds the point the photos look at', () => {
    const { cameras } = scene()
    const f = focusOf(cameras)
    const [c, s] = [Math.cos(0.7), Math.sin(0.7)]
    ;[0, -s * 0.35 + 2, c * 0.35 - 1].forEach((v, i) => expect(f.center[i]).toBeCloseTo(v, 3))
  })

  it('keeps the whole object when half of the photos are close-ups', () => {
    const { cameras } = scene()
    const near = cameras.map((c, i) => (i % 2 ? { ...c, center: c.center.map((v, a) => v + c.dir[a] * Math.hypot(...c.center) * 0.6) } : c))
    expect(focusOf(near).radius).toBeGreaterThan(focusOf(cameras).radius * 0.95)
  })

  it('keeps the object, drops the table and its neighbor, and adds a base', () => {
    const { cloud, cameras } = scene()
    const r = prepareObject({ cloud, cameras, focus: focusOf(cameras) })
    expect(r.report).toMatchObject({ table: true, isolated: true, base: true })
    expect(r.height).toBeGreaterThan(0.78)
    expect(r.height).toBeLessThan(0.82)
    let wide = 0
    for (let i = 0; i < r.points.count; i++) wide = Math.max(wide, Math.hypot(r.points.pos[i * 3], r.points.pos[i * 3 + 1]))
    expect(wide).toBeLessThan(0.56)
  })

  it('gives the same answer twice', () => {
    const { cloud, cameras } = scene()
    const run = () => prepareObject({ cloud, cameras, focus: focusOf(cameras) }).points.pos
    expect(run()).toEqual(run())
  })
})

describe('a small patch of table', () => {
  // A tall drum on a board that holds 8% of the points, as when photos stay close.
  const random = seeded(3)
  const pts = []
  for (let i = 0; i < 9200; i++) {
    const a = random() * 6.283
    pts.push(0.6 * Math.cos(a), 0.6 * Math.sin(a), random() * 1.6 - 0.8)
  }
  for (let i = 0; i < 800; i++) {
    const a = random() * 6.283
    const r = 0.62 + random() * 0.3
    pts.push(r * Math.cos(a), r * Math.sin(a), -0.8 + (random() - 0.5) * 0.01)
  }
  const cams = Array.from({ length: 24 }, (_, i) => [3 * Math.cos(i / 3.8), 3 * Math.sin(i / 3.8), 0.4 + (i % 3)])
  it('is found whatever the random start', () => {
    for (const s of [1, 2, 3, 4, 5]) {
      const t = findTable(Float64Array.from(pts), cams, 1, { random: seeded(s) })
      expect(t?.normal[2]).toBeGreaterThan(0.999)
      expect(t.offset).toBeCloseTo(-0.8, 2)
    }
  })
})

describe('views for depth maps', () => {
  const ring = Array.from({ length: 40 }, (_, i) => ({ uuid: `c${i}`, center: [Math.cos((i * Math.PI) / 20), Math.sin((i * Math.PI) / 20), 0] }))
  it('keeps every view when there are few', () => expect(spreadViews(ring, 60)).toHaveLength(40))
  it('spreads the ones it keeps around the object', () => {
    const at = spreadViews(ring, 8).map((id) => Number(id.slice(1))).sort((a, b) => a - b)
    expect(new Set(at).size).toBe(8)
    expect(Math.max(...at.map((v, i) => (at[(i + 1) % 8] - v + 40) % 40))).toBeLessThanOrEqual(5)
  })
})

describe('the underside', () => {
  // A wide disc on a narrow foot: photos see the table under the rim.
  const disc = (seen) => {
    const pts = []
    const keep = []
    const add = (x, y, z, k) => (pts.push(x, y, z), keep.push(k))
    for (let a = 0; a < 720; a++) for (let j = 0; j < 6; j++) add(Math.cos(a / 114.6), Math.sin(a / 114.6), 0.1 + j * 0.02, 1)
    if (seen) for (let x = -1.2; x < 1.2; x += 0.015) for (let y = -1.2; y < 1.2; y += 0.015) if (Math.hypot(x, y) > 0.5) add(x, y, 0.001, 0)
    return footprint(Float64Array.from(pts), Uint8Array.from(keep), keep.length, { cell: 0.04, height: 1, floor: 0.02 })
  }
  const widest = (xy) => xy.reduce((m, _, i) => (i % 2 ? m : Math.max(m, Math.hypot(xy[i], xy[i + 1]))), 0)
  it('fills the lowest slice when nothing else is known', () => expect(widest(disc(false))).toBeGreaterThan(0.85))
  it('never stands where a photo saw the table', () => expect(widest(disc(true))).toBeLessThan(0.62))
  it('takes its color from around it', () => {
    const b = box(1, 1, 1, 4)
    const n = b.pos.length / 3
    const col = new Uint8Array(n * 3)
    for (let i = 0; i < n; i++) col.set(b.pos[i * 3 + 2] < 0.6 ? [180, 180, 180] : [90, 40, 20], i * 3)
    const out = spreadColor({ ...b, col }).col
    for (let i = 0; i < n; i++) expect([...out.slice(i * 3, i * 3 + 3)]).toEqual([90, 40, 20])
  })
})

describe('cutting and closing', () => {
  it('measures a closed box', () => {
    const r = inspect(box(2, 3, 4))
    expect(r.closed).toBe(true)
    expect(r.volume).toBeCloseTo(24, 6)
    expect(r.size).toEqual([2, 3, 4])
  })

  it.each([[[0, 0, 1], 1.1], [[0, 0, -1], -1.7], [[1, 0, 0], 0.5], [[0.6, 0, 0.8], 1.9]])('stays closed when cut along %j', (n, d) => {
    const r = inspect(cutPlane(box(2, 3, 4), n, d).mesh)
    expect(r.openEdges).toBe(0)
    expect(r.volume).toBeGreaterThan(0)
    expect(r.volume).toBeLessThan(24)
  })

  it('cuts the right amount off', () => {
    expect(inspect(cutPlane(box(2, 3, 4), [0, 0, 1], 1).mesh).volume).toBeCloseTo(18, 5)
  })

  it('closes a cut with a hole in it', () => {
    // A box with a smaller box-shaped hollow inside.
    const outer = box(4, 4, 4)
    const inner = box(2, 2, 2)
    const flip = new Uint32Array(inner.idx.length)
    for (let t = 0; t < flip.length; t += 3) flip.set([inner.idx[t], inner.idx[t + 2], inner.idx[t + 1]], t)
    const k = outer.pos.length / 3
    const both = { pos: Float64Array.from([...outer.pos, ...Array.from(inner.pos, (v) => v + 1)]), idx: Uint32Array.from([...outer.idx, ...Array.from(flip, (v) => v + k)]) }
    const r = inspect(cutPlane(both, [0, 0, 1], 2.03).mesh)
    expect(r.openEdges).toBe(0)
    expect(r.volume).toBeCloseTo(16 * 1.97 - 4 * 0.97, 4)
  })

  it('drops small loose pieces', () => {
    const a = box(2, 2, 2, 8)
    const b = box(0.1, 0.1, 0.1, 1)
    const k = a.pos.length / 3
    const both = { pos: Float64Array.from([...a.pos, ...Array.from(b.pos, (v) => v + 5)]), idx: Uint32Array.from([...a.idx, ...Array.from(b.idx, (v) => v + k)]) }
    expect(inspect(dropCrumbs(both)).size).toEqual([2, 2, 2])
  })
})
