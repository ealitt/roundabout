// Finding the table, and the object standing on it. Pure functions over flat arrays.
import { median, solve3 } from './cameras.js'

const dot3 = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
const norm3 = (a) => {
  const l = Math.hypot(...a) || 1
  return [a[0] / l, a[1] / l, a[2] / l]
}

// A repeatable random source: the same photos always give the same model.
export function seeded(seed = 1) {
  let s = seed >>> 0
  return () => {
    s = (s + 0x6d2b79f5) >>> 0
    let t = Math.imul(s ^ (s >>> 15), 1 | s)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

/** Every k-th point within `radius` of `center`, at most `max` of them. */
export function sampleNear(pos, count, center, radius, max = 60_000) {
  const stride = Math.max(1, Math.floor(count / (max * 2)))
  const out = []
  for (let i = 0; i < count; i += stride) {
    const x = pos[i * 3] - center[0]
    const y = pos[i * 3 + 1] - center[1]
    const z = pos[i * 3 + 2] - center[2]
    if (x * x + y * y + z * z <= radius * radius) out.push(x, y, z)
  }
  return { points: Float64Array.from(out), stride }
}

/**
 * The surface the object stands on: the widest flat patch with every camera on one side
 * and nothing behind it. It never asks which way is up, so photos may be taken in any
 * orientation. Points and cameras relative to the focus.
 * → { normal (towards the cameras), offset, noise, share } or null
 */
export function findTable(points, cameraCenters, radius, { rounds = 15_000, random = seeded(7) } = {}) {
  const n = points.length / 3
  if (n < 200) return null
  const at = (i) => [points[i * 3], points[i * 3 + 1], points[i * 3 + 2]]
  const tolerance = radius * 0.012
  const testStep = Math.max(1, Math.floor(n / 4000))
  const measure = (normal, offset, step, tol) => {
    let on = 0
    let behind = 0
    let seen = 0
    for (let i = 0; i < n; i += step) {
      const h = points[i * 3] * normal[0] + points[i * 3 + 1] * normal[1] + points[i * 3 + 2] * normal[2] - offset
      seen++
      if (h < -tol * 3) behind++
      else if (h <= tol) on++
    }
    return { on: on / seen, behind: behind / seen }
  }
  // Around a large object the table can be under a tenth of the points, so few triples lie
  // on it: many tries, each dropped at the first test it fails.
  const quickStep = Math.max(1, Math.floor(n / 250))
  let best = null
  for (let r = 0; r < rounds; r++) {
    const a = at(Math.floor(random() * n))
    const b = at(Math.floor(random() * n))
    const c = at(Math.floor(random() * n))
    const u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]]
    const v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]]
    let normal = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
    if (Math.hypot(...normal) < radius * radius * 0.01) continue
    normal = norm3(normal)
    let offset = dot3(normal, a)
    const front = cameraCenters.filter((p) => dot3(normal, p) > offset).length / cameraCenters.length
    if (front < 0.5) {
      normal = normal.map((x) => -x)
      offset = -offset
    }
    if (Math.max(front, 1 - front) < 0.95) continue
    if (measure(normal, offset, quickStep, tolerance).behind > 0.2) continue
    const m = measure(normal, offset, testStep, tolerance)
    if (m.behind > 0.12) continue
    const score = m.on - 1.5 * m.behind
    if (!best || score > best.score) best = { normal, offset, score }
  }
  if (!best || best.score < 0.04) return null

  // Settle it by least squares on the points that lie on it, twice, tightening.
  let { normal, offset } = best
  let noise = tolerance
  for (const tol of [tolerance * 1.5, tolerance]) {
    const fit = fitPlane(points, normal, offset, tol)
    if (!fit) break
    ;({ normal, offset, noise } = fit)
  }
  const { on, behind } = measure(normal, offset, 1, Math.max(noise * 3, tolerance * 0.5))
  return { normal, offset, noise, share: on, behind }
}

