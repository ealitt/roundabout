// Cutting a mesh flat, closing it, and measuring it. Pure functions over flat arrays.
// A mesh here is { pos: Float32Array|Float64Array, idx: Uint32Array, col?, uv? }.
import { ShapeUtils, Vector2 } from 'three'

/**
 * Keep the part of a mesh where dot(n, p) >= d. The cut edge is closed with flat faces.
 * Extra per-vertex data (col: 3 bytes, uv: 2 floats) is carried through the cut.
 * → { mesh, capFrom } where triangles from index `capFrom` on are the new flat faces
 */
export function cutPlane(mesh, n, d, { close = true } = {}) {
  const { pos, idx, col, uv } = mesh
  const count = pos.length / 3
  const side = new Float64Array(count)
  let any = false
  for (let i = 0; i < count; i++) {
    side[i] = pos[i * 3] * n[0] + pos[i * 3 + 1] * n[1] + pos[i * 3 + 2] * n[2] - d
    if (side[i] < 0) any = true
  }
  if (!any) return { mesh, capFrom: idx.length / 3 }
  const map = new Int32Array(count).fill(-1)
  const P = []
  const C = col ? [] : null
  const U = uv ? [] : null
  const keepVertex = (i) => {
    if (map[i] < 0) {
      map[i] = P.length / 3
      P.push(pos[i * 3], pos[i * 3 + 1], pos[i * 3 + 2])
      C?.push(col[i * 3], col[i * 3 + 1], col[i * 3 + 2])
      U?.push(uv[i * 2], uv[i * 2 + 1])
    }
    return map[i]
  }
  // One new vertex per cut edge, shared by both of its triangles: the cut stays joined.
  const cuts = new Map()
  const cutVertex = (a, b) => {
    const lo = Math.min(a, b)
    const hi = Math.max(a, b)
    const key = lo * count + hi
    let v = cuts.get(key)
    if (v === undefined) {
      const t = side[lo] / (side[lo] - side[hi])
      const mix = (arr, k, s) => arr[lo * s + k] + t * (arr[hi * s + k] - arr[lo * s + k])
      v = P.length / 3
      P.push(mix(pos, 0, 3), mix(pos, 1, 3), mix(pos, 2, 3))
      C?.push(mix(col, 0, 3), mix(col, 1, 3), mix(col, 2, 3))
      U?.push(mix(uv, 0, 2), mix(uv, 1, 2))
      cuts.set(key, v)
    }
    return v
  }
  const T = []
  const origin = [] // which source triangle each kept triangle came from
  const edges = [] // directed cut edges, as they must run on the cap
  for (let t = 0; t < idx.length; t += 3) {
    const tri = [idx[t], idx[t + 1], idx[t + 2]]
    const inside = tri.map((i) => side[i] >= 0)
    const k = inside[0] + inside[1] + inside[2]
    if (k === 0) continue
    if (k === 3) {
      T.push(...tri.map(keepVertex))
      origin.push(t / 3)
      continue
    }
    // Rotate so the lone vertex comes first.
    const lone = inside.findIndex((v) => v === (k === 1))
    const [a, b, c] = [tri[lone], tri[(lone + 1) % 3], tri[(lone + 2) % 3]]
    const ab = cutVertex(a, b)
    const ca = cutVertex(c, a)
    if (k === 1) {
      T.push(keepVertex(a), ab, ca)
      origin.push(t / 3)
      edges.push([ca, ab])
    } else {
      const vb = keepVertex(b)
      const vc = keepVertex(c)
      T.push(ab, vb, vc, ab, vc, ca)
      origin.push(t / 3, t / 3)
      edges.push([ab, ca])
    }
  }
  const capFrom = T.length / 3
  if (close && edges.length) {
    const caps = capLoops(edges, P, n)
    for (const [a, b, c] of caps) T.push(a, b, c)
  }
  return {
    mesh: {
      pos: Float64Array.from(P),
      idx: Uint32Array.from(T),
      ...(C ? { col: Uint8Array.from(C, (v) => Math.round(v)) } : {}),
      ...(U ? { uv: Float32Array.from(U) } : {}),
    },
    capFrom,
    origin: Uint32Array.from(origin),
  }
}

