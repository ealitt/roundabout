// Which photos to compare in full. Comparing every photo with every other grows with the
// square of their number, and most of those pairs show different sides of the object.
//
// Two rounds, on each photo's largest features only, since those survive a change of
// distance and blur: a handful against a handful for every pair, then more of them for the
// pairs that did well. Each photo keeps its best partners, and a pair stays if either side
// wants it. The idea is in Spirula Studio's design notes ("prefilter"); the code is ours.
import * as opfs from '../../../engine/src/utils/opfs.js'
import { rootSiftToU8, toMatchSpace } from '../../../engine/src/core/features/siftDescriptors.js'
import { workerClient } from '../../geometry/workerClient.js'

export const SHORTLIST = { few: 192, most: 1536, asked: 512, partners: 32, candidates: 48, sure: 8 }
const STRIDE = 6 // floats per stored keypoint: x, y, nx, ny, size, response
const SIZE = 4

/** The rows of the `n` largest features, largest first. */
export function largest(keypoints, n) {
  const count = keypoints.length / STRIDE
  const order = Uint32Array.from({ length: count }, (_, i) => i)
  order.sort((a, b) => keypoints[b * STRIDE + SIZE] - keypoints[a * STRIDE + SIZE] || a - b)
  return order.subarray(0, Math.min(n, count))
}

/** What two photos with nothing in common score by chance: most pairs show different sides. */
export function chance(scores) {
  const s = Float32Array.from(scores, (p) => p[2]).sort()
  return s.length ? s[Math.floor(s.length * 0.4)] : 0
}

/**
 * Pairs [i, j] with i < j that either photo ranks among its best `keep`; neighbors in the row
 * always. Past a photo's best `sure`, a partner also has to score above `floor`.
 */
export function bestPartners(count, scores, keep, { sure = keep, floor = 0 } = {}) {
  const lists = Array.from({ length: count }, () => [])
  for (const [i, j, s] of scores) {
    if (s <= 0) continue
    lists[i].push([j, s])
    lists[j].push([i, s])
  }
  const chosen = new Set()
  const take = (i, j) => chosen.add(i < j ? i * count + j : j * count + i)
  lists.forEach((list, i) => {
    list.sort((a, b) => b[1] - a[1] || a[0] - b[0])
    list.slice(0, keep).forEach(([j, s], rank) => (rank < sure || s > floor) && take(i, j))
    if (i + 1 < count) take(i, i + 1)
  })
  return [...chosen].sort((a, b) => a - b).map((k) => [Math.floor(k / count), k % count])
}

async function largestDescriptors(img, { projectId, persisting }) {
  const [d, k] = await Promise.all([
    persisting ? opfs.loadDescriptors(projectId, img.uuid) : null,
    persisting ? opfs.loadKeypoints(projectId, img.uuid) : null,
  ])
  const all = toMatchSpace(d ?? img.descriptors ?? null, img, 128)
  if (!all) return new Uint8Array(0)
  const bytes = rootSiftToU8(all)
  const n = Math.floor(bytes.length / 128)
  const kp = k ?? img.keypoints?.data ?? null
  const rows = kp && kp.length / STRIDE === n ? largest(kp, SHORTLIST.most) : Uint32Array.from({ length: Math.min(n, SHORTLIST.most) }, (_, i) => Math.floor((i * n) / Math.min(n, SHORTLIST.most)))
  const out = new Uint8Array(rows.length * 128)
  rows.forEach((r, i) => out.set(bytes.subarray(r * 128, r * 128 + 128), i * 128))
  return out
}

/** In place of WebSfM's similar-photo search, with the same answer. */
export async function shortlistPairs(images, { neighbors = SHORTLIST.partners, projectId, persisting, log, isCancelled = () => false, onProgress } = {}) {
  const t0 = performance.now()
  const n = images.length
  const every = []
  for (let i = 0; i < n; i++) for (let j = i + 1; j < n; j++) every.push([i, j])
  const done = (pairs, cancelled = false) => ({ pairs: pairs.map(([i, j]) => [images[i], images[j]]), groups: 1, seconds: (performance.now() - t0) / 1000, cancelled })
  if (n <= neighbors + 1) return done(every)

  const lanes = Math.max(1, Math.min(6, (navigator.hardwareConcurrency || 4) - 1))
  const workers = Array.from({ length: lanes }, () => workerClient(() => new Worker(new URL('./shortlist.worker.js', import.meta.url), { type: 'module' }), 'Choosing which photos to compare'))
  try {
    const kinds = await Promise.all(images.map((img) => largestDescriptors(img, { projectId, persisting })))
    if (isCancelled()) return done([], true)
    onProgress?.(0.1)
    await Promise.all(workers.map((w) => w.ask('load', { descriptors: kinds })))
    const score = async (pairs, asked, against, from, to) => {
      const out = []
      const size = Math.max(8, Math.ceil(pairs.length / (lanes * 6)))
      let next = 0
      let ready = 0
      await Promise.all(
        workers.map(async (w) => {
          while (next < pairs.length && !isCancelled()) {
            const part = pairs.slice(next, (next += size))
            const s = await w.ask('score', { pairs: part, asked, against })
            part.forEach(([i, j], k) => out.push([i, j, s[k]]))
            onProgress?.(from + (to - from) * ((ready += part.length) / pairs.length))
          }
        }),
      )
      return out
    }
    // The first round only pays off when it can turn pairs away.
    const first = n > SHORTLIST.candidates ? await score(every, SHORTLIST.few, SHORTLIST.few, 0.1, 0.4) : null
    const some = first ? bestPartners(n, first, SHORTLIST.candidates, { sure: 12, floor: chance(first) }) : every
    const second = await score(some, SHORTLIST.asked, SHORTLIST.most, first ? 0.4 : 0.1, 1)
    if (isCancelled()) return done([], true)
    const pairs = bestPartners(n, second, neighbors, { sure: SHORTLIST.sure, floor: 1.5 * chance(second) + 2 })
    log?.(`Shortlist: ${pairs.length} of ${every.length} pairs (${some.length} in the second round, chance scores ${chance(second)}), ${((performance.now() - t0) / 1000).toFixed(1)} s`, 'info', 'Matching')
    return done(pairs)
  } finally {
    for (const w of workers) w.stop()
  }
}