function fitPlane(points, normal, offset, tol) {
  const [e1, e2] = basis(normal)
  const A = [[0, 0, 0], [0, 0, 0], [0, 0, 0]]
  const b = [0, 0, 0]
  const rows = []
  for (let i = 0; i < points.length; i += 3) {
    const p = [points[i], points[i + 1], points[i + 2]]
    const h = dot3(p, normal) - offset
    if (Math.abs(h) > tol) continue
    const row = [dot3(p, e1), dot3(p, e2), 1]
    rows.push([row, h])
    for (let r = 0; r < 3; r++) {
      b[r] += row[r] * h
      for (let c = 0; c < 3; c++) A[r][c] += row[r] * row[c]
    }
  }
  if (rows.length < 50) return null
  const x = solve3(A, b)
  if (!x) return null
  // h ≈ x0·(p·e1) + x1·(p·e2) + x2  ⇒  the plane tilts by that much.
  const raw = normal.map((v, i) => v - x[0] * e1[i] - x[1] * e2[i])
  const l = Math.hypot(...raw)
  const noise = 1.4826 * median(rows.map(([row, h]) => Math.abs(h - row[0] * x[0] - row[1] * x[1] - x[2])))
  return { normal: raw.map((v) => v / l), offset: (offset + x[2]) / l, noise }
}

/** Two unit directions that lie in the plane with this normal. */
export function basis(normal) {
  const pick = Math.abs(normal[0]) < 0.8 ? [1, 0, 0] : [0, 1, 0]
  const d = dot3(pick, normal)
  const e1 = norm3(pick.map((v, i) => v - d * normal[i]))
  const e2 = [
    normal[1] * e1[2] - normal[2] * e1[1],
    normal[2] * e1[0] - normal[0] * e1[2],
    normal[0] * e1[1] - normal[1] * e1[0],
  ]
  return [e1, e2]
}

/** The typical gap between neighboring points, from a voxel count at two sizes. */
export function pointGap(pos, count, extent) {
  // Surface points fill about (extent/cell)² cells until a cell holds about one point.
  let cell = extent / 24
  for (let k = 0; k < 9; k++) {
    const cells = new Set()
    const step = Math.max(1, Math.floor(count / 150_000))
    let used = 0
    for (let i = 0; i < count; i += step) {
      used++
      cells.add(
        Math.floor(pos[i * 3] / cell) * 73856093 + Math.floor(pos[i * 3 + 1] / cell) * 19349663 + Math.floor(pos[i * 3 + 2] / cell) * 83492791,
      )
    }
    if (used / cells.size < 2.5) return cell / Math.sqrt(step)
    cell /= 1.5
  }
  return cell
}

/**
 * Keep the object: points in table coordinates (z up, table at 0), grouped by touching
 * cells. The group nearest the middle with the most points is the object, with any part
 * of real size that sits close to it.
 * → Uint8Array keep mask, or null when nothing stands on the table
 */
