// Finds a photo's keypoints on the graphics card (sift.wgsl). It answers in the shape of
// the engine's detector, or with null, and then the processor does it. The first photo of
// a run is worked out both ways on a small piece: a card that finds something else, or
// that is no faster than the processor's cores together, is not used.
import shader from './sift.wgsl?raw'
import { ensureDevice } from '../../../engine/src/workers/gpu/device.js'

const STRIDE = 133
const MAX_FOUND = 65536
const NEAR = 2 // px: of two keypoints closer than this, the stronger stays
const PIECE = 640
const tests = { force: false } // a software adapter counts, for tests

/** Tests only: use whatever adapter there is, and skip the comparison with the processor. */
export const forceGpuSift = (on = true) => (tests.force = on)

const cards = new WeakMap()
export async function prepare(device) {
  const module = device.createShaderModule({ code: shader })
  const make = (entryPoint) => device.createComputePipelineAsync({ layout: 'auto', compute: { module, entryPoint } })
  const [gray, blurX, blurY, halve, find, describe] = await Promise.all(['gray', 'blurX', 'blurY', 'halve', 'find', 'describe'].map(make))
  return { gray, blurX, blurY, halve, find, describe }
}
const pipelines = (device) => {
  if (!cards.has(device)) cards.set(device, prepare(device))
  return cards.get(device)
}

const SIGMA = 1.6
const STEP = 2 ** (1 / 3)
/** Half of a normalized Gaussian, the middle first. */
export function halfKernel(sigma) {
  const r = Math.max(1, Math.ceil(3 * sigma))
  const k = Array.from({ length: r + 1 }, (_, i) => Math.exp((-i * i) / (2 * sigma * sigma)))
  const sum = 2 * k.reduce((a, b) => a + b) - k[0]
  return k.map((v) => v / sum)
}
const increments = [SIGMA, ...[1, 2, 3, 4, 5].map((i) => SIGMA * STEP ** (i - 1) * Math.sqrt(STEP * STEP - 1))]

/** Strongest first, without repeats and near doubles. → { kept, dropped } */
export function thin(points) {
  const sorted = points.sort((a, b) => b.contrast - a.contrast)
  const grid = new Map()
  const kept = []
  for (const p of sorted) {
    const cx = Math.floor(p.px / NEAR)
    const cy = Math.floor(p.py / NEAR)
    let double = false
    for (let gx = cx - 1; gx <= cx + 1 && !double; gx++) {
      for (let gy = cy - 1; gy <= cy + 1 && !double; gy++) {
        for (const q of grid.get(gx * 65536 + gy) ?? []) {
          if ((q.px - p.px) ** 2 + (q.py - p.py) ** 2 <= NEAR * NEAR) {
            double = true
            break
          }
        }
      }
    }
    if (double) continue
    const key = cx * 65536 + cy
    if (grid.has(key)) grid.get(key).push(p)
    else grid.set(key, [p])
    kept.push(p)
  }
  return { kept, dropped: sorted.length - kept.length }
}

/** Every blurred level of every octave, in bytes. */
const pyramidBytes = (w, h) => w * h * 4 * (6 * 1.34 + 1)

