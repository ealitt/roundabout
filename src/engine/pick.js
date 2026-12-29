// Which photos and video frames to use. Pure.
import { median } from '../geometry/cameras.js'

/** How sharp each value is next to its neighbours: 1 = typical, below 0.6 = blurry. */
export function relativeSharpness(values, window = 7) {
  return values.map((v, i) => {
    const around = values.slice(Math.max(0, i - window), i + window + 1)
    return v / (median(around) || 1)
  })
}

const BLURRY = 0.6

/**
 * Choose `count` frames of a video. `samples`: [{ t, sharpness, travel }] in order.
 * The video is cut into equal stretches, half by time and half by how far the view moved,
 * so a pause doesn't use up the frames. The sharpest sample of each stretch is kept; a
 * stretch that is blurry throughout is left out.
 * → [{ index, t, sharp, use }]
 */
export function pickFrames(samples, count) {
  if (!samples.length) return []
  const n = Math.max(1, Math.min(count, samples.length))
  const [t0, t1] = [samples[0].t, samples[samples.length - 1].t]
  const [m0, m1] = [samples[0].travel ?? 0, samples[samples.length - 1].travel ?? 0]
  const moved = m1 - m0 > 0.5
  const along = samples.map((s) => {
    const time = t1 > t0 ? (s.t - t0) / (t1 - t0) : 0
    return moved ? 0.5 * time + 0.5 * ((s.travel - m0) / (m1 - m0)) : time
  })
  const sharp = relativeSharpness(samples.map((s) => s.sharpness), Math.max(8, Math.round(samples.length / 8)))
  const best = new Array(n).fill(-1)
  samples.forEach((_, i) => {
    const w = Math.min(n - 1, Math.floor(along[i] * n))
    if (best[w] < 0 || samples[i].sharpness > samples[best[w]].sharpness) best[w] = i
  })
  return best.filter((i) => i >= 0).map((i) => ({ index: i, t: samples[i].t, sharp: sharp[i], use: sharp[i] >= BLURRY }))
}

/** Photos: only clear failures are left out, since a set of photos has no spares. */
export function pickPhotos(sharpness) {
  const typical = median(sharpness.filter((v) => v > 0))
  return sharpness.map((v) => ({ sharp: typical ? v / typical : 1, use: !typical || v / typical >= 0.25 }))
}