// Join the cut edges into loops and fill them, holes included.
function capLoops(edges, P, n) {
  const next = new Map()
  for (const [a, b] of edges) {
    if (a === b) continue
    if (next.has(a)) next.get(a).push(b)
    else next.set(a, [b])
  }
  const loops = []
  for (const start of [...next.keys()]) {
    while (next.get(start)?.length) {
      const loop = [start]
      let cur = next.get(start).pop()
      while (cur !== start && cur !== undefined && loop.length <= edges.length) {
        loop.push(cur)
        cur = next.get(cur)?.pop()
      }
      if (cur === start && loop.length >= 3) loops.push(loop)
    }
  }
  // Flat coordinates on the cut, seen from outside the kept part (looking along +n).
  const pick = Math.abs(n[0]) < 0.8 ? [1, 0, 0] : [0, 1, 0]
  const k = pick[0] * n[0] + pick[1] * n[1] + pick[2] * n[2]
  const len = Math.hypot(...pick.map((v, i) => v - k * n[i]))
  const e1 = pick.map((v, i) => (v - k * n[i]) / len)
  const e2 = [e1[1] * n[2] - e1[2] * n[1], e1[2] * n[0] - e1[0] * n[2], e1[0] * n[1] - e1[1] * n[0]]
  const at = (v, e) => P[v * 3] * e[0] + P[v * 3 + 1] * e[1] + P[v * 3 + 2] * e[2]
  let reach = 0
  for (const v of next.keys()) reach = Math.max(reach, Math.abs(at(v, e1)), Math.abs(at(v, e2)))
  // Points on an exactly straight run would be skipped by the triangulator and leave the
  // mesh open there, so each one is moved by a hair. Only here: the real vertex stays put.
  const hair = (v, k) => (((Math.imul(v + 1, k) >>> 0) % 1000) / 1000 - 0.5) * reach * 1e-6
  const flat = (v) => new Vector2(at(v, e1) + hair(v, 2654435761), at(v, e2) + hair(v, 1597334677))
  const shapes = loops
    .map((loop) => {
      const pts = loop.map(flat)
      return { loop, pts, area: ShapeUtils.area(pts) }
    })
    .filter((s) => s.area !== 0)
    .sort((a, b) => Math.abs(b.area) - Math.abs(a.area))
  const out = []
  const outer = []
  for (const s of shapes) {
    const depth = shapes.filter((o) => o !== s && Math.abs(o.area) > Math.abs(s.area) && insideLoop(s.pts[0], o.pts)).length
    if (depth % 2 === 0) outer.push({ ...s, holes: [] })
    else {
      const parent = [...outer].reverse().find((o) => insideLoop(s.pts[0], o.pts))
      parent?.holes.push(s)
    }
  }
  for (const o of outer) {
    const all = [...o.loop, ...o.holes.flatMap((x) => x.loop)]
    const faces = ShapeUtils.triangulateShape([...o.pts], o.holes.map((x) => [...x.pts]))
    // The cap's faces look away from the kept part: edge a→b of the loop must appear as a→b here.
    const directed = new Set(o.loop.map((v, i) => `${v}>${o.loop[(i + 1) % o.loop.length]}`))
    let agree = 0
    for (const f of faces) for (let i = 0; i < 3; i++) {
      if (directed.has(`${all[f[i]]}>${all[f[(i + 1) % 3]]}`)) agree++
      else if (directed.has(`${all[f[(i + 1) % 3]]}>${all[f[i]]}`)) agree--
    }
    for (const [a, b, c] of faces) out.push(agree >= 0 ? [all[a], all[b], all[c]] : [all[a], all[c], all[b]])
  }
  return [...out, ...leftOver(edges, out)]
}

// The triangulator can skip slivers where an earlier cut meets this one. Whatever edge it
// left open is closed with thin triangles in the same plane, so the solid stays closed.
function leftOver(edges, faces) {
  const need = new Map() // "a>b" → how many faces must still run along it
  const add = (a, b, n) => {
    const back = need.get(`${b}>${a}`) ?? 0
    if (back) {
      if (back === n) need.delete(`${b}>${a}`)
      else if (back > n) need.set(`${b}>${a}`, back - n)
      else {
        need.delete(`${b}>${a}`)
        need.set(`${a}>${b}`, n - back)
      }
    } else need.set(`${a}>${b}`, (need.get(`${a}>${b}`) ?? 0) + n)
  }
  for (const [a, b] of edges) if (a !== b) add(a, b, 1)
  for (const [a, b, c] of faces) {
    add(b, a, 1)
    add(c, b, 1)
    add(a, c, 1)
  }
  const next = new Map()
  for (const [key, n] of need) {
    const [a, b] = key.split('>').map(Number)
    for (let k = 0; k < n; k++) next.has(a) ? next.get(a).push(b) : next.set(a, [b])
  }
  const out = []
  for (const start of [...next.keys()]) {
    while (next.get(start)?.length) {
      const loop = [start]
      let cur = next.get(start).pop()
      while (cur !== undefined && cur !== start) {
        loop.push(cur)
        cur = next.get(cur)?.pop()
      }
      if (cur === start) for (let i = 1; i < loop.length - 1; i++) out.push([loop[0], loop[i], loop[i + 1]])
    }
  }
  return out
}