export async function siftGpu(device, rgba, width, height, { contrastThreshold = 0.01 } = {}) {
  const pipes = await pipelines(device)
  const held = []
  const U = GPUBufferUsage
  const buffer = (size, usage, data) => {
    const b = device.createBuffer({ size: Math.max(16, Math.ceil(size / 4) * 4), usage: usage | (data ? U.COPY_DST : 0) })
    held.push(b)
    if (data) device.queue.writeBuffer(b, 0, data.buffer, data.byteOffset, data.byteLength)
    return b
  }
  device.pushErrorScope('out-of-memory')
  device.pushErrorScope('validation')
  let scopes = 2
  const failed = async () => {
    const errors = []
    for (; scopes > 0; scopes--) errors.push(await device.popErrorScope())
    return errors.find(Boolean)
  }
  try {
    const uniform = (v) => {
      const b = new ArrayBuffer(32)
      new Uint32Array(b).set([v.w, v.h, v.octave ?? 0, v.read ?? 0, v.first ?? 0, v.count ?? 0, v.radius ?? 0, 0])
      new Float32Array(b)[7] = v.threshold ?? 0
      return buffer(32, U.UNIFORM, new Uint8Array(b))
    }
    let encoder = device.createCommandEncoder()
    const run = (pipe, bindings, x, y = 1) => {
      const pass = encoder.beginComputePass()
      pass.setPipeline(pipe)
      pass.setBindGroup(0, device.createBindGroup({ layout: pipe.getBindGroupLayout(0), entries: Object.entries(bindings).map(([b, buf]) => ({ binding: +b, resource: { buffer: buf } })) }))
      pass.dispatchWorkgroups(x, y)
      pass.end()
    }
    const kernels = increments.map((s) => new Float32Array(halfKernel(s))).map((k) => ({ radius: k.length - 1, buf: buffer(k.byteLength, U.STORAGE, k) }))
    const photo = buffer(width * height * 4, U.STORAGE, new Uint8Array(rgba.buffer, rgba.byteOffset, width * height * 4))
    const found = buffer(16 + 32 * MAX_FOUND, U.STORAGE | U.COPY_SRC | U.COPY_DST)
    const half = buffer(width * height * 4, U.STORAGE)

    const octaves = []
    for (let o = 0, w = width, h = height; o < 5 && w >= 16 && h >= 16; o++, w >>= 1, h >>= 1) {
      const groups = [Math.ceil(w / 8), Math.ceil(h / 8)]
      const n = w * h
      const levels = buffer(6 * n * 4, U.STORAGE)
      const blur = (from, to, k) => {
        run(pipes.blurX, { 0: uniform({ w, h, radius: k.radius, read: from * n }), 2: half, 3: levels, 4: k.buf }, ...groups)
        run(pipes.blurY, { 0: uniform({ w, h, radius: k.radius, first: to * n }), 2: levels, 3: half, 4: k.buf }, ...groups)
      }
      if (o === 0) {
        run(pipes.gray, { 0: uniform({ w, h, first: n }), 1: photo, 2: levels }, ...groups)
        blur(1, 0, kernels[0])
      } else {
        const up = octaves[o - 1]
        run(pipes.halve, { 0: uniform({ w, h, read: 3 * up.w * up.h, count: up.w }), 2: levels, 3: up.levels }, ...groups)
      }
      for (let i = 1; i < 6; i++) blur(i - 1, i, kernels[i])
      run(pipes.find, { 0: uniform({ w, h, octave: o, threshold: contrastThreshold }), 3: levels, 5: found }, ...groups)
      octaves.push({ w, h, levels })
    }
    const listing = buffer(16 + 32 * MAX_FOUND, U.COPY_DST | U.MAP_READ)
    encoder.copyBufferToBuffer(found, 0, listing, 0, 16 + 32 * MAX_FOUND)
    device.queue.submit([encoder.finish()])
    await listing.mapAsync(GPUMapMode.READ)
    const err = await failed()
    if (err) throw new Error(err.message)
    const mapped = listing.getMappedRange()
    const count = new Uint32Array(mapped, 0, 1)[0]
    if (count > MAX_FOUND) return null // more than fits: the processor has no such limit
    const f = new Float32Array(mapped, 16, 8 * count)
    const u = new Uint32Array(mapped, 16, 8 * count)
    const points = []
    for (let i = 0; i < 8 * count; i += 8) {
      const octave = u[i + 4]
      const scale = SIGMA * STEP ** f[i + 2]
      const grow = 1 << octave
      points.push({ x: f[i], y: f[i + 1], scale, contrast: f[i + 3], octave, layer: u[i + 5], px: f[i] * grow, py: f[i + 1] * grow, size: scale * grow })
    }
    listing.unmap()
    const { kept, dropped } = thin(points)
    const n = kept.length
    const flat = new Float32Array(n * STRIDE + 2)
    flat[n * STRIDE] = n
    flat[n * STRIDE + 1] = dropped
    if (!n) return flat

    // Described in runs that read the same blurred level.
    const order = kept.map((_, i) => i).sort((a, b) => kept[a].octave - kept[b].octave || kept[a].layer - kept[b].layer)
    const picks = new Float32Array(4 * n)
    order.forEach((i, k) => picks.set([kept[i].x, kept[i].y, kept[i].scale, 0], 4 * k))
    const list = buffer(picks.byteLength, U.STORAGE, picks)
    const described = buffer(129 * 4 * n, U.STORAGE | U.COPY_SRC)
    encoder = device.createCommandEncoder()
    for (let a = 0; a < n; ) {
      const { octave, layer } = kept[order[a]]
      let b = a
      while (b < n && kept[order[b]].octave === octave && kept[order[b]].layer === layer) b++
      const { w, h, levels } = octaves[octave]
      run(pipes.describe, { 0: uniform({ w, h, read: layer * w * h, first: a, count: b - a }), 3: levels, 6: list, 7: described }, Math.ceil((b - a) / 8))
      a = b
    }
    const reading = buffer(129 * 4 * n, U.COPY_DST | U.MAP_READ)
    encoder.copyBufferToBuffer(described, 0, reading, 0, 129 * 4 * n)
    device.queue.submit([encoder.finish()])
    await reading.mapAsync(GPUMapMode.READ)
    const d = new Float32Array(reading.getMappedRange())
    order.forEach((i, k) => {
      const p = kept[i]
      const at = i * STRIDE
      flat.set([p.px, p.py, p.size, p.contrast], at)
      flat.set(d.subarray(k * 129, k * 129 + 129), at + 4)
    })
    reading.unmap()
    return flat
  } finally {
    await failed().catch(() => {})
    for (const b of held) b.destroy()
  }
}

