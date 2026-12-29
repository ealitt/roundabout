// A saved LiDAR scan → a cloud of points in meters, in the shape the photo engine gives.
import { focusOf } from '../geometry/cameras.js'
import { workerClient } from '../geometry/workerClient.js'
import { asCamera } from './pose.js'
import { boxFor } from './volume.js'

const client = workerClient(() => new Worker(new URL('./lidar.worker.js', import.meta.url), { type: 'module' }), 'Merging the depth')
export const lidar = client.ask
export const stopLidar = client.stop

const COLOR = 640 // long side of the pictures the points are colored from

export async function smallPicture(source) {
  const bitmap = await createImageBitmap(source)
  const k = Math.min(1, COLOR / Math.max(bitmap.width, bitmap.height))
  const [width, height] = [Math.round(bitmap.width * k), Math.round(bitmap.height * k)]
  const ctx = new OffscreenCanvas(width, height).getContext('2d', { willReadFrequently: true })
  ctx.drawImage(bitmap, 0, 0, width, height)
  bitmap.close()
  return { width, height, data: ctx.getImageData(0, 0, width, height).data }
}

/** One frame of the packed depth that a scan keeps. */
export const frameAt = ({ width, height, depth, conf }, i) => ({
  depth: depth.slice(i * width * height, (i + 1) * width * height),
  conf: conf ? conf.slice(i * width * height, (i + 1) * width * height) : null,
})

/**
 * scan.lidar { width, height, frames: [{ R, t, K, photo }] }, packed { depth, conf },
 * readPhoto(key) → Blob. → { cloud, cameras, focus, stats }
 */
export async function fuseScan({ lidar: info, packed, readPhoto, cells, onFraction, cancelled }) {
  const { width, height, frames } = info
  const cameras = frames.map((f, i) => asCamera(f, `d${i}`, [width, height]))
  const focus = focusOf(cameras)
  if (!focus) return null
  await lidar('start', boxFor(focus, cells))
  try {
    for (const [i, f] of frames.entries()) {
      if (cancelled?.()) return null
      const color = f.photo ? await readPhoto(f.photo).then(smallPicture).catch(() => null) : null
      const frame = { ...frameAt({ ...info, ...packed }, i), R: f.R, t: f.t, K: f.K, color }
      await lidar('add', { frames: [frame], width, height }, [frame.depth.buffer, ...(frame.conf ? [frame.conf.buffer] : []), ...(color ? [color.data.buffer] : [])])
      onFraction?.((i + 1) / frames.length)
    }
    const cloud = await lidar('points', {})
    return { cloud, cameras, focus, stats: { photos: frames.length, placed: frames.length, unplaced: [], points: cloud.count, error: null } }
  } finally {
    await lidar('end').catch(() => {})
  }
}
