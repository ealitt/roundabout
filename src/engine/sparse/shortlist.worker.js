// Counts, for pairs of photos, how many of one's largest features have a clear and mutual
// partner in the other.
import { answer } from '../../geometry/workerClient.js'
import { matchBytes } from '../kernels/matching.js'
import { matchDescriptors } from '../../../engine/src/core/features/bruteforce.js'

let photos = []
const head = (d, n) => d.subarray(0, Math.min(d.length, n * 128))
const HOW = { dim: 128, ratioThreshold: 0.8, crossCheck: true }

answer({
  load({ descriptors }) {
    photos = descriptors
    return true
  },
  async score({ pairs, asked, against }) {
    const out = new Float32Array(pairs.length)
    for (let k = 0; k < pairs.length; k++) {
      const [i, j] = pairs[k]
      const a = head(photos[i], asked)
      const b = head(photos[j], against)
      if (!a.length || !b.length) continue
      const m = await matchBytes(a, b, HOW)
      out[k] = m ? m.length / 3 : (await matchDescriptors(a, b, HOW)).count
    }
    return out
  },
})
