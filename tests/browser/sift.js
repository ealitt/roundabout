// Keypoints on the graphics card against the engine's own, for scripts.
import { detectSift } from '/engine/src/core/features/sift.js'
import { agreement, forceGpuSift, siftGpu, siftOnGpu } from '/src/engine/sift/siftGpu.js'
import { ensureDevice } from '/engine/src/workers/gpu/device.js'

window.compare = async (url, maxDim) => {
  const bmp = await createImageBitmap(await (await fetch(url)).blob())
  const k = Math.min(1, maxDim / Math.max(bmp.width, bmp.height))
  const [w, h] = [Math.round(bmp.width * k), Math.round(bmp.height * k)]
  const cx = new OffscreenCanvas(w, h).getContext('2d')
  cx.drawImage(bmp, 0, 0, w, h)
  const { data } = cx.getImageData(0, 0, w, h)
  const opts = { contrastThreshold: 0.01, maxKeypoints: 0, maxOrientations: 1 }
  const { device } = await ensureDevice()
  await siftGpu(device, data, w, h, opts)
  let t = performance.now()
  const card = await siftGpu(device, data, w, h, opts)
  const cardMs = Math.round(performance.now() - t)
  forceGpuSift(false)
  t = performance.now()
  const own = (await detectSift(data, w, h, opts)).flat
  const ownMs = Math.round(performance.now() - t)
  return { size: [w, h], cardMs, ownMs, card: (card.length - 2) / 133, own: (own.length - 2) / 133, same: agreement(own, card) }
}
window.siftOnGpu = siftOnGpu
window.ready = true