export function isolateObject(p, count, { floor, reach, cell, skip = null }) {
  const cells = new Map()
  const key = (x, y, z) => (x + 2048) * 16777216 + (y + 2048) * 4096 + (z + 2048)
  const cellOf = new Float64Array(count).fill(-1)
  for (let i = 0; i < count; i++) {
    const x = p[i * 3]
    const y = p[i * 3 + 1]
    const z = p[i * 3 + 2]
    if (z < floor || x * x + y * y > reach * reach || z > 2 * reach || skip?.(i)) continue
    const c = [x, y, z].map((v) => Math.max(-2047, Math.min(2047, Math.floor(v / cell))))
    const k = key(...c)
    cellOf[i] = k
    const hit = cells.get(k)
    if (hit) hit.n++
    else cells.set(k, { c, n: 1, group: -1 })
  }
  // A cell with a single stray point joins nothing: it can't bridge two things.
  const solid = [...cells.values()].filter((c) => c.n >= 2)
  if (!solid.length) return null
  const groups = []
  for (const start of solid) {
    if (start.group >= 0) continue
    const g = { id: groups.length, n: 0, sum: [0, 0], cells: 0, min: [1e9, 1e9, 1e9], max: [-1e9, -1e9, -1e9] }
    groups.push(g)
    const stack = [start]
    start.group = g.id
    while (stack.length) {
      const cur = stack.pop()
      g.n += cur.n
      g.cells++
      for (let a = 0; a < 3; a++) {
        g.min[a] = Math.min(g.min[a], cur.c[a])
        g.max[a] = Math.max(g.max[a], cur.c[a] + 1)
      }
      g.sum[0] += (cur.c[0] + 0.5) * cur.n
      g.sum[1] += (cur.c[1] + 0.5) * cur.n
      for (let dx = -1; dx <= 1; dx++)
        for (let dy = -1; dy <= 1; dy++)
          for (let dz = -1; dz <= 1; dz++) {
            const near = cells.get(key(cur.c[0] + dx, cur.c[1] + dy, cur.c[2] + dz))
            if (near && near.group < 0 && near.n >= 2) {
              near.group = g.id
              stack.push(near)
            }
          }
    }
  }
  const score = (g) => {
    const d = (Math.hypot(g.sum[0], g.sum[1]) / g.n) * cell
    return g.cells * Math.exp(-((d / (0.45 * reach)) ** 2))
  }
  const main = groups.reduce((a, b) => (score(b) > score(a) ? b : a))
  if (main.cells < 12) return null
  const pad = Math.max(2, Math.round(0.04 * Math.max(...main.max.map((v, a) => v - main.min[a]))))
  const keepGroup = new Set([main.id])
  for (const g of groups) {
    if (g === main || g.cells < main.cells * 0.02) continue
    if ([0, 1, 2].every((a) => g.min[a] <= main.max[a] + pad && g.max[a] >= main.min[a] - pad)) keepGroup.add(g.id)
  }
  const keep = new Uint8Array(count)
  let kept = 0
  for (let i = 0; i < count; i++) {
    const k = cellOf[i]
    if (k < 0) continue
    if (keepGroup.has(cells.get(k).group)) {
      keep[i] = 1
      kept++
    }
  }
  return kept ? keep : null
}

/**
 * Points for the underside no photo saw. The lowest slice of the object, filled in, gives
 * the shape it stands on. Wherever a photo saw the table (points within `floor` of it),
 * the object can't be touching it, so an overhang doesn't become a wide foot.
 * → Float64Array of x, y pairs, `cell` apart
 */
export function footprint(p, keep, count, { cell, height, floor = 0 }) {
  // Photos rarely see all of the contact line, so the ring of low points can have a gap.
  // Try to close it gently first, then with a wider and wider reach.
  const tries = [[0.06, 0], [0.12, 0], [0.25, 0], [0.12, 0.15], [0.12, 0.3], [0.25, 0.5]]
  let best = null
  for (const [slice, reach] of tries) {
    const got = fillSlice(p, keep, count, { cell, top: Math.max(height * slice, cell * 3), reach, floor })
    if (!got) continue
    if (!best || got.share > best.share) best = got
    if (got.share > 0.6) break
  }
  return best?.xy ?? new Float64Array(0)
}

