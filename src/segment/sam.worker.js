// SAM 2.1 (tiny) on ONNX Runtime: a photo goes in once, then boxes and points give masks.
import { answer } from '../geometry/workerClient.js'
import { modelFile, SAM2 } from './models.js'
import { tidy } from './tidy.js'

const SIDE = 1024
const LOW = 256
const MEAN = [0.485, 0.456, 0.406]
const SPREAD = [0.229, 0.224, 0.225]
let ort = null
let image = null
let mask = null
let last = { key: null, features: null }

const say = (from, to) => (f) => self.postMessage({ progress: from + (to - from) * f })
let bytes = null
/** Only the download, so a slow line is not taken for a graphics card that hangs. */
async function fetchFiles({ base }) {
  bytes ??= [await modelFile(base + SAM2.files.image, say(0, 0.86)), await modelFile(base + SAM2.files.mask, say(0.86, 1))]
  return {}
}

async function open({ base, gpu }) {
  if (image) return { gpu: image.gpu }
  // Two builds of the same runtime: the one without the graphics card is half the size and
  // much faster on the processor.
  ort = gpu ? await import('onnxruntime-web/webgpu') : await import('onnxruntime-web/wasm')
  ort.env.logLevel = 'error'
  ort.env.wasm.wasmPaths = `${base}ort/`
  ort.env.wasm.numThreads = self.crossOriginIsolated ? Math.max(1, Math.min(6, (navigator.hardwareConcurrency ?? 2) - 1)) : 1
  await fetchFiles({ base })
  const files = bytes
  bytes = null
  const start = (data, where) => ort.InferenceSession.create(new Uint8Array(data), { executionProviders: where, logSeverityLevel: 3 })
  // The outlines are quick on the processor; only reading the photo gains from the card.
  mask = await start(files[1], ['wasm'])
  image = { gpu, session: await start(files[0], gpu ? ['webgpu', 'wasm'] : ['wasm']) }
  return { gpu }
}

async function read({ key, file }) {
  if (last.key === key) return
  const small = await createImageBitmap(file, { resizeWidth: SIDE, resizeHeight: SIDE, resizeQuality: 'medium', imageOrientation: 'from-image' })
  const canvas = new OffscreenCanvas(SIDE, SIDE)
  const pen = canvas.getContext('2d', { willReadFrequently: true })
  pen.drawImage(small, 0, 0)
  small.close()
  const { data } = pen.getImageData(0, 0, SIDE, SIDE)
  const n = SIDE * SIDE
  const x = new Float32Array(3 * n)
  for (let i = 0; i < n; i++) for (let c = 0; c < 3; c++) x[c * n + i] = (data[i * 4 + c] / 255 - MEAN[c]) / SPREAD[c]
  const { session } = image
  const out = await session.run({ [session.inputNames[0]]: new ort.Tensor('float32', x, [1, 3, SIDE, SIDE]) })
  last = { key, features: out }
}

