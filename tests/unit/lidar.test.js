import { readFileSync } from 'node:fs'
import { zipSync, zlibSync } from 'fflate'
import { beforeAll, describe, expect, it } from 'vitest'
import { BALL, lidarScene } from '../fixtures/lidarScene.js'
import { loadKernels } from '../../src/engine/kernels/kernels.js'
import { focusOf } from '../../src/geometry/cameras.js'
import { fillGaps } from '../../src/geometry/fill.js'
import { prepareObject } from '../../src/geometry/finish.js'
import { alignCameras, asCamera, fromQuaternion, toPhotos } from '../../src/lidar/pose.js'
import { readGrayPng } from '../../src/lidar/png.js'
import { readRecording, recordingKind, unpack } from '../../src/lidar/recording.js'
import { boxFor, Volume } from '../../src/lidar/volume.js'

let X
beforeAll(async () => (X = await loadKernels(readFileSync(new URL('../../src/engine/kernels/kernels.wasm', import.meta.url)))))

/** A gray PNG that uses a different filter on every row, as real ones do. */
function png(data, width, height, bits) {
  const n = bits / 8
  const px = new Uint8Array(width * height * n)
  data.forEach((v, i) => (n === 2 ? px.set([v >> 8, v & 255], i * 2) : (px[i] = v)))
  const stride = width * n
  const raw = new Uint8Array((stride + 1) * height)
  for (let y = 0; y < height; y++) {
    const kind = y % 5
    raw[y * (stride + 1)] = kind
    for (let i = 0; i < stride; i++) {
      const a = i >= n ? px[y * stride + i - n] : 0
      const b = y ? px[(y - 1) * stride + i] : 0
      const c = y && i >= n ? px[(y - 1) * stride + i - n] : 0
      const [pa, pb, pc] = [Math.abs(b - c), Math.abs(a - c), Math.abs(a + b - 2 * c)]
      const guess = [0, a, b, (a + b) >> 1, pa <= pb && pa <= pc ? a : pb <= pc ? b : c][kind]
      raw[y * (stride + 1) + 1 + i] = px[y * stride + i] - guess
    }
  }
  const chunk = (name, body) => {
    const out = new Uint8Array(body.length + 12)
    new DataView(out.buffer).setUint32(0, body.length)
    out.set([...name].map((c) => c.charCodeAt(0)), 4)
    out.set(body, 8)
    return out
  }
  const head = new Uint8Array(13)
  new DataView(head.buffer).setUint32(0, width)
  new DataView(head.buffer).setUint32(4, height)
  head.set([bits, 0], 8)
  return new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10].concat(...[chunk('IHDR', head), chunk('IDAT', zlibSync(raw)), chunk('IEND', new Uint8Array(0))].map((c) => [...c])))
}
const text = (s) => new TextEncoder().encode(s)

describe('reading what the scanning apps write', () => {
  const s = lidarScene({ views: 5, width: 32, height: 24 })
  const bytes = (f) => png(f.depth, 32, 24, 16)
  const conf = png(new Uint8Array(32 * 24).fill(2), 32, 24, 8)

  it('reads all 16 bits of a depth picture, whatever its filters', () => {
    const r = readGrayPng(bytes(s.frames[1]))
    expect([r.width, r.height]).toEqual([32, 24])
    expect(r.data).toEqual(s.frames[1].depth)
  })

  it('opens an All Data zip of 3d Scanner App and leaves the place out', async () => {
    const k = 1920 / 32
    const files = { 'scan/info.json': text(JSON.stringify({ gpsLatitude: 1 })) }
    for (const f of s.frames) {
      files[`scan/depth_${f.id}.png`] = bytes(f)
      files[`scan/conf_${f.id}.png`] = conf
      files[`scan/frame_${f.id}.json`] = text(JSON.stringify({ cameraPoseARFrame: f.matrix, intrinsics: [s.K[0] * k, 0, 959.5, 0, s.K[1] * k, 719.5, 0, 0, 1] }))
    }
    files['scan/frame_00002.jpg'] = text('a photo')
    const rec = await readRecording(await unpack([new File([zipSync(files)], 'chair.zip')]))
    expect(rec.app).toBe('3d Scanner App')
    expect(rec.frames.length).toBe(5)
    expect(rec.photos.map((p) => p.id)).toEqual(['00002'])
    rec.frames[3].K.forEach((v, i) => expect(v).toBeCloseTo(s.K[i], 1))
    rec.frames[3].t.forEach((v, i) => expect(v).toBeCloseTo(s.frames[3].t[i], 5))
    expect(JSON.stringify({ ...rec, frames: [], photos: [] })).not.toMatch(/gps/i)
  })

  it('opens a Stray Scanner folder', async () => {
    // A quarter turn around y, 1 m up.
    const h = Math.SQRT1_2
    const lines = s.frames.map((_, i) => `${i / 60}, ${String(i).padStart(6, '0')}, 0.5, 1, ${i}, 0, ${h}, 0, ${h}`)
    const file = (path, body) => Object.assign(new File([body], path.split('/').pop()), { path })
    const files = [
      file('a1/camera_matrix.csv', '1500, 0, 960\n0, 1500, 720\n0, 0, 1\n'),
      file('a1/odometry.csv', ['timestamp, frame, x, y, z, qx, qy, qz, qw', ...lines].join('\n')),
      file('a1/rgb.mp4', 'video'),
      ...s.frames.flatMap((f, i) => [file(`a1/depth/${String(i).padStart(6, '0')}.png`, bytes(f)), file(`a1/confidence/${String(i).padStart(6, '0')}.png`, conf)]),
    ]
    expect(recordingKind(files)).toBe('stray')
    const rec = await readRecording(files)
    expect(rec.frames.length).toBe(5)
    expect(rec.frames[0].conf[0]).toBe(2)
    expect(rec.photos[2].share).toBeCloseTo(0.4)
    const cam = asCamera(rec.frames[2], 'x', [32, 24])
    ;[0.5, 1, 2].forEach((v, i) => expect(cam.center[i]).toBeCloseTo(v, 6))
    ;[1, 0, 0].forEach((v, i) => expect(cam.dir[i]).toBeCloseTo(v, 6))
  })

  it('says no to other zip files', async () => {
    expect(recordingKind(await unpack([new File([zipSync({ 'a.jpg': text('x') })], 'a.zip')]))).toBe(null)
  })
})

