// Opening photos and videos: thumbnails, sharpness, and full frames when a build needs them.
import { openVideoSource } from '../../engine/src/utils/videoSource.js'
import { createMotionTracker, laplacianVariance, lumaOf, scoreFrame } from '../../engine/src/core/io/videoFrames.js'
import { ScanError } from './errors.js'

const THUMB = 320
const IMAGE = /\.(jpe?g|png|webp|avif|heic|heif|tiff?)$/i
const VIDEO = /\.(mp4|mov|m4v|webm|mkv|avi)$/i
export const isPhoto = (f) => f.type.startsWith('image/') || IMAGE.test(f.name)
export const isVideo = (f) => f.type.startsWith('video/') || VIDEO.test(f.name)

/** One photo's thumbnail and sharpness, or null when this browser can't open it. `turns`:
 *  quarter turns that put the thumbnail upright, for pictures that don't say so themselves. */
export async function readPhoto(file, turns = 0) {
  let bitmap
  try {
    bitmap = await createImageBitmap(file, { imageOrientation: 'from-image' })
  } catch {
    return null
  }
  const { width, height } = bitmap
  const k = Math.min(1, 640 / Math.max(width, height))
  const [w, h] = [Math.round(width * k), Math.round(height * k)]
  const canvas = new OffscreenCanvas(w, h)
  const ctx = canvas.getContext('2d', { willReadFrequently: true })
  ctx.drawImage(bitmap, 0, 0, w, h)
  bitmap.close()
  const sharpness = laplacianVariance(lumaOf(ctx.getImageData(0, 0, w, h).data, w, h), w, h)
  const [tw, th] = [w, h].map((v) => Math.max(1, Math.round((v * THUMB) / 640)))
  const small = turns % 2 ? new OffscreenCanvas(th, tw) : new OffscreenCanvas(tw, th)
  const pen = small.getContext('2d')
  pen.translate(small.width / 2, small.height / 2)
  pen.rotate((turns * Math.PI) / 2)
  pen.drawImage(canvas, -tw / 2, -th / 2, tw, th)
  return { width, height, sharpness, thumb: await small.convertToBlob({ type: 'image/jpeg', quality: 0.75 }) }
}

const open = async (file, options) => {
  try {
    return await openVideoSource(file, options)
  } catch (err) {
    throw new ScanError('bad-video', err?.message)
  }
}

// A video is looked through at several places at once, each by its own reader. Every seek
// waits for the decoder, so three readers take about a third of the time.
const READERS = Math.max(1, Math.min(3, Math.floor((navigator.hardwareConcurrency ?? 4) / 2)))

/** Runs `take(source, i)` for i in 0..count-1, in order within each reader's stretch. */
async function readTogether(file, count, take, { onProgress, cancelled } = {}) {
  const readers = Math.min(READERS, Math.ceil(count / 12))
  let done = 0
  let failed = null
  const read = async (n) => {
    const source = await open(file, { probeRate: false })
    try {
      for (let i = Math.floor((n * count) / readers); i < Math.floor(((n + 1) * count) / readers); i++) {
        if (failed || cancelled?.()) return
        await take(source, i)
        onProgress?.(++done / count)
      }
    } catch (err) {
      failed ??= err
    } finally {
      source.close()
    }
  }
  await Promise.all(Array.from({ length: readers }, (_, n) => read(n)))
  if (failed) throw failed instanceof ScanError ? failed : new ScanError('bad-video', failed.message)
}

/** Looks through a video once: evenly spaced samples with sharpness, movement and a thumbnail. */
export async function readVideo(file, { most = 480, onProgress, cancelled } = {}) {
  const probe = await open(file, { probeRate: false })
  const { duration, width, height } = probe
  probe.close()
  // Enough looks to leave two or more to choose from for each frame a build takes.
  const n = Math.max(12, Math.min(most, Math.round(duration * 8)))
  const seen = new Array(n)
  const take = async (source, i) => {
    const t = ((i + 0.5) * duration) / n
    await source.seek(t)
    const { data, w, h } = source.luma()
    const { blob } = await source.encode({ maxDim: THUMB, quality: 0.7 })
    seen[i] = { t, blob, score: scoreFrame(data, w, h) }
  }
  await readTogether(file, n, take, { onProgress, cancelled })
  if (cancelled?.()) return null
  const tracker = createMotionTracker()
  const samples = seen.map(({ t, blob, score: s }) => ({ t, sharpness: s.sharpness, travel: tracker.push(s.motion, s.motionW, s.motionH).travel, thumb: blob }))
  return { duration, width, height, samples }
}

/** The chosen moments of a video as image files, in order. `times` in seconds, or shares of
 *  its length with `shares: true`. */
export async function extractFrames(file, times, { shares = false, maxDim = 0, onProgress, cancelled } = {}) {
  const stem = file.name.replace(/\.[^.]+$/, '')
  const out = new Array(times.length)
  const take = async (source, i) => {
    await source.seek(shares ? times[i] * source.duration : times[i])
    const { blob } = await source.encode({ maxDim, quality: 0.94 })
    out[i] = new File([blob], `${stem}_${String(i).padStart(4, '0')}.jpg`, { type: 'image/jpeg' })
  }
  await readTogether(file, times.length, take, { onProgress, cancelled })
  if (cancelled?.()) throw new ScanError('cancelled')
  return out
}
