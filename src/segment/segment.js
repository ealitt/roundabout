// Cuts the object out of the photos: from one click, from a word, or by itself.
import { workerClient } from '../geometry/workerClient.js'
import { graphicsCard } from '../engine/device.js'
import { WORDS } from './models.js'

const base = new URL(import.meta.env.BASE_URL, document.baseURI).href
const listeners = new Set()
const client = workerClient(() => {
  const w = new Worker(new URL('./sam.worker.js', import.meta.url), { type: 'module' })
  w.addEventListener('message', ({ data }) => data.progress !== undefined && listeners.forEach((tell) => tell(data.progress)))
  return w
}, 'The outline step')
let opened = null

const inTime = (promise, ms) => Promise.race([promise, new Promise((_, no) => setTimeout(() => no(new Error('no answer')), ms))])

/** Loads SAM 2 (77 MB the first time). `onFraction` follows the download. */
export async function openSam(onFraction = () => {}) {
  opened ??= (async () => {
    const card = await graphicsCard()
    const wants = !!card && !card.software
    const tell = (f) => onFraction(f)
    listeners.add(tell)
    try {
      if (!wants) return await client.ask('open', { base, gpu: false })
      await client.ask('fetch', { base })
      // On some browsers the graphics card path never answers. Then the processor does it.
      try {
        return await inTime(client.ask('open', { base, gpu: true }), 45_000)
      } catch {
        client.stop()
        return await client.ask('open', { base, gpu: false })
      }
    } finally {
      listeners.delete(tell)
    }
  })()
  try {
    return await opened
  } catch (err) {
    opened = null
    throw err
  }
}
export function stopSegment() {
  client.stop()
  finder?.terminate()
  waiting.forEach((no) => no(new Error('stopped')))
  waiting.clear()
  finder = null
  opened = null
}

/** One photo's outline. `key` names the photo, so asking again about it is quick. */
export async function outline(prompt) {
  await openSam()
  return client.ask('cut', prompt)
}

let finder = null
const waiting = new Set()
let asked = 0
/** Boxes for a word in one photo: [{ box: [u0, v0, u1, v1], score }], surest first. */
export async function findWord({ file, word, onFraction }) {
  const card = await graphicsCard()
  finder ??= new Worker(new URL('./words.worker.js', import.meta.url), { type: 'module' })
  const id = ++asked
  return new Promise((resolve, reject) => {
    waiting.add(reject)
    const hear = ({ data }) => {
      if (data.progress !== undefined) return onFraction?.(data.progress)
      if (data.id !== id) return
      finder?.removeEventListener('message', hear)
      waiting.delete(reject)
      if (data.error) reject(new Error(data.error))
      else resolve(data.found)
    }
    finder.addEventListener('message', hear)
    finder.onerror = (e) => reject(new Error(e.message || 'The word finder stopped'))
    finder.postMessage({ id, file, word, base, gpu: !!card && !card.software, model: WORDS.id })
  })
}

export const boxOf = ({ w, h, data }) => {
  let [x0, y0, x1, y1] = [w, h, -1, -1]
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++)
      if (data[y * w + x]) {
        x0 = Math.min(x0, x)
        x1 = Math.max(x1, x)
        y0 = Math.min(y0, y)
        y1 = Math.max(y1, y)
      }
  return x1 < 0 ? null : [x0 / w, y0 / h, (x1 + 1) / w, (y1 + 1) / h]
}
export const shareOf = ({ data }) => data.reduce((n, v) => n + v, 0) / data.length