function insideLoop(p, pts) {
  let inside = false
  for (let i = 0, j = pts.length - 1; i < pts.length; j = i++) {
    if (pts[i].y > p.y !== pts[j].y > p.y && p.x < ((pts[j].x - pts[i].x) * (p.y - pts[i].y)) / (pts[j].y - pts[i].y) + pts[i].x) inside = !inside
  }
  return inside
}

/** Join vertices at the same place, drop empty triangles: a textured mesh back to a solid. */
export function weld(mesh, eps = 0) {
  const { pos, idx, col } = mesh
  const n = pos.length / 3
  const grid = eps > 0 ? 1 / eps : 0
  const seen = new Map()
  const map = new Uint32Array(n)
  const P = []
  const C = col ? [] : null
  for (let i = 0; i < n; i++) {
    const [x, y, z] = [pos[i * 3], pos[i * 3 + 1], pos[i * 3 + 2]]
    const key = grid ? `${Math.round(x * grid)},${Math.round(y * grid)},${Math.round(z * grid)}` : `${x},${y},${z}`
    let v = seen.get(key)
    if (v === undefined) {
      v = P.length / 3
      seen.set(key, v)
      P.push(x, y, z)
      C?.push(col[i * 3], col[i * 3 + 1], col[i * 3 + 2])
    }
    map[i] = v
  }
  const T = []
  for (let t = 0; t < idx.length; t += 3) {
    const [a, b, c] = [map[idx[t]], map[idx[t + 1]], map[idx[t + 2]]]
    if (a !== b && b !== c && c !== a) T.push(a, b, c)
  }
  return { pos: Float64Array.from(P), idx: Uint32Array.from(T), ...(C ? { col: Uint8Array.from(C) } : {}) }
}

/**
 * Close holes: each open rim up to `widest` around gets faces across it, as flat as the rim
 * allows. A longer rim does too when it lies within `flat` of a plane, like a cut. The new corners are the rim's own, so nothing that was measured moves.
 */
export function closeHoles(mesh, widest = Infinity, flat = 0) {
  const { pos, idx } = mesh
  const n = pos.length / 3
  const net = new Map() // directed edge → how many more run this way than back
  for (let t = 0; t < idx.length; t += 3) for (let k = 0; k < 3; k++) {
    const [a, b] = [idx[t + k], idx[t + ((k + 1) % 3)]]
    const back = net.get(b * n + a)
    if (back) back === 1 ? net.delete(b * n + a) : net.set(b * n + a, back - 1)
    else net.set(a * n + b, (net.get(a * n + b) ?? 0) + 1)
  }
  if (!net.size) return mesh
  // The faces that close a rim run along it the other way.
  const next = new Map()
  for (const [key, times] of net) {
    const [a, b] = [Math.floor(key / n), key % n]
    for (let i = 0; i < times; i++) next.set(b, [...(next.get(b) ?? []), a])
  }
  const T = []
  const at = (i) => [pos[i * 3], pos[i * 3 + 1], pos[i * 3 + 2]]
  const step = (v) => {
    const out = next.get(v)
    const to = out?.pop()
    if (out && !out.length) next.delete(v)
    return to
  }
  const roundabout = (rim) => rim.reduce((sum, v, i) => sum + Math.hypot(...at(v).map((x, a) => x - pos[rim[(i + 1) % rim.length] * 3 + a])), 0)
  /** How far a rim's corners lie from its plane, typically. */
  const offPlane = (rim, w) => {
    const high = rim.map((v) => at(v).reduce((sum, x, a) => sum + x * w[a], 0))
    const mean = high.reduce((x, y) => x + y) / high.length
    return Math.sqrt(high.reduce((sum, h) => sum + (h - mean) ** 2, 0) / high.length)
  }
  const close = (rim) => {
    if (rim.length < 3) return
    if (rim.length === 3) return T.push(...rim)
    // Newell's normal: the plane that fits the rim best.
    const m = [0, 0, 0]
    rim.forEach((v, i) => {
      const [p, q] = [at(v), at(rim[(i + 1) % rim.length])]
      for (let a = 0; a < 3; a++) m[a] += (p[(a + 1) % 3] - q[(a + 1) % 3]) * (p[(a + 2) % 3] + q[(a + 2) % 3])
    })
    const l = Math.hypot(...m) || 1
    const w = m.map((v) => v / l)
    if (widest < Infinity && roundabout(rim) > widest && offPlane(rim, w) > flat) return
    const low = w.map(Math.abs).indexOf(Math.min(...w.map(Math.abs)))
    const u = [0, 1, 2].map((a) => (a === low ? 1 : 0) - w[low] * w[a])
    const v = [w[1] * u[2] - w[2] * u[1], w[2] * u[0] - w[0] * u[2], w[0] * u[1] - w[1] * u[0]]
    const drawn = rim.map((i) => {
      const p = at(i)
      return new Vector2(p[0] * u[0] + p[1] * u[1] + p[2] * u[2], p[0] * v[0] + p[1] * v[1] + p[2] * v[2])
    })
    const faces = ShapeUtils.triangulateShape(drawn, [])
    if (faces.length === rim.length - 2) for (const [a, b, c] of faces) T.push(rim[a], rim[b], rim[c])
    // A rim that crosses itself when flattened: faces from its first corner always close it.
    else for (let i = 1; i + 1 < rim.length; i++) T.push(rim[0], rim[i], rim[i + 1])
  }
  while (next.size) {
    // Walk until a corner comes up again, close that round, and go on from there.
    const path = [next.keys().next().value]
    const seen = new Map([[path[0], 0]])
    for (;;) {
      const to = step(path[path.length - 1])
      if (to === undefined) break
      const from = seen.get(to)
      if (from === undefined) {
        seen.set(to, path.length)
        path.push(to)
        continue
      }
      const rim = path.splice(from)
      for (const v of rim) seen.delete(v)
      close(rim)
      path.push(to)
      seen.set(to, path.length - 1)
      if (path.length === 1 && !next.has(to)) break
    }
  }
  return { ...mesh, idx: Uint32Array.from([...idx, ...T]) }
}

