import { kpX, kpY } from '../../../engine/src/core/sfm/keypointSet.js'

const LEVELS = 6

/**
 * How well known points cover a photo. Each grid, from 2 × 2 to 64 × 64 cells, counts its
 * filled cells, and a finer grid's cells count more. A pose from points all over the photo
 * is sharp; one from the same number in a corner is not.
 */
export function spreadScore(features, set, [w, h]) {
  let score = 0
  for (let l = 1; l <= LEVELS; l++) {
    const n = 1 << l
    const seen = new Uint8Array(n * n)
    let filled = 0
    for (const kp of features) {
      const x = Math.min(n - 1, Math.max(0, Math.floor((kpX(set, kp) / w) * n)))
      const y = Math.min(n - 1, Math.max(0, Math.floor((kpY(set, kp) / h) * n)))
      if (!seen[y * n + x]) {
        seen[y * n + x] = 1
        filled++
      }
    }
    score += filled * n * n
  }
  return score
}