/** The share of `a`'s keypoints that `b` has too, in the same place with the same numbers. */
export function agreement(a, b) {
  const na = (a.length - 2) / STRIDE
  const nb = (b.length - 2) / STRIDE
  if (!na || !nb) return na === nb ? 1 : 0
  const grid = new Map()
  const cell = (x, y) => Math.floor(x) * 65536 + Math.floor(y)
  for (let i = 0; i < nb; i++) {
    const key = cell(b[i * STRIDE], b[i * STRIDE + 1])
    if (grid.has(key)) grid.get(key).push(i)
    else grid.set(key, [i])
  }
  let same = 0
  for (let i = 0; i < na; i++) {
    const [x, y] = [a[i * STRIDE], a[i * STRIDE + 1]]
    let hit = false
    for (let dx = -1; dx <= 1 && !hit; dx++) {
      for (let dy = -1; dy <= 1 && !hit; dy++) {
        for (const j of grid.get(cell(x + dx, y + dy)) ?? []) {
          if (Math.hypot(b[j * STRIDE] - x, b[j * STRIDE + 1] - y) > 0.3) continue
          let dot = 0
          for (let k = 5; k < STRIDE; k++) dot += a[i * STRIDE + k] * b[j * STRIDE + k]
          if (dot > 0.98) {
            hit = true
            break
          }
        }
      }
    }
    if (hit) same++
  }
  return same / Math.max(na, nb)
}

function middlePiece(rgba, w, h) {
  const pw = Math.min(PIECE, w)
  const ph = Math.min(PIECE, h)
  const x0 = (w - pw) >> 1
  const y0 = (h - ph) >> 1
  const out = new Uint8Array(pw * ph * 4)
  for (let y = 0; y < ph; y++) out.set(rgba.subarray(((y0 + y) * w + x0) * 4, ((y0 + y) * w + x0 + pw) * 4), y * pw * 4)
  return [out, pw, ph]
}

// The workers of a run share one card. Two at a time keep it busy, and its memory free.
const turn = (fn) => (navigator.locks ? navigator.locks.request(`roundabout-sift-${Math.random() < 0.5 ? 0 : 1}`, fn) : fn())

let verdict = null
async function judge(state, rgba, w, h, options, onProcessor) {
  if (tests.force) return true
  if (state.isFallback || /swiftshader|llvmpipe|basic render/i.test(`${state.info?.description} ${state.info?.architecture} ${state.info?.device}`)) return false
  const piece = middlePiece(rgba, w, h)
  await siftGpu(state.device, ...piece, options) // the first run also compiles
  let t = performance.now()
  const card = await siftGpu(state.device, ...piece, options)
  const cardMs = performance.now() - t
  t = performance.now()
  const own = (await onProcessor(...piece, options)).flat
  const ownMs = performance.now() - t
  const cores = Math.max(1, (navigator.hardwareConcurrency || 4) - 1)
  const same = card ? agreement(own, card) : 0
  const use = same > 0.85 && cardMs < ownMs / Math.min(cores, 14)
  console.info(`Keypoints on the graphics card: ${use ? 'yes' : 'no'} (${Math.round(100 * same)} % the same, ${Math.round(cardMs)} ms against ${Math.round(ownMs)} ms on one core)`)
  return use
}

/** Same answer as the engine's detectSift, or null when the processor should do it. */
export async function siftOnGpu(rgba, width, height, options, onProcessor) {
  if (verdict === false || (options.maxOrientations ?? 1) !== 1 || options.subpixel === false || options.maxKeypoints) return null
  if (typeof navigator === 'undefined' || !navigator.gpu) return null
  try {
    const state = await ensureDevice()
    if (!state) return null
    const cap = Math.min(state.limits.maxStorageBufferBindingSize, state.limits.maxBufferSize)
    if (width * height * 24 > cap || pyramidBytes(width, height) > 700e6) return null
    return await turn(async () => {
      verdict ??= await judge(state, rgba, width, height, options, onProcessor)
      if (!verdict) return null
      const t = performance.now()
      const flat = await siftGpu(state.device, rgba, width, height, options)
      return flat && { flat, ms: performance.now() - t }
    })
  } catch (e) {
    console.warn('Keypoints on the graphics card failed, the processor takes over:', e?.message ?? e)
    verdict = false
    return null
  }
}
