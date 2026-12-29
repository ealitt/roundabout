// A point from all the photos that see it, when some of them may be wrong.

const centerOf = ({ R, t }) => [0, 1, 2].map((k) => -(R[0][k] * t[0] + R[1][k] * t[1] + R[2][k] * t[2]))

/** How far off, in pixels, a point lands from where a photo saw it. Behind it: never. */
export function errorAt({ R, t, K }, x, y, z, u, v) {
  const d = R[2][0] * x + R[2][1] * y + R[2][2] * z + t[2]
  if (!(d > 1e-9)) return Infinity
  const a = (K.fx * (R[0][0] * x + R[0][1] * y + R[0][2] * z + t[0])) / d + K.cx - u
  const b = (K.fy * (R[1][0] * x + R[1][1] * y + R[1][2] * z + t[1])) / d + K.cy - v
  return Math.hypot(a, b)
}

function ray({ cam: { R, K }, x, y }) {
  const a = (x - K.cx) / K.fx
  const b = (y - K.cy) / K.fy
  const l = Math.hypot(a, b, 1)
  return [0, 1, 2].map((k) => (R[0][k] * a + R[1][k] * b + R[2][k]) / l)
}

/** Where two lines of sight pass closest. */
function between(ca, da, cb, db) {
  const w = [cb[0] - ca[0], cb[1] - ca[1], cb[2] - ca[2]]
  const dot = da[0] * db[0] + da[1] * db[1] + da[2] * db[2]
  const wa = w[0] * da[0] + w[1] * da[1] + w[2] * da[2]
  const wb = w[0] * db[0] + w[1] * db[1] + w[2] * db[2]
  const den = 1 - dot * dot
  if (den < 1e-12) return null
  const s = (wa - dot * wb) / den
  const t = (dot * wa - wb) / den
  if (s <= 0 || t <= 0) return null
  return [0, 1, 2].map((k) => (ca[k] + s * da[k] + cb[k] + t * db[k]) / 2)
}

/** The point that fits all `views` best, from a start: a few Gauss-Newton steps. */
export function polish(at, views, steps = 4) {
  let [x, y, z] = at
  for (let n = 0; n < steps; n++) {
    const H = [0, 0, 0, 0, 0, 0]
    const g = [0, 0, 0]
    for (const { cam: { R, t, K }, x: u, y: v } of views) {
      const d = R[2][0] * x + R[2][1] * y + R[2][2] * z + t[2]
      if (!(d > 1e-9)) return null
      const px = (R[0][0] * x + R[0][1] * y + R[0][2] * z + t[0]) / d
      const py = (R[1][0] * x + R[1][1] * y + R[1][2] * z + t[1]) / d
      const ru = K.fx * px + K.cx - u
      const rv = K.fy * py + K.cy - v
      const ju = [0, 1, 2].map((k) => (K.fx * (R[0][k] - px * R[2][k])) / d)
      const jv = [0, 1, 2].map((k) => (K.fy * (R[1][k] - py * R[2][k])) / d)
      let m = 0
      for (let a = 0; a < 3; a++) {
        g[a] += ju[a] * ru + jv[a] * rv
        for (let b = a; b < 3; b++) H[m++] += ju[a] * ju[b] + jv[a] * jv[b]
      }
    }
    const [a, b, c, e, f, i] = H
    const A = e * i - f * f
    const B = c * f - b * i
    const C = b * f - c * e
    const det = a * A + b * B + c * C
    if (!(Math.abs(det) > 1e-30)) break
    const dx = (A * g[0] + B * g[1] + C * g[2]) / det
    const dy = (B * g[0] + (a * i - c * c) * g[1] + (b * c - a * f) * g[2]) / det
    const dz = (C * g[0] + (b * c - a * f) * g[1] + (a * e - b * b) * g[2]) / det
    x -= dx
    y -= dy
    z -= dz
    if (!Number.isFinite(x + y + z)) return null
  }
  return [x, y, z]
}

/**
 * `views` [{ cam, x, y, … }], the first one new. Every pair wide enough proposes a point, the
 * proposal most views agree on wins, and those views settle it. → { at, views } or null
 */
export function pointFrom(views, { gate, minAngle }) {
  const known = views.map((v) => ({ v, c: centerOf(v.cam), d: ray(v) }))
  const wide = Math.cos((minAngle * Math.PI) / 180)
  let best = null
  // A long list is mostly neighbors saying the same thing.
  const some = known.length > 8 ? [known[0], ...Array.from({ length: 7 }, (_, k) => known[1 + Math.floor((k * (known.length - 1)) / 7)])] : known
  for (let a = 0; a < some.length; a++)
    for (let b = a + 1; b < some.length; b++) {
      const [p, q] = [some[a], some[b]]
      const cos = p.d[0] * q.d[0] + p.d[1] * q.d[1] + p.d[2] * q.d[2]
      if (cos > wide) continue
      const at = between(p.c, p.d, q.c, q.d)
      if (!at) continue
      let sum = 0
      const fit = []
      for (const { v } of known) {
        const e = errorAt(v.cam, ...at, v.x, v.y)
        if (e > gate) continue
        fit.push(v)
        sum += e
      }
      if (fit.length < 2 || !fit.includes(p.v) || !fit.includes(q.v)) continue
      if (!best || fit.length > best.fit.length || (fit.length === best.fit.length && sum < best.sum)) best = { at, fit, sum }
    }
  if (!best) return null
  const at = polish(best.at, best.fit)
  if (!at) return null
  const fit = best.fit.filter((v) => errorAt(v.cam, ...at, v.x, v.y) <= gate)
  if (fit.length < 2) return null
  // The polished point has to be seen from two directions far enough apart, too.
  const dirs = fit.map((v) => {
    const c = centerOf(v.cam)
    const l = Math.hypot(at[0] - c[0], at[1] - c[1], at[2] - c[2])
    return [0, 1, 2].map((k) => (at[k] - c[k]) / l)
  })
  if (!dirs.some((p, a) => dirs.some((q, b) => b > a && p[0] * q[0] + p[1] * q[1] + p[2] * q[2] < wide))) return null
  return { at, views: fit }
}
