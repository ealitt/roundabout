import { describe, expect, it } from 'vitest'
import { carve, depthPictures, fillFromCarve, insideMasks, viewOf } from '../../src/geometry/carve.js'
import { focusOf } from '../../src/geometry/cameras.js'
import { prepareObject } from '../../src/geometry/finish.js'
import { promptFor } from '../../src/segment/prompts.js'
import { steadyFetch } from '../../src/segment/steady.js'
import { tidy } from '../../src/segment/tidy.js'
import { checkLever, getLever, LEVERS, tuned } from '../../src/engine/levers.js'
import { getQuality, QUALITY_LEVELS } from '../../src/engine/quality.js'
import { exifOf } from '../../src/segment/exif.js'
import { withExif } from './outline.helpers.js'

const FRAME = { R: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], center: [0, 0, 0] }
const unit = (v) => v.map((x) => x / Math.hypot(...v))
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
/** A camera at `eye` that looks at the middle. */
function camera(eye) {
  const f = unit(eye.map((v) => -v))
  const r = unit(cross(f, [0, 0, 1]))
  const d = cross(f, r)
  const R = [r, d, f]
  return { R, t: R.map((row) => -(row[0] * eye[0] + row[1] * eye[1] + row[2] * eye[2])), lens: { fx: 200, fy: 200, cx: 100, cy: 100, width: 200, height: 200 } }
}
/** A ball of radius 1 whose top was never measured, and a ring of photos from a little above. */
const cams = Array.from({ length: 16 }, (_, i) => camera([4 * Math.cos((i * Math.PI) / 8), 4 * Math.sin((i * Math.PI) / 8), 1.2]))
const views = cams.map((c) => viewOf(c, FRAME))
const pos = []
const nrm = []
for (let i = 0; i < 6000; i++) {
  const z = 1 - (2 * (i + 0.5)) / 6000
  if (z > 0.75) continue
  const a = i * 2.399963
  const p = [Math.sqrt(1 - z * z) * Math.cos(a), Math.sqrt(1 - z * z) * Math.sin(a), z]
  pos.push(...p)
  nrm.push(...p)
}
const cloud = { pos: Float32Array.from(pos), nrm: Float32Array.from(nrm), count: pos.length / 3 }
/** What a perfect outline of that ball looks like: cast a ray per cell. */
function ballMask(cam, w = 128) {
  const data = new Uint8Array(w * w)
  const eye = [0, 1, 2].map((k) => -(cam.R[0][k] * cam.t[0] + cam.R[1][k] * cam.t[1] + cam.R[2][k] * cam.t[2]))
  for (let y = 0; y < w; y++)
    for (let x = 0; x < w; x++) {
      const a = (((x + 0.5) / w) * 200 - 100) / 200
      const b = (((y + 0.5) / w) * 200 - 100) / 200
      const dir = unit([0, 1, 2].map((k) => cam.R[0][k] * a + cam.R[1][k] * b + cam.R[2][k]))
      const along = -(dir[0] * eye[0] + dir[1] * eye[1] + dir[2] * eye[2])
      data[y * w + x] = eye[0] ** 2 + eye[1] ** 2 + eye[2] ** 2 - along ** 2 < 1 ? 1 : 0
    }
  return { w, h: w, data }
}
const masks = cams.map((c) => ballMask(c))
const pictures = depthPictures({ ...cloud, views })

describe('filling what no photo saw', () => {
  const grid = carve({ lo: [-1.5, -1.5, -1.5], hi: [1.5, 1.5, 1.5], cells: 72, views, pictures, masks })
  const extra = fillFromCarve(grid, { pos: cloud.pos, count: cloud.count, reach: 3 })
  it('puts points over the missing top, close to the real ball', () => {
    expect(extra.count).toBeGreaterThan(30)
    let top = 0
    let off = 0
    for (let i = 0; i < extra.count; i++) {
      const [x, y, z] = extra.pos.subarray(i * 3, i * 3 + 3)
      off += Math.abs(Math.hypot(x, y, z) - 1)
      if (z > 0.7) top++
    }
    expect(top / extra.count).toBeGreaterThan(0.7)
    // The photos look from the side, so the hull may stand a little above the crown.
    expect(off / extra.count).toBeLessThan(0.15)
  })
  it('drops points outside the outlines', () => {
    const some = Float32Array.from([0.9, 0, 0, 0, 0.5, 0.5, 1.6, 0, 0, 0, -1.7, 0.2])
    expect([...insideMasks({ pos: some, count: 4, views, masks })]).toEqual([1, 1, 0, 0])
  })
})

