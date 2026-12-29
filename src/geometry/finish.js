// From the raw cloud to a printable solid: find the table, keep the object, give it a
// flat closed base. Runs in finish.worker.js; pure, so the tests call it directly.
import { basis, findTable, footprint, isolateObject, pointGap, sampleNear } from './table.js'
import { cutPlane, dropCrumbs, place, weld } from './solid.js'
import { median } from './cameras.js'

const IDENTITY = [[1, 0, 0], [0, 1, 0], [0, 0, 1]]
const transpose = (m) => m[0].map((_, i) => m.map((r) => r[i]))
const turn = (R, v) => R.map((r) => r[0] * v[0] + r[1] * v[1] + r[2] * v[2])

/**
 * Pick the points the surface is built from.
 * cloud { count, pos, nrm, col } in the photos' frame → {
 *   points  { count, pos, nrm, col } upright, the table at z = 0 (or at the lowest point)
 *   frame   { R, center }: upright = R·(p − center)
 *   gap     typical distance between points
 *   report  { table: bool, tableShare, kept, base: bool }
 * }
 */
export function prepareObject({ cloud, cameras, focus, removeTable = true, flatBase = true }) {
  const { count, pos, nrm, col } = cloud
  const reach = focus.radius
  const cams = cameras.map((c) => c.center.map((v, i) => v - focus.center[i]))
  const { points: near, stride } = sampleNear(pos, count, focus.center, reach * 1.1)
  const table = findTable(near, cams, reach)

  // Which way is up: the table says so. Without one, the photos' own upright.
  let up = table?.normal
  if (!up) {
    const mean = [0, 1, 2].map((a) => cameras.reduce((s, c) => s + c.up[a], 0))
    const l = Math.hypot(...mean) || 1
    up = mean.map((v) => v / l)
  }
  let [e1, e2] = basis(up)
  // The first photo looks at the front.
  const first = cams[0]
  const [fx, fy] = [e1, e2].map((e) => e.reduce((s, v, i) => s + v * first[i], 0))
  const fl = Math.hypot(fx, fy)
  if (fl > 1e-9) {
    const back = e1.map((v, i) => (-fx * v - fy * e2[i]) / fl)
    const right = [back[1] * up[2] - back[2] * up[1], back[2] * up[0] - back[0] * up[2], back[0] * up[1] - back[1] * up[0]]
    e1 = right
    e2 = back
  }
  const R = [e1, e2, up]
  const drop = table ? table.offset : 0
  const center = focus.center.map((v, i) => v + up[i] * drop)
  const p = place(pos, { R, center })

  let keep = null
  const gap = pointGap(near, near.length / 3, reach * 2) / Math.sqrt(stride)
  if (table && removeTable) {
    const floor = Math.max(table.noise * 3, gap * 1.2, reach * 0.006)
    // Close to the table, a point that faces straight up is still the table: the noisy rim
    // around the contact line. The object's own sides face outwards there.
    const rim = Math.max(floor * 4, reach * 0.06)
    const facing = (i) => up[0] * nrm[i * 3] + up[1] * nrm[i * 3 + 1] + up[2] * nrm[i * 3 + 2]
    const isRim = (i) => p[i * 3 + 2] < rim && facing(i) > 0.7
    const find = (skip) => isolateObject(p, count, { floor, reach: reach * 0.95, cell: Math.max(gap * 3, reach / 90), skip })
    keep = find(isRim)
    // Something as flat as a coin is all rim: then height alone decides.
    if (!keep || topOf(p, keep) < rim * 1.5) keep = find() ?? keep
  }
  const isolated = !!keep
  if (!keep) {
    keep = new Uint8Array(count)
    for (let i = 0; i < count; i++) if (Math.hypot(p[i * 3], p[i * 3 + 1]) < reach * 1.05 && Math.abs(p[i * 3 + 2]) < reach * 2) keep[i] = 1
  }

  const kept = []
  let height = 0
  for (let i = 0; i < count; i++)
    if (keep[i]) {
      kept.push(i)
      if (p[i * 3 + 2] > height) height = p[i * 3 + 2]
    }
  let base = new Float64Array(0)
  const cell = Math.max(gap * 1.5, height / 120)
  if (isolated && flatBase) base = footprint(p, keep, count, { cell, height })
  const m = base.length / 2
  const total = kept.length + m
  const out = { count: total, pos: new Float64Array(total * 3), nrm: new Float32Array(total * 3), col: col ? new Uint8Array(total * 3) : null }
  kept.forEach((i, k) => {
    out.pos.set(p.subarray(i * 3, i * 3 + 3), k * 3)
    out.nrm.set(turn(R, [nrm[i * 3], nrm[i * 3 + 1], nrm[i * 3 + 2]]), k * 3)
    if (col) for (let a = 0; a < 3; a++) out.col[k * 3 + a] = col[i * 3 + a]
  })
  // The underside: points just below the table, facing down, in the object's own low colour.
  if (m) {
    const low = col ? [0, 1, 2].map((a) => median(kept.filter((i) => p[i * 3 + 2] < height * 0.15).map((i) => col[i * 3 + a]))) : null
    for (let j = 0; j < m; j++) {
      const k = kept.length + j
      out.pos.set([base[j * 2], base[j * 2 + 1], -cell * 1.5], k * 3)
      out.nrm.set([0, 0, -1], k * 3)
      if (low) out.col.set(low, k * 3)
    }
  }
  return {
    points: out,
    frame: { R, center },
    gap,
    height,
    report: { table: !!table, tableShare: table?.share ?? 0, isolated, kept: kept.length, base: m > 0 },
  }
}

const topOf = (p, keep) => {
  let top = 0
  for (let i = 0; i < keep.length; i++) if (keep[i] && p[i * 3 + 2] > top) top = p[i * 3 + 2]
  return top
}

/** The surface, cut flat at the table and closed. → mesh, upright */
export function closeObject({ mesh, base }) {
  let out = weld({ pos: Float64Array.from(mesh.pos), idx: Uint32Array.from(mesh.idx), col: mesh.col ? toBytes(mesh.col) : null })
  if (base) out = cutPlane(out, [0, 0, 1], 0).mesh
  return dropCrumbs(out)
}

export function toBytes(col) {
  if (col instanceof Uint8Array || col instanceof Uint8ClampedArray) return Uint8Array.from(col)
  let top = 0
  for (let i = 0; i < col.length; i++) if (col[i] > top) top = col[i]
  const k = top <= 1.001 ? 255 : 1
  return Uint8Array.from(col, (v) => Math.max(0, Math.min(255, Math.round(v * k))))
}

/** Back to the photos' frame, for the photo texture. */
export const toPhotoFrame = (pos, frame) => {
  const Rt = transpose(frame.R)
  return place(pos, { R: Rt, center: [0, 0, 0], shift: frame.center })
}
export const toUpright = (pos, frame) => place(pos, { R: frame.R, center: frame.center })
export { IDENTITY }
