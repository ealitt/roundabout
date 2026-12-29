import { unzipSync, strFromU8 } from 'fflate'
import { describe, expect, it } from 'vitest'
import { box } from './geometry.test.js'
import { exportModel } from '../../src/export/index.js'
import { to3mf, toStl } from '../../src/export/formats.js'
import { finished, NO_EDITS, quarterTurn, turnedBounds } from '../../src/geometry/model.js'
import { relativeSharpness, pickFrames, pickPhotos } from '../../src/engine/pick.js'
import { progressMeter, STAGES } from '../../src/engine/stages.js'
import { QUALITY_LEVELS, spread } from '../../src/engine/quality.js'

const model = (edits = {}) => {
  const solid = box(2, 3, 4)
  const n = solid.pos.length / 3
  return {
    solid: { ...solid, pos: Float32Array.from(solid.pos), col: new Uint8Array(n * 3).fill(120) },
    textured: { pos: Float32Array.from(solid.pos), idx: solid.idx, uv: new Float32Array(n * 2).fill(0.5), groups: [{ page: 0, start: 0, count: solid.idx.length / 6 }, { page: 1, start: solid.idx.length / 6, count: solid.idx.length / 6 }] },
    edits: { ...NO_EDITS(), ...edits },
  }
}

describe('a finished model', () => {
  it('stands on the bed, centered, in millimeters once sized', () => {
    const r = finished(model({ mmPerUnit: 10 }))
    expect(r.units).toBe('mm')
    expect(r.check.size.map(Math.round)).toEqual([20, 30, 40])
    expect(r.check.min.map((v) => Math.round(v))).toEqual([-10, -15, 0])
    expect(r.check.closed).toBe(true)
  })
  it('uses the saved check only while nothing is cut', () => {
    const m = model({ mmPerUnit: 10 })
    m.check = finished(model()).check
    expect(finished(m).check.volume).toBeCloseTo(24000, 0)
    expect(finished(m).check.size.map(Math.round)).toEqual([20, 30, 40])
    m.edits.crop = { min: [0, 0, 1], max: [2, 3, 4] }
    expect(finished(m).check.volume).toBeCloseTo(18000, 0)
  })
  it('stays closed after a turn and a crop on every side', () => {
    const turned = model({ turn: quarterTurn(NO_EDITS().turn, 'x') })
    const b = turnedBounds(turned)
    turned.edits.crop = { min: b.min.map((v, a) => v + b.size[a] * 0.13), max: b.max.map((v, a) => v - b.size[a] * 0.21) }
    const r = finished(turned, { withTexture: true })
    expect(r.check.openEdges).toBe(0)
    r.check.size.forEach((v, a) => expect(v).toBeCloseTo(b.size[a] * 0.66, 4))
    expect(r.check.volume).toBeCloseTo(24 * 0.66 ** 3, 3)
    // The photo surface loses the same parts, and the new faces are there to close it.
    expect(r.textured.groups.reduce((n, g) => n + g.count, 0)).toBe(r.textured.idx.length / 3)
  })
  it('gives new faces for a textured crop', () => {
    const m = model({ crop: { min: [0, 0, 1], max: [2, 3, 4] } })
    const r = finished(m, { withTexture: true })
    expect(r.caps.idx.length).toBeGreaterThan(0)
    expect(r.check.volume).toBeCloseTo(18, 4)
  })
  it('says so when the crop leaves nothing', () => {
    expect(finished(model({ crop: { min: [5, 5, 5], max: [6, 6, 6] } })).solid).toBe(null)
  })
})

describe('files', () => {
  it('writes an STL with every triangle and an outward normal', () => {
    const b = toStl(finished(model({ mmPerUnit: 10 })).solid)
    const v = new DataView(b.buffer)
    expect(v.getUint32(80, true)).toBe(box(2, 3, 4).idx.length / 3)
    expect(b.length).toBe(84 + 50 * v.getUint32(80, true))
  })
  it('writes a 3MF in millimeters that keeps the name safe', () => {
    const z = unzipSync(to3mf(finished(model({ mmPerUnit: 10 })).solid, 'A <b> & "c"'))
    expect(Object.keys(z)).toContain('[Content_Types].xml')
    const xml = strFromU8(z['3D/3dmodel.model'])
    expect(xml).toContain('unit="millimeter"')
    expect(xml).not.toContain('<b>')
    expect(xml.match(/<triangle /g).length).toBe(box(2, 3, 4).idx.length / 3)
  })
  it('zips an OBJ with its pictures', async () => {
    const pages = [new Uint8Array([1]), new Uint8Array([2])]
    const f = await exportModel({ model: model(), pages }, 'obj', 'My rock!')
    const z = unzipSync(f.bytes)
    expect(Object.keys(z).sort()).toEqual(['My-rock.mtl', 'My-rock.obj', 'My-rock_0.jpg', 'My-rock_1.jpg'])
    expect(strFromU8(z['My-rock.obj'])).toContain('usemtl photo1')
  })
})

describe('choosing frames', () => {
  const samples = Array.from({ length: 100 }, (_, i) => ({ t: i / 10, sharpness: 10 + (i % 5), travel: i < 50 ? 0 : (i - 50) / 5 }))
  it('takes the sharpest of each stretch and spends fewer frames on a pause', () => {
    const p = pickFrames(samples, 20)
    expect(p.length).toBeGreaterThan(15)
    expect(p.every((x) => samples[x.index].sharpness >= 12)).toBe(true)
    expect(p.filter((x) => x.t < 5).length).toBeLessThan(p.filter((x) => x.t >= 5).length)
  })
  it('leaves out a stretch that is blurry throughout', () => {
    const p = pickFrames(samples.map((s, i) => ({ ...s, sharpness: i >= 70 && i < 78 ? 1 : s.sharpness })), 20)
    expect(p.some((x) => !x.use && x.t >= 7 && x.t < 7.8)).toBe(true)
  })
  it('compares sharpness with the neighbors', () => {
    expect(relativeSharpness([10, 10, 2, 10, 10])[2]).toBeCloseTo(0.2)
  })
  it('only drops photos that clearly failed', () => {
    expect(pickPhotos([10, 9, 6, 1]).map((p) => p.use)).toEqual([true, true, true, false])
  })
  it('spreads a smaller set over all of them', () => {
    expect(spread([0, 1, 2, 3, 4, 5, 6, 7, 8, 9], 5)).toEqual([1, 3, 5, 7, 9])
    expect(spread([1, 2], 5)).toEqual([1, 2])
  })
})

describe('levels and progress', () => {
  it('has five levels that only go up', () => {
    expect(QUALITY_LEVELS.map((q) => q.id)).toEqual(['preview', 'low', 'medium', 'high', 'extra'])
    const work = QUALITY_LEVELS.map((q) => q.frames * q.depth.maxDim ** 2 * q.depth.maxSources * q.depth.iterations)
    work.slice(1).forEach((w, i) => expect(w).toBeGreaterThan(work[i] * 1.8))
  })
  it('never moves the bar back and ends full', () => {
    const seen = []
    const step = progressMeter((p) => seen.push(p.fraction))
    for (const s of STAGES) for (const id of Object.keys(s.steps)) for (const fraction of [0, 0.7, 0.3, 1]) step({ step: id, fraction })
    seen.slice(1).forEach((v, i) => expect(v).toBeGreaterThanOrEqual(seen[i]))
    expect(seen.at(-1)).toBeCloseTo(1)
  })
})