/**
 * An open surface as a solid: a second surface `thickness` behind it, joined along the rims.
 * For things seen from one side only, where nobody knows what the back looks like.
 */
export function thicken(mesh, thickness) {
  const { pos, idx, col } = mesh
  const n = pos.length / 3
  let nrm = new Float64Array(pos.length)
  const around = Array.from({ length: n }, () => [])
  const open = new Map()
  for (let t = 0; t < idx.length; t += 3) {
    const [a, b, c] = [idx[t] * 3, idx[t + 1] * 3, idx[t + 2] * 3]
    const u = [0, 1, 2].map((k) => pos[b + k] - pos[a + k])
    const v = [0, 1, 2].map((k) => pos[c + k] - pos[a + k])
    const f = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
    for (const i of [a, b, c]) for (let k = 0; k < 3; k++) nrm[i + k] += f[k]
    for (let k = 0; k < 3; k++) {
      const [p, q] = [idx[t + k], idx[t + ((k + 1) % 3)]]
      around[p].push(q)
      const back = q * n + p
      if (open.has(back)) open.get(back) === 1 ? open.delete(back) : open.set(back, open.get(back) - 1)
      else open.set(p * n + q, (open.get(p * n + q) ?? 0) + 1)
    }
  }
  const unit = (m) => {
    for (let i = 0; i < m.length; i += 3) {
      const l = Math.hypot(m[i], m[i + 1], m[i + 2]) || 1
      for (let k = 0; k < 3; k++) m[i + k] /= l
    }
    return m
  }
  unit(nrm)
  // Evened out, so the back stays smooth where the front is rough.
  for (let round = 0; round < 6; round++) {
    const next = Float64Array.from(nrm)
    around.forEach((list, i) => list.forEach((j) => [0, 1, 2].forEach((k) => (next[i * 3 + k] += nrm[j * 3 + k]))))
    nrm = unit(next)
  }
  const P = new Float64Array(pos.length * 2)
  P.set(pos)
  for (let i = 0; i < pos.length; i++) P[pos.length + i] = pos[i] - nrm[i] * thickness
  const T = Array.from(idx)
  for (let t = 0; t < idx.length; t += 3) T.push(idx[t] + n, idx[t + 2] + n, idx[t + 1] + n)
  for (const [key, times] of open) {
    const [a, b] = [Math.floor(key / n), key % n]
    for (let i = 0; i < times; i++) T.push(b, a, a + n, b, a + n, b + n)
  }
  return { pos: P, idx: Uint32Array.from(T), ...(col ? { col: Uint8Array.from([...col, ...col]) } : {}) }
}