const CELLS = LOW * LOW
/** One question to the outline model. → [{ area, rough, sure, raw }], four answers */
async function ask(box, points, not, hint = null) {
  const spots = [...(box ? [box.slice(0, 2), box.slice(2)] : []), ...points, ...not]
  // 2 and 3 are a box's corners, 1 is on the object, 0 is off it. Without a box, one filler.
  const kinds = [...(box ? [2, 3] : []), ...points.map(() => 1), ...not.map(() => 0)]
  if (!box) {
    spots.push([0, 0])
    kinds.push(-1)
  }
  const out = await mask.run({
    ...last.features,
    point_coords: new ort.Tensor('float32', Float32Array.from(spots.flat(), (v) => v * SIDE), [1, spots.length, 2]),
    point_labels: new ort.Tensor('float32', Float32Array.from(kinds), [1, kinds.length]),
    mask_input: new ort.Tensor('float32', hint ? hint.map((v) => Math.max(-32, Math.min(32, v))) : new Float32Array(CELLS), [1, 1, LOW, LOW]),
    has_mask_input: new ort.Tensor('float32', Float32Array.of(hint ? 1 : 0), [1]),
    orig_im_size: new ort.Tensor('int64', BigInt64Array.of(BigInt(LOW), BigInt(LOW)), [2]),
  })
  const low = out.low_res_masks.data
  const list = [...out.iou_predictions.data].map((sure, m) => ({ sure, raw: low.slice(m * CELLS, (m + 1) * CELLS) }))
  for (const t of Object.values(out)) t.dispose?.()
  return list.map((c) => ({ ...c, ...shapeOf(c.raw) }))
}
/** How much of the photo it covers, and how ragged its edge is for its size (a disc: 5). */
function shapeOf(raw) {
  let area = 0
  let edge = 0
  for (let i = 0; i < CELLS; i++) {
    const on = raw[i] > 0
    if (on) area++
    if (i % LOW && raw[i - 1] > 0 !== on) edge++
    if (i >= LOW && raw[i - LOW] > 0 !== on) edge++
  }
  return { area: area / CELLS, rough: edge / Math.sqrt(Math.max(area, 1)) }
}
/** The share of an outline that lies outside a box. */
function beyond(raw, [u0, v0, u1, v1]) {
  let area = 0
  let off = 0
  for (let y = 0, i = 0; y < LOW; y++)
    for (let x = 0; x < LOW; x++, i++) {
      if (!(raw[i] > 0)) continue
      area++
      if (x < Math.floor(u0 * LOW) || y < Math.floor(v0 * LOW) || x >= u1 * LOW || y >= v1 * LOW) off++
    }
  return off / Math.max(area, 1)
}
const holds = (c, points) => points.every(([u, v]) => c.raw[Math.min(LOW - 1, Math.floor(v * LOW)) * LOW + Math.min(LOW - 1, Math.floor(u * LOW))] > 0)
const best = (list, worth) => list.reduce((a, b) => (worth(b) > worth(a) ? b : a))

/**
 * `box` [u0, v0, u1, v1], `points` [[u, v]], `not` [[u, v]]: all in 0..1. → { w, h, data, sure }
 * `loose`: the box is only around the part that is known, and the object may go past it.
 * `whole`: one lone point, where the biggest sensible thing around it is meant.
 */
async function cut({ key, file, box = null, points = [], not = [], whole = false, loose = false }) {
  await read({ key, file })
  let pick
  if (loose && box) {
    // Held to a box that leaves part of the object out, the model returns a torn outline.
    // So: a roomier box, and no box at all. The smooth and sure answer that holds every known
    // spot wins, and goes back in as a hint for the final one.
    const [w, h] = [(box[2] - box[0]) * 0.2, (box[3] - box[1]) * 0.2]
    const room = [Math.max(0, box[0] - w), Math.max(0, box[1] - h), Math.min(1, box[2] + w), Math.min(1, box[3] + h)]
    const all = [...(await ask(room, points, not)), ...(await ask(null, points, not))]
    const good = all.filter((c) => holds(c, points))
    const worth = (c) => c.sure - 0.02 * c.rough - beyond(c.raw, room)
    pick = best(good.length ? good : all, worth)
    const [last] = await ask(room, points, not, pick.raw)
    if (worth(last) > worth(pick)) pick = last
  } else {
    const list = await ask(box, points, not)
    // Four answers: the first for clear prompts, then a part, a bigger part and the whole.
    pick = whole ? list.reduce((a, b) => (b.sure > a.sure + 0.08 || (b.sure > a.sure - 0.08 && b.area > a.area && b.area < 0.8) ? b : a)) : list[0]
    if (points.length || whole) {
      const again = (await ask(box, points, not, pick.raw)).filter((c) => !whole || c.area > pick.area * 0.8)
      pick = best([pick, ...again], (c) => c.sure - 0.02 * c.rough)
    }
  }
  return { w: LOW, h: LOW, data: tidy(Uint8Array.from(pick.raw, (v) => (v > 0 ? 1 : 0)), LOW, LOW), sure: pick.sure }
}

answer({ fetch: fetchFiles, open, cut })
