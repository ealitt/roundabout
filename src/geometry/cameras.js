// What the camera positions say about the scene, before any surface exists.

const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
export const median = (list) => {
  const s = [...list].sort((a, b) => a - b)
  return s.length ? s[s.length >> 1] : 0
}

/** Solve a 3×3 linear system (Cramer), or null when it is flat. */
export function solve3(A, b) {
  const det = (m) =>
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) -
    m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) +
    m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
  const d = det(A)
  if (Math.abs(d) < 1e-12) return null
  return [0, 1, 2].map((c) => det(A.map((row, r) => row.map((v, k) => (k === c ? b[r] : v)))) / d)
}

/**
 * Where the cameras look: the point nearest to every viewing axis, and how much of the
 * scene a photo spans there. That is the object, for photos taken around it.
 * → { center, radius, distance } or null
 */
export function focusOf(cameras) {
  if (cameras.length < 3) return null
  let weights = cameras.map(() => 1)
  let center = null
  // Reweighted, so a few photos pointing elsewhere don't pull the point away.
  for (let round = 0; round < 6; round++) {
    const A = [[0, 0, 0], [0, 0, 0], [0, 0, 0]]
    const b = [0, 0, 0]
    cameras.forEach((cam, n) => {
      const w = weights[n]
      for (let i = 0; i < 3; i++) {
        for (let j = 0; j < 3; j++) {
          const m = (i === j ? 1 : 0) - cam.dir[i] * cam.dir[j]
          A[i][j] += w * m
          b[i] += w * m * cam.center[j]
        }
      }
    })
    center = solve3(A, b)
    if (!center) return null
    const off = cameras.map((cam) => {
      const d = center.map((v, i) => v - cam.center[i])
      const along = dot(d, cam.dir)
      return Math.hypot(...d.map((v, i) => v - along * cam.dir[i]))
    })
    const scale = median(off) || 1e-9
    weights = off.map((o) => 1 / (1 + (o / (2 * scale)) ** 2))
  }
  const far = cameras.map((cam) => Math.hypot(...center.map((v, i) => v - cam.center[i])))
  const distance = median(far)
  // The photos that show the most decide how much belongs to it, not the ones up close.
  const spans = cameras.map((cam, i) => (far[i] * cam.half) / cam.f).sort((a, b) => a - b)
  const radius = Math.max((distance * median(cameras.map((cam) => cam.half / cam.f))), spans[Math.floor(spans.length * 0.9)])
  return { center, radius, distance }
}

/**
 * The `count` cameras that together see the object from the most sides: each next one is
 * the farthest from all chosen before it. → their uuids
 */
export function spreadViews(cameras, count) {
  if (cameras.length <= count) return cameras.map((c) => c.uuid)
  const gap = cameras.map(() => Infinity)
  const chosen = []
  let next = 0
  while (chosen.length < count) {
    chosen.push(cameras[next].uuid)
    const from = cameras[next].center
    gap[next] = -1
    cameras.forEach((cam, i) => {
      if (gap[i] >= 0) gap[i] = Math.min(gap[i], Math.hypot(...cam.center.map((v, a) => v - from[a])))
    })
    next = gap.indexOf(Math.max(...gap))
  }
  return chosen
}
