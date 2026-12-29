// A finished model and the edits on it. Edits are kept apart from the geometry, so each
// one can be undone and every export starts from the same clean solid.
//
// model {
//   solid     { pos, idx, col }              upright, base at z = 0, in the scan's own units
//   textured  { pos, idx, uv, groups, pages } or null: the same surface with photo colour
//   check     inspect(solid), made once at the end of a build
//   cameras   [{ name, center, dir }]        upright
//   edits     { turn: 3×3, crop: { min, max } | null, mmPerUnit: number | null }
// }
import { cutPlane, inspect, place } from './solid.js'

export const NO_EDITS = () => ({ turn: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], crop: null, mmPerUnit: null })

const mul = (A, B) => A.map((r) => [0, 1, 2].map((c) => r[0] * B[0][c] + r[1] * B[1][c] + r[2] * B[2][c]))
const QUARTER = {
  x: [[1, 0, 0], [0, 0, -1], [0, 1, 0]],
  y: [[0, 0, 1], [0, 1, 0], [-1, 0, 0]],
  z: [[0, -1, 0], [1, 0, 0], [0, 0, 1]],
}
export const quarterTurn = (turn, axis) => mul(QUARTER[axis], turn)

export function boundsOf(pos) {
  const min = [Infinity, Infinity, Infinity]
  const max = [-Infinity, -Infinity, -Infinity]
  for (let i = 0; i < pos.length; i++) {
    const a = i % 3
    if (pos[i] < min[a]) min[a] = pos[i]
    if (pos[i] > max[a]) max[a] = pos[i]
  }
  return { min, max, size: max.map((v, a) => v - min[a]) }
}

/** Where the solid sits after its turn, before size: used by the crop sliders and the view. */
export function turnedBounds(model, edits = model.edits) {
  return boundsOf(place(model.solid.pos, { R: edits.turn }))
}

const planesOf = (crop, full) => {
  const out = []
  if (!crop) return out
  for (let a = 0; a < 3; a++) {
    const n = [0, 0, 0]
    n[a] = 1
    const slack = full.size[a] * 1e-4
    if (crop.min[a] > full.min[a] + slack) out.push([n, crop.min[a]])
    if (crop.max[a] < full.max[a] - slack) out.push([n.map((v) => -v), -crop.max[a]])
  }
  return out
}

/**
 * The model as it leaves the app: turned, cropped and closed, in millimetres when a size
 * is set, standing on z = 0 and centred. The crop box is in turned coordinates.
 * → { solid, textured, caps, check, units: 'mm' | 'none' }
 */
export function finished(model, { withTexture = false } = {}) {
  const { turn, crop, mmPerUnit } = model.edits
  let solid = { ...model.solid, pos: place(model.solid.pos, { R: turn }) }
  const full = boundsOf(solid.pos)
  const planes = planesOf(crop, full)
  let caps = null
  for (const [n, d] of planes) {
    if (caps) caps = cutPlane(caps, n, d, { close: false }).mesh
    const cut = cutPlane(solid, n, d)
    if (withTexture && cut.capFrom < cut.mesh.idx.length / 3) {
      const fresh = part(cut.mesh, cut.capFrom)
      caps = caps ? join(caps, fresh) : fresh
    }
    solid = cut.mesh
  }
  let textured = null
  if (withTexture && model.textured) {
    textured = { ...model.textured, pos: place(model.textured.pos, { R: turn }) }
    for (const [n, d] of planes) {
      const page = pageOfTriangles(textured)
      const { mesh, origin } = cutPlane({ pos: textured.pos, idx: textured.idx, uv: textured.uv }, n, d, { close: false })
      if (origin) textured = { ...textured, ...regroup(mesh, Array.from(origin, (t) => page[t])) }
    }
  }
  if (!solid.idx.length) return { solid: null, textured: null, caps: null, check: null, units: 'none' }
  const b = boundsOf(solid.pos)
  const scale = mmPerUnit ?? 1
  const move = { scale, center: [(b.min[0] + b.max[0]) / 2, (b.min[1] + b.max[1]) / 2, b.min[2]] }
  const moved = (m) => m && { ...m, pos: place(m.pos, move) }
  solid = moved(solid)
  // Without a cut the surface is the one that was checked when it was built.
  const known = !planes.length && model.check
  const check = known ? { ...known, ...boundsOf(solid.pos), volume: known.volume * scale ** 3 } : inspect(solid)
  return { solid, textured: moved(textured), caps: moved(caps), check, units: mmPerUnit ? 'mm' : 'none', move }
}

function part(mesh, fromTriangle) {
  const idx = mesh.idx.slice(fromTriangle * 3)
  const map = new Map()
  const pos = []
  const col = []
  const out = idx.map((i) => {
    if (!map.has(i)) {
      map.set(i, map.size)
      pos.push(mesh.pos[i * 3], mesh.pos[i * 3 + 1], mesh.pos[i * 3 + 2])
      if (mesh.col) col.push(mesh.col[i * 3], mesh.col[i * 3 + 1], mesh.col[i * 3 + 2])
    }
    return map.get(i)
  })
  // One even colour: the cut shows an inside that no photo saw.
  const mean = [0, 1, 2].map((a) => col.reduce((s, v, i) => (i % 3 === a ? s + v : s), 0) / (col.length / 3))
  return { pos: Float64Array.from(pos), idx: out, col: mesh.col ? Uint8Array.from(col, (_, i) => mean[i % 3]) : undefined }
}

const glue = (Type, a, b) => {
  const out = new Type(a.length + b.length)
  out.set(a)
  out.set(b, a.length)
  return out
}
function join(a, b) {
  const k = a.pos.length / 3
  return {
    pos: glue(Float64Array, a.pos, b.pos),
    idx: glue(Uint32Array, a.idx, b.idx.map((i) => i + k)),
    ...(a.col && b.col ? { col: glue(Uint8Array, a.col, b.col) } : {}),
  }
}

export function pageOfTriangles({ idx, groups }) {
  const out = new Int32Array(idx.length / 3)
  for (const g of groups) out.fill(g.page, g.start, g.start + g.count)
  return out
}

function regroup(mesh, page) {
  const order = page.map((_, t) => t).sort((a, b) => page[a] - page[b] || a - b)
  const idx = new Uint32Array(mesh.idx.length)
  const groups = []
  order.forEach((t, k) => {
    idx.set(mesh.idx.subarray(t * 3, t * 3 + 3), k * 3)
    const g = groups[groups.length - 1]
    if (g?.page === page[t]) g.count++
    else groups.push({ page: page[t], start: k, count: 1 })
  })
  return { ...mesh, idx, groups }
}
