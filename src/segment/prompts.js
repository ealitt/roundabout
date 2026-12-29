// Nobody has to click on every photo. Once the cameras and points are known, points on the
// object can be drawn into any photo, and that is all a segmentation model asks for.
import { look } from '../geometry/carve.js'

/**
 * Where the object is in one photo: a box around it and a few points on it, in 0..1.
 * `pos`: points on the object, in the frame the view was made for; `picture`: what the view
 * saw nearest (depthPictures), so points on the far side are not used. → null when out of view
 */
export function promptFor(view, picture, { pos, count }, spots = 4) {
  const p = [0, 0, 0]
  const us = []
  const vs = []
  const all = []
  const seen = []
  const step = Math.max(1, Math.floor(count / 6000))
  let out = 0
  for (let i = 0; i < count; i += step) {
    if (!look(view, pos[i * 3], pos[i * 3 + 1], pos[i * 3 + 2], p)) continue
    const [u, v, d] = p
    all.push([u, v])
    if (u < 0 || v < 0 || u >= 1 || v >= 1) {
      out++
      continue
    }
    us.push(u)
    vs.push(v)
    const near = picture?.near[Math.floor(v * picture.h) * picture.w + Math.floor(u * picture.w)] ?? 0
    if (!near || d <= near * 1.03) seen.push([u, v])
  }
  if (us.length < 20 || seen.length < 8 || out > us.length * 2) return null
  // A few strays must not stretch the box.
  const at = (list, q) => list[Math.min(list.length - 1, Math.max(0, Math.round(q * (list.length - 1))))]
  us.sort((a, b) => a - b)
  vs.sort((a, b) => a - b)
  const box = [at(us, 0.004), at(vs, 0.004), at(us, 0.996), at(vs, 0.996)]
  const w = box[2] - box[0]
  const h = box[3] - box[1]
  const pad = 0.015
  const depth = depthInside(all, box)
  const some = seen.filter((_, i) => i % Math.max(1, Math.floor(seen.length / 300)) === 0).map((q) => ({ q, n: depth(q) }))
  const full = Math.max(...some.map((s) => s.n))
  const left = some.filter((s) => s.n >= Math.max(2, full * 0.5))
  if (!left.length) return null
  const points = [left.reduce((a, b) => (b.n > a.n ? b : a)).q]
  while (points.length < spots) {
    let best = null
    for (const { q } of left) {
      const d = Math.min(...points.map((o) => Math.hypot((o[0] - q[0]) / w, (o[1] - q[1]) / h)))
      if (!best || d > best.d) best = { q, d }
    }
    if (!best || best.d < 0.12) break
    points.push(best.q)
  }
  return { box: [Math.max(0, box[0] - w * pad), Math.max(0, box[1] - h * pad), Math.min(1, box[2] + w * pad), Math.min(1, box[3] + h * pad)], points }
}

/**
 * How far inside the object's shape a spot lies, in 40ths of its size. Seen from the side,
 * points crowd along the edge, so counting neighbors would pick the worst places. The shape
 * goes on past the photo's own border, which is no edge of the object.
 */
function depthInside(all, [u0, v0, u1, v1]) {
  const N = 40
  const M = N * 3
  const cell = Math.max(u1 - u0, v1 - v0) / N
  const at = (u, v) => [Math.floor((u - u0) / cell) + N, Math.floor((v - v0) / cell) + N]
  const far = new Uint8Array(M * M)
  for (const [u, v] of all) {
    const [x, y] = at(u, v)
    if (x > 0 && y > 0 && x < M - 1 && y < M - 1) for (const [a, b] of [[0, 0], [1, 0], [-1, 0], [0, 1], [0, -1]]) far[(y + b) * M + x + a] = N
  }
  // Two sweeps: each cell is one step deeper than its shallowest neighbor.
  for (let y = 1; y < M - 1; y++) for (let x = 1; x < M - 1; x++) if (far[y * M + x]) far[y * M + x] = 1 + Math.min(far[(y - 1) * M + x], far[y * M + x - 1], far[(y - 1) * M + x - 1], far[(y - 1) * M + x + 1])
  for (let y = M - 2; y > 0; y--) for (let x = M - 2; x > 0; x--) if (far[y * M + x]) far[y * M + x] = Math.min(far[y * M + x], 1 + Math.min(far[(y + 1) * M + x], far[y * M + x + 1], far[(y + 1) * M + x + 1], far[(y + 1) * M + x - 1]))
  return ([u, v]) => {
    const [x, y] = at(u, v)
    return far[y * M + x] ?? 0
  }
}
