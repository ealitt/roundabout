// Opening photos and videos: thumbnails, sharpness, and full frames when a build needs them.
import { openVideoSource } from '../../engine/src/utils/videoSource.js'
import { createMotionTracker, laplacianVariance, lumaOf, scoreFrame } from '../../engine/src/core/io/videoFrames.js'
import { ScanError } from './errors.js'

const THUMB = 320
const IMAGE = /\.(jpe?g|png|webp|avif|heic|heif|tiff?)$/i
const VIDEO = /\.(mp4|mov|m4v|webm|mkv|avi)$/i
export const isPhoto = (f) => f.type.startsWith('image/') || IMAGE.test(f.name)
export const isVideo = (f) => f.type.startsWith('video/') || VIDEO.test(f.name)

/** One photo's thumbnail and sharpness, or null when this browser can't open it. */
export async function readPhoto(file) {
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
  const small = new OffscreenCanvas(Math.max(1, Math.round((w * THUMB) / 640)), Math.max(1, Math.round((h * THUMB) / 640)))
  small.getContext('2d').drawImage(canvas, 0, 0, small.width, small.height)
  return { width, height, sharpness, thumb: await small.convertToBlob({ type: 'image/jpeg', quality: 0.75 }) }
}

const open = async (file, options) => {
  try {
    return await openVideoSource(file, options)
  } catch (err) {
    throw new ScanError('bad-video', err?.message)
  }
}

/** Looks through a video once: evenly spaced samples with sharpness, movement and a thumbnail. */
export async function readVideo(file, { most = 480, onProgress, cancelled } = {}) {
  const source = await open(file, { probeRate: false })
  try {
    const { duration, width, height } = source
    const n = Math.max(12, Math.min(most, Math.round(duration * 10)))
    const tracker = createMotionTracker()
    const samples = []
    for (let i = 0; i < n; i++) {
      if (cancelled?.()) return null
      const t = ((i + 0.5) * duration) / n
      await source.seek(t)
      const { data, w, h } = source.luma()
      const s = scoreFrame(data, w, h)
      const m = tracker.push(s.motion, s.motionW, s.motionH)
      const { blob } = await source.encode({ maxDim: THUMB, quality: 0.7 })
      samples.push({ t, sharpness: s.sharpness, travel: m.travel, thumb: blob })
      onProgress?.((i + 1) / n)
    }
    return { duration, width, height, samples }
  } finally {
    source.close()
  }
}

/** The chosen moments of a video as image files, in order. */
export async function extractFrames(file, times, { maxDim = 0, onProgress, cancelled } = {}) {
  const source = await open(file, { probeRate: false })
  const stem = file.name.replace(/\.[^.]+$/, '')
  const out = []
  try {
    for (const [i, t] of times.entries()) {
      if (cancelled?.()) throw new ScanError('cancelled')
      await source.seek(t)
      const { blob } = await source.encode({ maxDim, quality: 0.94 })
      out.push(new File([blob], `${stem}_${String(i).padStart(4, '0')}.jpg`, { type: 'image/jpeg' }))
      onProgress?.((i + 1) / times.length)
    }
  } finally {
    source.close()
  }
  return out
}