// One slice, filled. `share`: how much of the outline's hull the filling covers.
function fillSlice(p, keep, count, { cell, top, reach, floor }) {
  let minX = Infinity
  let minY = Infinity
  let maxX = -Infinity
  let maxY = -Infinity
  const low = []
  for (let i = 0; i < count; i++) {
    if (!keep[i] || p[i * 3 + 2] > top) continue
    const x = p[i * 3]
    const y = p[i * 3 + 1]
    low.push([x, y])
    minX = Math.min(minX, x)
    minY = Math.min(minY, y)
    maxX = Math.max(maxX, x)
    maxY = Math.max(maxY, y)
  }
  if (low.length < 20) return null
  const wide = Math.max(maxX - minX, maxY - minY)
  if (wide / cell > 1500) return fillSlice(p, keep, count, { cell: cell * 2, top, reach, floor })
  const grow = Math.max(4, Math.round((reach * wide) / cell / 2))
  const pad = grow + 3
  const w = Math.ceil((maxX - minX) / cell) + 2 * pad
  const h = Math.ceil((maxY - minY) / cell) + 2 * pad
  const at = (x, y) => (Math.floor((y - minY) / cell) + pad) * w + Math.floor((x - minX) / cell) + pad
  let grid = new Uint8Array(w * h)
  for (const [x, y] of low) grid[at(x, y)] = 1
  // Close gaps in the ring, fill what it surrounds, then undo the growth and one cell
  // more, so the underside doesn't stick out past the object.
  for (let k = 0; k < grow; k++) grid = spreadCells(grid, w, h, 1)
  fillInside(grid, w, h)
  for (let k = 0; k <= grow; k++) grid = spreadCells(grid, w, h, 0)
  const area = grid.reduce((n, v) => n + v, 0)
  if (!area) return null
  const share = (area * cell * cell) / (hullArea(low) || 1)

  const table = new Uint8Array(w * h)
  for (let i = 0; i < count; i++) {
    if (keep[i] || Math.abs(p[i * 3 + 2]) > floor) continue
    const [x, y] = [p[i * 3], p[i * 3 + 1]]
    if (x < minX || y < minY || x > maxX || y > maxY) continue
    if (table[at(x, y)] < 2) table[at(x, y)]++
  }
  const bare = grid.map((v, i) => (v && table[i] < 2 ? 1 : 0))
  // Nearly all of it seen as table: then the seen points are noise, not evidence.
  if (bare.reduce((n, v) => n + v, 0) > area * 0.15) grid = bare
  const xy = []
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) if (grid[y * w + x]) xy.push(minX + (x - pad + 0.5) * cell, minY + (y - pad + 0.5) * cell)
  return xy.length >= 24 ? { xy: Float64Array.from(xy), share } : null
}

function hullArea(points) {
  const s = [...points].sort((a, b) => a[0] - b[0] || a[1] - b[1])
  const half = (list) => {
    const out = []
    for (const q of list) {
      while (out.length > 1) {
        const [a, b] = out.slice(-2)
        if ((b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0]) > 0) break
        out.pop()
      }
      out.push(q)
    }
    return out.slice(0, -1)
  }
  const hull = [...half(s), ...half(s.reverse())]
  return Math.abs(hull.reduce((n, a, i) => n + a[0] * hull[(i + 1) % hull.length][1] - hull[(i + 1) % hull.length][0] * a[1], 0)) / 2
}

// Grow (value 1) or shrink (value 0) the filled cells by one.
function spreadCells(grid, w, h, value) {
  const out = grid.slice()
  for (let y = 1; y < h - 1; y++)
    for (let x = 1; x < w - 1; x++) {
      const i = y * w + x
      if (grid[i] !== value && (grid[i - 1] === value || grid[i + 1] === value || grid[i - w] === value || grid[i + w] === value)) out[i] = value
    }
  return out
}

function fillInside(grid, w, h) {
  const stack = [0]
  const outside = new Uint8Array(w * h)
  outside[0] = 1
  while (stack.length) {
    const i = stack.pop()
    const x = i % w
    for (const j of [x > 0 ? i - 1 : -1, x < w - 1 ? i + 1 : -1, i - w, i + w]) {
      if (j < 0 || j >= w * h || outside[j] || grid[j]) continue
      outside[j] = 1
      stack.push(j)
    }
  }
  for (let i = 0; i < grid.length; i++) if (!outside[i]) grid[i] = 1
}
