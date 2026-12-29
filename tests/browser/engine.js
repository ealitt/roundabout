// The engine without the app, for scripts: reconstructPhotos() on photos or a video's frames.
import * as engine from '/src/engine/pipeline.js'
import { extractFrames, readVideo } from '/src/engine/media.js'
import { pickFrames } from '/src/engine/pick.js'
import { getQuality } from '/src/engine/quality.js'

window.engine = engine
window.getQuality = getQuality
window.framesOf = async (file, level) => {
  const { samples } = await readVideo(file)
  const times = pickFrames(samples, level.frames).filter((p) => p.use).map((p) => p.t)
  return extractFrames(file, times, { maxDim: level.frameSize })
}
window.ready = true