describe('merging depth pictures', () => {
  const s = lidarScene({ noise: 0.01 })
  const cameras = s.frames.map((f) => asCamera(f, f.id, [s.width, s.height]))
  const focus = focusOf(cameras)
  const merged = () => {
    const v = new Volume(X, boxFor(focus, 128))
    const red = { width: 2, height: 2, data: Uint8ClampedArray.from({ length: 16 }, (_, i) => [200, 30, 20, 255][i % 4]) }
    for (const f of s.frames) v.add(f, s.width, s.height, red)
    const p = v.points()
    v.free()
    return p
  }

  it('finds a ball to a few millimeters from noisy depth, at its real size', () => {
    const p = merged()
    const off = []
    for (let i = 0; i < p.count; i++) {
      const [x, y, z] = [0, 1, 2].map((a) => p.pos[i * 3 + a] - BALL.center[a])
      if (y < -0.1) continue
      off.push(Math.abs(Math.hypot(x, y, z) - BALL.radius))
      const out = (p.nrm[i * 3] * x + p.nrm[i * 3 + 1] * y + p.nrm[i * 3 + 2] * z) / Math.hypot(x, y, z)
      if (y > 0) expect(out).toBeGreaterThan(0.5)
    }
    off.sort((a, b) => a - b)
    expect(off.length).toBeGreaterThan(1000)
    expect(off[off.length >> 1]).toBeLessThan(0.004)
    expect([...p.col.subarray(0, 3)]).toEqual([200, 30, 20])
  })

  it('gives the ball without its floor, upright', () => {
    const r = prepareObject({ cloud: merged(), cameras, focus })
    expect(r.report.table).toBe(true)
    expect(r.report.isolated).toBe(true)
    expect(r.height).toBeGreaterThan(0.38)
    expect(r.height).toBeLessThan(0.42)
  })

  it('gives its memory back', () => {
    merged()
    const size = X.memory.buffer.byteLength
    for (let i = 0; i < 4; i++) merged()
    expect(X.memory.buffer.byteLength).toBe(size)
  })
})

describe('photos and LiDAR together', () => {
  const s = lidarScene()
  const phone = s.frames.map((f) => asCamera(f, f.id, [s.width, s.height]))
  // The same cameras as photos would give them: another place, turn and size.
  const Q = fromQuaternion([0.2, -0.5, 0.1, 0.8])
  const turned = (v) => Q.map((r) => r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
  const found = phone.map((c) => ({ R: c.R.map(turned), center: turned(c.center).map((v, i) => v * 4 + [1, -2, 3][i]) }))

  it('finds the real size, even with a few bad photos', () => {
    const wrong = found.map((c, i) => (i % 8 === 0 ? { ...c, center: c.center.map((v) => v + 3) } : c))
    for (const list of [found, wrong]) {
      const fit = alignCameras(list, phone)
      expect(fit.scale).toBeCloseTo(0.25, 5)
      expect(fit.error).toBeLessThan(1e-6)
      const back = toPhotos(fit, Float32Array.from(phone[3].center), Float32Array.from([0, 1, 0]))
      found[3].center.forEach((v, i) => expect(back.pos[i]).toBeCloseTo(v, 4))
      turned([0, 1, 0]).forEach((v, i) => expect(back.nrm[i]).toBeCloseTo(v, 5))
    }
  })

  it('does not take a size from cameras that disagree', () => {
    expect(alignCameras(found.map((c, i) => ({ ...c, center: found[(i * 7) % found.length].center })), phone)).toBe(null)
  })

  it('fills only what the photos left empty', () => {
    const line = (from, to, step) => {
      const pos = []
      for (let x = from; x < to; x += step) pos.push(x, 0, 0)
      const count = pos.length / 3
      return { count, pos: Float64Array.from(pos), nrm: new Float32Array(count * 3).fill(1), col: new Uint8Array(count * 3).fill(9) }
    }
    const { cloud, added } = fillGaps({ cloud: line(0, 1, 0.01), extra: line(0, 2, 0.05), gap: 0.1 })
    expect(cloud.count).toBe(100 + added)
    const xs = Array.from({ length: added }, (_, i) => cloud.pos[(100 + i) * 3])
    expect(Math.min(...xs)).toBeGreaterThan(1.05)
    expect(Math.min(...xs)).toBeLessThan(1.3)
    expect(Math.max(...xs)).toBeCloseTo(1.95)
  })
})
