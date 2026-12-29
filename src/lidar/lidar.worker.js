// Holds one volume and merges depth pictures into it, for a saved scan and for a live one.
import { answer } from '../geometry/workerClient.js'
import { kernels } from '../engine/kernels/kernels.js'
import { Volume } from './volume.js'

let volume = null
answer({
  async start(box) {
    volume?.free()
    volume = null
    const X = await kernels()
    if (!X) throw new Error('This browser can’t run the depth merging')
    volume = new Volume(X, box)
    return true
  },
  add({ frames, width, height }) {
    for (const f of frames) volume.add(f, width, height, f.color ?? null)
    return volume.views
  },
  points: (options) => volume.points(options),
  end() {
    volume?.free()
    volume = null
    return true
  },
})