/** Keep the pieces with at least `share` of the largest piece's triangles. */
export function dropCrumbs(mesh, share = 0.03) {
  const { pos, idx, col } = mesh
  const n = pos.length / 3
  const parent = Uint32Array.from({ length: n }, (_, i) => i)
  const find = (i) => {
    while (parent[i] !== i) {
      parent[i] = parent[parent[i]]
      i = parent[i]
    }
    return i
  }
  for (let t = 0; t < idx.length; t += 3) {
    const a = find(idx[t])
    parent[find(idx[t + 1])] = a
    parent[find(idx[t + 2])] = a
  }
  const size = new Map()
  for (let t = 0; t < idx.length; t += 3) {
    const r = find(idx[t])
    size.set(r, (size.get(r) ?? 0) + 1)
  }
  const top = Math.max(0, ...size.values())
  const map = new Int32Array(n).fill(-1)
  const P = []
  const C = col ? [] : null
  const T = []
  for (let t = 0; t < idx.length; t += 3) {
    if (size.get(find(idx[t])) < top * share) continue
    for (let k = 0; k < 3; k++) {
      const i = idx[t + k]
      if (map[i] < 0) {
        map[i] = P.length / 3
        P.push(pos[i * 3], pos[i * 3 + 1], pos[i * 3 + 2])
        C?.push(col[i * 3], col[i * 3 + 1], col[i * 3 + 2])
      }
      T.push(map[i])
    }
  }
  return { pos: Float64Array.from(P), idx: Uint32Array.from(T), ...(C ? { col: Uint8Array.from(C) } : {}) }
}

/**
 * Size, volume, and whether the surface is closed: every edge has as many faces on one side
 * as on the other. That is two, or four where the solid touches itself along an edge.
 */
export function inspect(mesh) {
  const { pos, idx } = mesh
  const min = [Infinity, Infinity, Infinity]
  const max = [-Infinity, -Infinity, -Infinity]
  for (let i = 0; i < pos.length; i++) {
    const a = i % 3
    if (pos[i] < min[a]) min[a] = pos[i]
    if (pos[i] > max[a]) max[a] = pos[i]
  }
  const n = pos.length / 3
  // Each edge as one number, sorted, so two million triangles take about a second.
  // Even values run low to high, odd ones back: a closed edge has as many of each.
  const edges = new Float64Array(idx.length)
  let six = 0
  for (let t = 0; t < idx.length; t += 3) {
    const a = idx[t] * 3
    const b = idx[t + 1] * 3
    const c = idx[t + 2] * 3
    six +=
      pos[a] * (pos[b + 1] * pos[c + 2] - pos[b + 2] * pos[c + 1]) +
      pos[a + 1] * (pos[b + 2] * pos[c] - pos[b] * pos[c + 2]) +
      pos[a + 2] * (pos[b] * pos[c + 1] - pos[b + 1] * pos[c])
    for (let k = 0; k < 3; k++) {
      const u = idx[t + k]
      const v = idx[t + ((k + 1) % 3)]
      edges[t + k] = u < v ? 2 * (u * n + v) : 2 * (v * n + u) + 1
    }
  }
  edges.sort()
  let open = 0
  for (let i = 0; i < edges.length; ) {
    const base = edges[i] - (edges[i] % 2)
    let there = 0
    let back = 0
    while (i < edges.length && edges[i] - base < 2) {
      if (edges[i] === base) there++
      else back++
      i++
    }
    if (there !== back) open++
  }
  return {
    min,
    max,
    size: max.map((v, a) => v - min[a]),
    volume: six / 6,
    triangles: idx.length / 3,
    vertices: n,
    openEdges: open,
    closed: open === 0 && idx.length > 0,
  }
}

/** Apply p' = s·R·(p − c) + o. */
export function place(pos, { R = [[1, 0, 0], [0, 1, 0], [0, 0, 1]], center = [0, 0, 0], scale = 1, shift = [0, 0, 0] }) {
  const out = new Float64Array(pos.length)
  for (let i = 0; i < pos.length; i += 3) {
    const x = pos[i] - center[0]
    const y = pos[i + 1] - center[1]
    const z = pos[i + 2] - center[2]
    for (let a = 0; a < 3; a++) out[i + a] = scale * (R[a][0] * x + R[a][1] * y + R[a][2] * z) + shift[a]
  }
  return out
}
