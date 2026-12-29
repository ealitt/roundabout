// Cuts the object out of the photos: from one click, from a word, or by itself.
import { workerClient } from '../geometry/workerClient.js'
import { graphicsCard } from '../engine/device.js'
import { heed } from '../engine/watch.js'
import { WORDS } from './models.js'

const base = new URL(import.meta.env.BASE_URL, document.baseURI).href
const listeners = new Set()
const client = workerClient(() => {
  const w = new Worker(new URL('./sam.worker.js', import.meta.url), { type: 'module' })
  w.addEventListener('message', ({ data }) => data.progress !== undefined && listeners.forEach((tell) => tell(data.progress)))
  return w
}, 'The outline step')
let opened = null
let plain = false // the graphics card failed at this once, so the processor does it
const inTime = (promise, ms) => heed(promise, { ms, quiet: () => {} })

/** Loads SAM 2 (77 MB the first time). `onFraction` follows the download. */
export async function openSam(onFraction = () => {}) {
  opened ??= (async () => {
    const card = await graphicsCard()
    const wants = !plain && !!card && !card.software
    const tell = (f) => onFraction(f)
    listeners.add(tell)
    try {
      if (!wants) return await client.ask('open', { base, gpu: false })
      await client.ask('fetch', { base })
      // On some browsers the graphics card path never answers. Then the processor does it.
      try {
        return await inTime(client.ask('open', { base, gpu: true }), 45_000)
      } catch {
        plain = true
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
  const { gpu } = await openSam()
  if (!gpu) return client.ask('cut', prompt)
  try {
    return await inTime(client.ask('cut', prompt), 60_000)
  } catch (err) {
    if (err.name === 'AbortError') throw err // stopped by the person
    plain = true
    client.stop()
    opened = null
    await openSam()
    return client.ask('cut', prompt)
  }
}

let finder = null
const waiting = new Set()
let asked = 0
/** Boxes for a word in one photo: [{ box: [u0, v0, u1, v1], score }], surest first. */
export async function findWord({ file, word, onFraction }) {
  const card = await graphicsCard()
  const gpu = !plain && !!card && !card.software
  try {
    return await ask({ file, word, onFraction, gpu })
  } catch (err) {
    if (!gpu || err.message === 'stopped') throw err
    plain = true
    finder?.terminate()
    finder = null
    return ask({ file, word, onFraction, gpu: false })
  }
}

function ask({ file, word, onFraction, gpu }) {
  finder ??= new Worker(new URL('./words.worker.js', import.meta.url), { type: 'module' })
  const id = ++asked
  return new Promise((resolve, reject) => {
    let timer
    const end = (settle, value) => {
      clearInterval(timer)
      finder?.removeEventListener('message', hear)
      waiting.delete(stop)
      settle(value)
    }
    const stop = (err) => end(reject, err)
    // On the graphics card a minute and a half without a word means it hangs.
    let left = 18
    if (gpu) timer = setInterval(() => --left || stop(new Error('no answer')), 5000)
    const hear = ({ data }) => {
      left = 18
      if (data.progress !== undefined) return onFraction?.(data.progress)
      if (data.id !== id) return
      if (data.error) stop(new Error(data.error))
      else end(resolve, data.found)
    }
    waiting.add(stop)
    finder.addEventListener('message', hear)
    finder.onerror = (e) => stop(new Error(e.message || 'The word finder stopped'))
    finder.postMessage({ id, file, word, base, gpu, model: WORDS.id })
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
