// Takes off the rim of background that depth matching glues to an object's outline. A window
// near the outline sees mostly the object, so background pixels beside it get the object's
// depth. They give themselves away by their color: it is the background's.

/**
 * Sets depth to 0 for pixels just inside a jump in depth whose color is that of the far side
 * and not that of the object. `reach`: how wide the rim can be, in pixels. → how many
 */
export function trimHalo(depth, rgb, w, h, reach = 5) {
  const JUMP = 1.04
  const APART = 45 // how different object and background must look for the color to tell
  const WAYS = [[1, 0], [-1, 0], [0, 1], [0, -1], [1, 1], [-1, -1], [1, -1], [-1, 1]]
  const off = (i, j) => Math.hypot(rgb[i * 3] - rgb[j * 3], rgb[i * 3 + 1] - rgb[j * 3 + 1], rgb[i * 3 + 2] - rgb[j * 3 + 2])
  const drop = []
  const m = reach + 2
  for (let y = m; y < h - m; y++)
    for (let x = m; x < w - m; x++) {
      const i = y * w + x
      const d = depth[i]
      if (!(d > 0)) continue
      let votes = 0
      for (const [dx, dy] of WAYS) {
        let k = 1
        while (k <= reach && !(depth[i + k * (dy * w + dx)] > d * JUMP)) k++
        if (k > reach) continue
        // The far side, a step past the jump, and the most different thing on this side.
        const far = i + (k + 1) * (dy * w + dx)
        if (!(depth[far] > d * JUMP)) continue
        let apart = 0
        for (let b = 1; b <= m; b++) {
          const j = i - b * (dy * w + dx)
          if (depth[j] > 0 && Math.abs(depth[j] / d - 1) < JUMP - 1) apart = Math.max(apart, off(j, far))
        }
        if (apart <= APART) continue
        // Such a rim starts at the jump, so everything from there to here looks like it.
        let same = true
        for (let s = 0; s < k && same; s++) same = off(i + s * (dy * w + dx), far) < apart * 0.3
        votes += same ? 1 : -1
      }
      if (votes > 0) drop.push(i)
    }
  for (const i of drop) depth[i] = 0
  return drop.length
}
