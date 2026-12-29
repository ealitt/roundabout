// Camera positions from a phone, and how they line up with the ones found from photos.
import { median } from '../geometry/cameras.js'

const transpose = (m) => m[0].map((_, i) => m.map((r) => r[i]))
const times = (A, B) => A.map((r) => B[0].map((_, j) => r.reduce((s, v, k) => s + v * B[k][j], 0)))
const apply = (R, v) => R.map((r) => r[0] * v[0] + r[1] * v[1] + r[2] * v[2])

/** [x, y, z, w] → rotation, as rows. */
export function fromQuaternion([x, y, z, w]) {
  const n = 2 / (x * x + y * y + z * z + w * w)
  return [
    [1 - n * (y * y + z * z), n * (x * y - z * w), n * (x * z + y * w)],
    [n * (x * y + z * w), 1 - n * (x * x + z * z), n * (y * z - x * w)],
    [n * (x * z - y * w), n * (y * z + x * w), 1 - n * (x * x + y * y)],
  ]
}

/**
 * An iPhone's camera → world matrix (16 numbers, row by row, y up and z backwards in the
 * camera) → { R, t }: camera = R·world + t, with y down and z forward.
 */
export function cvPose(m) {
  const right = [m[0], m[4], m[8]]
  const down = [-m[1], -m[5], -m[9]]
  const ahead = [-m[2], -m[6], -m[10]]
  const p = [m[3], m[7], m[11]]
  const R = [right, down, ahead]
  return { R, t: R.map((r) => -(r[0] * p[0] + r[1] * p[1] + r[2] * p[2])) }
}

/** A pose as the rest of the app describes a camera. `K` for a picture `width` by `height`. */
export function asCamera({ R, t, K }, name, [width, height], up = [0, 1, 0]) {
  return {
    uuid: name,
    name,
    R,
    t,
    center: [0, 1, 2].map((i) => -(R[0][i] * t[0] + R[1][i] * t[1] + R[2][i] * t[2])),
    dir: [...R[2]],
    up,
    f: K[0],
    half: Math.min(width, height) / 2,
  }
}

/** The rotation nearest to a 3×3 matrix (its polar part), or null when it is flat. */
function nearestRotation(M) {
  let R = M
  for (let i = 0; i < 40; i++) {
    const [a, b, c] = R
    const x = [b[1] * c[2] - b[2] * c[1], b[2] * c[0] - b[0] * c[2], b[0] * c[1] - b[1] * c[0]]
    const y = [c[1] * a[2] - c[2] * a[1], c[2] * a[0] - c[0] * a[2], c[0] * a[1] - c[1] * a[0]]
    const z = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    const det = a[0] * x[0] + a[1] * x[1] + a[2] * x[2]
    if (!(det > 1e-9)) return null
    R = [x, y, z].map((r, i) => r.map((v, j) => 0.5 * (R[i][j] + v / det)))
  }
  return R
}

/**
 * The turn, size and shift that take cameras found from photos onto the phone's own:
 * world = scale·R·photo + shift. Both lists hold { R, center } of the same photos, in order.
 * → { scale, R, shift, error (meters, typical), used } or null when they don't agree
 */
export function alignCameras(found, phone) {
  let use = found.map((_, i) => i)
  let fit = null
  for (let round = 0; round < 4; round++) {
    if (use.length < 3) return null
    const M = [[0, 0, 0], [0, 0, 0], [0, 0, 0]]
    for (const i of use) times(transpose(phone[i].R), found[i].R).forEach((r, a) => r.forEach((v, b) => (M[a][b] += v / use.length)))
    const R = nearestRotation(M)
    if (!R) return null
    const turned = found.map((c) => apply(R, c.center))
    const ratios = []
    for (let k = 0; k < use.length; k++) for (let l = k + 1; l < use.length; l++) {
      const d = Math.hypot(...turned[use[k]].map((v, a) => v - turned[use[l]][a]))
      if (d > 1e-9) ratios.push(Math.hypot(...phone[use[k]].center.map((v, a) => v - phone[use[l]].center[a])) / d)
    }
    const scale = median(ratios)
    if (!(scale > 0)) return null
    const shift = [0, 1, 2].map((a) => median(use.map((i) => phone[i].center[a] - scale * turned[i][a])))
    const off = found.map((_, i) => Math.hypot(...turned[i].map((v, a) => scale * v + shift[a] - phone[i].center[a])))
    const typical = median(use.map((i) => off[i]))
    fit = { scale, R, shift, error: typical, used: use.length }
    const next = found.map((_, i) => i).filter((i) => off[i] <= Math.max(3 * typical, 1e-6))
    if (next.length === use.length) break
    use = next
  }
  // The phone must have moved much farther than the two answers differ.
  const reach = Math.max(...[0, 1, 2].map((a) => Math.max(...phone.map((c) => c.center[a])) - Math.min(...phone.map((c) => c.center[a]))))
  return fit.used >= Math.max(3, found.length / 2) && fit.error < reach * 0.1 ? fit : null
}

/** Phone → photos: the other way round, for points with directions. */
export function toPhotos({ scale, R, shift }, pos, nrm) {
  const Rt = transpose(R)
  const p = new Float64Array(pos.length)
  const n = new Float32Array(nrm.length)
  for (let i = 0; i < pos.length; i += 3) {
    p.set(apply(Rt, [pos[i] - shift[0], pos[i + 1] - shift[1], pos[i + 2] - shift[2]]).map((v) => v / scale), i)
    n.set(apply(Rt, [nrm[i], nrm[i + 1], nrm[i + 2]]), i)
  }
  return { pos: p, nrm: n }
}