describe('outlines that disagree', () => {
  const cameras = cams.map((c, i) => {
    const center = [0, 1, 2].map((k) => -(c.R[0][k] * c.t[0] + c.R[1][k] * c.t[1] + c.R[2][k] * c.t[2]))
    return { ...c, uuid: `u${i}`, name: `p${i}`, center, dir: c.R[2], up: c.R[1].map((v) => -v), f: 200, half: 100 }
  })
  const run = (given) => prepareObject({ cloud: { ...cloud, pos: Float64Array.from(cloud.pos) }, cameras, focus: focusOf(cameras), masks: given }).report
  // A box in the corner of the photo, where the ball is not.
  const wrong = { w: 128, h: 128, data: Uint8Array.from({ length: 128 * 128 }, (_, i) => (i % 128 > 110 && i > 110 * 128 ? 1 : 0)) }
  it('leaves out the one around the wrong thing', () => {
    expect(run({ p0: masks[0], p5: wrong, p10: masks[10] }).cut).toBe(true)
  })
  it('uses none when most are wrong', () => {
    expect(run({ p0: masks[0], p5: wrong, p10: wrong }).cut).toBe(false)
  })
})

describe('telling the outline step where the object is', () => {
  it('gives a box around the points and spots on the object', () => {
    const p = promptFor(views[0], pictures[0], cloud)
    const [u0, v0, u1, v1] = p.box
    expect(u0).toBeGreaterThan(0.15)
    expect(u1).toBeLessThan(0.85)
    expect(v1 - v0).toBeGreaterThan(0.3)
    const { w, data } = masks[0]
    for (const [u, v] of p.points) expect(data[Math.floor(v * w) * w + Math.floor(u * w)]).toBe(1)
  })
  it('drops specks and closes pinholes, and leaves the object alone', () => {
    const w = 40
    const m = new Uint8Array(w * w)
    for (let y = 8; y < 30; y++) for (let x = 8; x < 30; x++) m[y * w + x] = 1
    m[15 * w + 15] = 0
    m[2 * w + 2] = 1
    const t = tidy(m, w, w)
    expect(t[15 * w + 15]).toBe(1)
    expect(t[2 * w + 2]).toBe(0)
    expect(t.reduce((a, b) => a + b, 0)).toBe(22 * 22)
  })
})

describe('the full set of controls', () => {
  it('starts every control inside its range at every level', () => {
    for (const { id: level } of QUALITY_LEVELS)
      for (const lever of LEVERS) expect(checkLever(lever.id, lever.get(getQuality(level))), `${level} ${lever.id}`).toEqual(lever.get(getQuality(level)))
  })
  it('changes only what was asked', () => {
    const level = getQuality('medium')
    const own = tuned(level, { depthSize: 1000, mesh: 9 })
    expect(own.depth).toEqual({ ...level.depth, maxDim: 1000 })
    expect(own.mesh).toBe(9)
    expect(own.frames).toBe(level.frames)
    expect(tuned(level, {})).toEqual(level)
  })
  it('refuses a value that does not fit, with the range', () => {
    expect(() => checkLever('mesh', 40)).toThrow('5 to 10')
    expect(() => checkLever('speed', 1)).toThrow('no control')
    expect(checkLever('mesh', null)).toBe(null)
    expect(getLever('fill').toggle).toBe(true)
  })
})

describe('keeping the lens facts of a painted photo', () => {
  it('copies them and says the photo is upright', async () => {
    const part = await exifOf(new Blob([withExif(6)]))
    expect(String.fromCharCode(...part.subarray(4, 8))).toBe('Exif')
    expect(new DataView(part.buffer).getUint16(10 + 8 + 2 + 8, true)).toBe(1)
    expect(await exifOf(new Blob([Uint8Array.of(0x89, 0x50, 0x4e, 0x47)]))).toBe(null)
  })
})

describe('a download over a bad line', () => {
  const file = Uint8Array.from({ length: 40 * 1024 * 1024 }, (_, i) => i % 251)
  const host = ({ ranges = true, breaks = [] } = {}) => {
    let calls = 0
    return async (url, { headers }) => {
      if (breaks.includes(calls++)) throw new TypeError('network error')
      if (!ranges) return new Response(file)
      const [from, to] = headers.Range.slice(6).split('-').map(Number)
      return new Response(file.slice(from, to + 1), { status: 206, headers: { 'content-range': `bytes ${from}-${to}/${file.length}` } })
    }
  }
  const same = async (r) => Buffer.compare(Buffer.from(await r.arrayBuffer()), Buffer.from(file)) === 0
  it('goes on from where it broke off', async () => {
    const seen = []
    const r = await steadyFetch('https://a.test/model.onnx', { get: host({ breaks: [1] }), onFraction: (f) => seen.push(f) })
    expect(await same(r)).toBe(true)
    expect(seen.at(-1)).toBe(1)
  })
  it('takes the whole file from a host that knows no pieces', async () => {
    expect(await same(await steadyFetch('https://a.test/model.onnx', { get: host({ ranges: false }) }))).toBe(true)
  })
  it('gives up at once on a missing file', async () => {
    let calls = 0
    await expect(steadyFetch('https://a.test/none.onnx', { get: async () => (calls++, new Response('', { status: 404 })) })).rejects.toThrow('404')
    expect(calls).toBe(1)
  })
})
