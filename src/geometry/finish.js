// From the raw cloud to a printable solid: find the table, keep the object, give it a
// flat closed base. Runs in finish.worker.js; pure, so the tests call it directly.
import { basis, findTable, footprint, isolateObject, pointGap, sampleNear } from './table.js'
import { closeHoles, cutPlane, dropCrumbs, inspect, place, thicken, weld } from './solid.js'
import { median, spreadViews } from './cameras.js'
import { carve, depthPictures, fillFromCarve, insideMasks, viewOf, wrap } from './carve.js'
import { promptFor } from '../segment/prompts.js'

const IDENTITY = [[1, 0, 0], [0, 1, 0], [0, 0, 1]]
const transpose = (m) => m[0].map((_, i) => m.map((r) => r[i]))
const turn = (R, v) => R.map((r) => r[0] * v[0] + r[1] * v[1] + r[2] * v[2])

/**
 * Pick the points the surface is built from.
 * cloud { count, pos, nrm, col } in the photos' frame → {
 *   points  { count, pos, nrm, col } upright, the table at z = 0 (or at the lowest point)
 *   frame   { R, center }: upright = R·(p − center)
 *   gap     typical distance between points
 *   report  { table: bool, tableShare, kept, base: bool, cut, filled }
 *   prompts with `ask`: where the object is in some of the photos, for the segmentation
 * }
 * masks  outlines by photo name, { w, h, data }: what lies outside them is not the object
 * seen   with a single photo's outline: only what that photo sees inside it is the object
 * fill   with outlines: add points where no photo measured any
 */
export function prepareObject({ cloud, cameras, focus, removeTable = true, flatBase = true, masks = null, seen = false, fill = true, ask = false }) {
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
  let floor = 0
  const gap = pointGap(near, near.length / 3, reach * 2) / Math.sqrt(stride)
  if (table && removeTable) {
    floor = Math.max(table.noise * 3, gap * 1.2, reach * 0.006)
    // Close to the table, a point that faces straight up is still the table: the noisy rim
    // around the contact line. The object's own sides face outwards there.
    const rim = Math.max(floor * 4, reach * 0.06)
    const facing = (i) => up[0] * nrm[i * 3] + up[1] * nrm[i * 3 + 1] + up[2] * nrm[i * 3 + 2]
    const isRim = (i) => p[i * 3 + 2] < rim && facing(i) > 0.7
    const find = (skip) => isolateObject(p, count, { floor, reach: reach * 0.95, cell: Math.max(gap * 2, reach / 130), skip })
    keep = find(isRim)
    // Something as flat as a coin is all rim: then height alone decides.
    if (!keep || topOf(p, keep) < rim * 1.5) keep = find() ?? keep
    else {
      // Under an overhang the photos mix object and table into thin flaps. They have the
      // table's color, or too few points, and sit low.
      const bad = lowStrays({ p, col, keep, count, floor, reach, height: topOf(p, keep), cell: Math.max(gap * 4, reach / 60) })
      keep = find((i) => isRim(i) || bad[i]) ?? keep
    }
  }
  // Without a table (an object on a stand, or a table no photo shows) the object is still
  // the largest connected thing in the middle. The specks around it must go in any case:
  // a surface through them takes minutes and all the memory there is.
  if (!keep && removeTable) keep = isolateObject(p, count, { floor: -reach, reach: reach * 0.95, cell: Math.max(gap * 2, reach / 130) })
  // Which photos help to tell object from background, and what they saw.
  const useful = cameras.filter((c) => c.lens)
  let views = []
  let pictures = []
  let outlines = []
  if (useful.length > 2 && (masks || ask)) {
    const some = masks ? useful.filter((c) => masks[c.name]) : []
    const spare = useful.filter((c) => !some.includes(c))
    const room = Math.max(0, VIEWS - some.length)
    const chosen = new Set(spreadViews(spare, room))
    const list = [...some, ...(room ? spare.filter((c) => chosen.has(c.uuid)) : [])]
    views = list.map((c) => ({ ...viewOf(c, { R, center }), name: c.name }))
    outlines = list.map((c) => masks?.[c.name] ?? null)
    const n = new Float32Array(count * 3)
    for (let i = 0; i < count; i++) for (let a = 0; a < 3; a++) n[i * 3 + a] = R[a][0] * nrm[i * 3] + R[a][1] * nrm[i * 3 + 1] + R[a][2] * nrm[i * 3 + 2]
    pictures = depthPictures({ pos: p, nrm: n, count, views })
  }
  // Outlines beat every rule of thumb above, if enough of the scene agrees with them.
  let cut = false
  if (masks && outlines.some(Boolean)) {
    const size = Math.max(gap * (seen ? 4 : 2), reach / 130)
    const total = (list) => list?.reduce((sum, v) => sum + v, 0) ?? 0
    const enough = Math.max(300, seen ? 0 : total(keep) * 0.2)
    const under = (list) => {
      const inside = insideMasks({ pos: p, count, views, masks: list, pictures: seen ? pictures : null })
      const within = isolateObject(p, count, { floor: table && removeTable ? floor : -reach * 2, reach: reach * 1.1, cell: size, skip: (i) => !inside[i] })
      return { list, within, sum: total(within) }
    }
    let best = under(outlines)
    // An outline around the wrong thing leaves next to nothing that all of them share. The one
    // whose absence brings the most back is the odd one out. At most a third may go.
    const given = outlines.filter(Boolean).length
    for (let left = Math.floor(given / 3); left > 0 && best.sum <= enough; left--) {
      const tries = best.list.flatMap((m, i) => (m ? [under(best.list.map((x, k) => (k === i ? null : x)))] : []))
      best = tries.reduce((a, b) => (b.sum > a.sum ? b : a))
    }
    if (best.sum > enough) {
      keep = best.within
      outlines = best.list
      cut = true
    }
  }
  const isolated = !!keep
  if (!keep) {
    keep = new Uint8Array(count)
    for (let i = 0; i < count; i++) if (Math.hypot(p[i * 3], p[i * 3 + 1]) < reach * 1.05 && Math.abs(p[i * 3 + 2]) < reach * 2) keep[i] = 1
  }

  let kept = []
  let height = 0
  for (let i = 0; i < count; i++)
    if (keep[i]) {
      kept.push(i)
      if (p[i * 3 + 2] > height) height = p[i * 3 + 2]
    }
  let base = new Float64Array(0)
  const cell = Math.max(gap * 1.5, height / 120)
  if (table && isolated && flatBase) base = footprint(p, keep, count, { cell, height, floor })
  // The parts that no photo measured, from the outlines. Lines of sight alone are too loose
  // for it: on the test hound they doubled the error, where outlines lowered it.
  let extra = { count: 0 }
  if (fill && cut && kept.length > 300) {
    const own = new Float64Array(kept.length * 3)
    const n = new Float32Array(kept.length * 3)
    const lo = [Infinity, Infinity, Infinity]
    const hi = [-Infinity, -Infinity, -Infinity]
    kept.forEach((i, k) => {
      n.set(turn(R, [nrm[i * 3], nrm[i * 3 + 1], nrm[i * 3 + 2]]), k * 3)
      for (let a = 0; a < 3; a++) {
        const v = p[i * 3 + a]
        own[k * 3 + a] = v
        lo[a] = Math.min(lo[a], v)
        hi[a] = Math.max(hi[a], v)
      }
    })
    // Outlines show the object past its last point, but not below the lowest one: what a
    // photo's edge cuts off has no shape to go by.
    const more = 0.2 * Math.max(...hi.map((v, a) => v - lo[a]))
    for (let a = 0; a < 3; a++) {
      hi[a] += more
      if (a < 2) lo[a] -= more
    }
    // Behind a plain part of the object, depth sometimes lands on the background. Read as a
    // line of sight, that would cut the part away, so only the object's own points speak.
    pictures = depthPictures({ pos: own, nrm: n, count: kept.length, views })
    const grid = wrap(carve({ lo, hi, views, pictures, masks: outlines, agree: 3 }), own, kept.length)
    extra = fillFromCarve(grid, { pos: own, count: kept.length, floor: m0(base) ? cell * 3 : -Infinity })
    // Outlines are sure enough to overrule a few stray points.
    if (extra.count) kept = kept.filter((_, k) => !extra.weak[k])
  }
  const m = base.length / 2
  const total = kept.length + m + extra.count
  const out = { count: total, pos: new Float64Array(total * 3), nrm: new Float32Array(total * 3), col: col ? new Uint8Array(total * 3) : null }
  kept.forEach((i, k) => {
    out.pos.set(p.subarray(i * 3, i * 3 + 3), k * 3)
    out.nrm.set(turn(R, [nrm[i * 3], nrm[i * 3 + 1], nrm[i * 3 + 2]]), k * 3)
    if (col) for (let a = 0; a < 3; a++) out.col[k * 3 + a] = col[i * 3 + a]
  })
  // The underside: points just below the table, facing down, in the object's own color.
  if (m) {
    const seen = kept.filter((i) => p[i * 3 + 2] > height * 0.15)
    const low = col ? [0, 1, 2].map((a) => median((seen.length ? seen : kept).map((i) => col[i * 3 + a]))) : null
    for (let j = 0; j < m; j++) {
      const k = kept.length + j
      out.pos.set([base[j * 2], base[j * 2 + 1], -cell * 1.5], k * 3)
      out.nrm.set([0, 0, -1], k * 3)
      if (low) out.col.set(low, k * 3)
    }
  }
  for (let j = 0; j < extra.count; j++) {
    const k = kept.length + m + j
    out.pos.set(extra.pos.subarray(j * 3, j * 3 + 3), k * 3)
    out.nrm.set(extra.nrm.subarray(j * 3, j * 3 + 3), k * 3)
    out.col?.set(NO_COLOR, k * 3)
  }
  const thing = { pos: out.pos, count: kept.length }
  return {
    points: out,
    ...(ask && { prompts: views.map((v, i) => ({ name: v.name, ...promptFor(v, pictures[i], thing) })).filter((q) => q.box) }),
    frame: { R, center },
    gap,
    height,
    report: { table: !!table, tableShare: table?.share ?? 0, isolated, kept: kept.length, base: m > 0, cut, filled: extra.count },
  }
}

const m0 = (base) => base.length > 0
// Photos that vote on where the object is. More of them add time and little else.
const VIEWS = 32

const topOf = (p, keep) => {
  let top = 0
  for (let i = 0; i < keep.length; i++) if (keep[i] && p[i * 3 + 2] > top) top = p[i * 3 + 2]
  return top
}

/**
 * Points in the lowest third that look like the table or hang on by almost nothing.
 * Color decides only as far as the two really differ: an object the color of its table
 * loses nothing here.
 */
export function lowStrays({ p, col, keep, count, floor, reach, height, cell }) {
  const bad = new Uint8Array(count)
  const low = height * 0.33
  const bin = (i) => (col[i * 3] >> 5) * 64 + (col[i * 3 + 1] >> 5) * 8 + (col[i * 3 + 2] >> 5)
  let odds = null
  if (col) {
    const table = new Float64Array(512).fill(0.5)
    const thing = new Float64Array(512).fill(0.5)
    let nt = 256
    let no = 256
    for (let i = 0; i < count; i++) {
      const z = p[i * 3 + 2]
      if (keep[i] && z > low) {
        thing[bin(i)]++
        no++
      } else if (Math.abs(z) < floor && Math.hypot(p[i * 3], p[i * 3 + 1]) < reach) {
        table[bin(i)]++
        nt++
      }
    }
    odds = table.map((v, k) => Math.log(v / nt) - Math.log(thing[k] / no))
  }
  // Judged by small cells, not by single points, so a speckled object keeps its speckles.
  const cells = new Map()
  const keyOf = (i) => (Math.floor(p[i * 3] / cell) + 4096) * 67108864 + (Math.floor(p[i * 3 + 1] / cell) + 4096) * 8192 + Math.floor(p[i * 3 + 2] / cell) + 4096
  for (let i = 0; i < count; i++) {
    if (!keep[i]) continue
    const k = keyOf(i)
    const c = cells.get(k) ?? { n: 0, odds: 0 }
    c.n++
    if (odds) c.odds += odds[bin(i)]
    cells.set(k, c)
  }
  const usual = median([...cells.values()].map((c) => c.n))
  for (let i = 0; i < count; i++) {
    if (!keep[i] || p[i * 3 + 2] > low) continue
    const c = cells.get(keyOf(i))
    if (c.n < usual * 0.12 || c.odds / c.n > 0.7) bad[i] = 1
  }
  return bad
}

/**
 * The surface, cut flat at the table and closed. → mesh, upright; `shell`: large parts were
 * never seen, so it is a wall of even thickness instead of a full body.
 */
export function closeObject({ mesh, base, open = false }) {
  let out = weld({ pos: Float64Array.from(mesh.pos), idx: Uint32Array.from(mesh.idx), col: mesh.col ? toBytes(mesh.col) : null })
  let shell = false
  if (open) {
    // Crumbs first: each one would get its own cap.
    out = dropCrumbs(out)
    const { size } = inspect(out)
    const long = Math.max(...size)
    out = closeHoles(out, long * 0.6, long * 0.07)
    shell = !inspect(out).closed
    if (shell) {
      if (base) out = cutPlane(out, [0, 0, 1], 0, { close: false }).mesh
      return { ...spreadColor(thicken(dropCrumbs(out), long * 0.02)), shell }
    }
  }
  if (base) out = cutPlane(out, [0, 0, 1], 0).mesh
  return { ...spreadColor(dropCrumbs(out)), shell }
}

// WebSfM paints this where it has no point nearby, as on an underside.
const NO_COLOR = [180, 180, 180]

/** Unseen parts take the color of the surface around them instead of a flat gray. */
export function spreadColor(mesh, none = NO_COLOR) {
  const { col, idx } = mesh
  if (!col) return mesh
  const n = col.length / 3
  const known = new Uint8Array(n)
  let left = 0
  for (let i = 0; i < n; i++) {
    if (col[i * 3] === none[0] && col[i * 3 + 1] === none[1] && col[i * 3 + 2] === none[2]) left++
    else known[i] = 1
  }
  if (!left || left === n) return mesh
  const out = Uint8Array.from(col)
  // Only triangles that still touch an unknown vertex, fewer on every round.
  let open = Array.from({ length: idx.length / 3 }, (_, t) => t * 3)
  while (left) {
    const sum = new Map()
    open = open.filter((t) => !known[idx[t]] || !known[idx[t + 1]] || !known[idx[t + 2]])
    for (const t of open) for (let k = 0; k < 3; k++) {
      const v = idx[t + k]
      const w = idx[t + ((k + 1) % 3)]
      for (const [to, from] of [[v, w], [w, v]]) {
        if (known[to] || !known[from]) continue
        const s = sum.get(to) ?? [0, 0, 0, 0]
        for (let a = 0; a < 3; a++) s[a] += out[from * 3 + a]
        s[3]++
        sum.set(to, s)
      }
    }
    if (!sum.size) break
    for (const [v, s] of sum) {
      for (let a = 0; a < 3; a++) out[v * 3 + a] = Math.round(s[a] / s[3])
      known[v] = 1
      left--
    }
  }
  return { ...mesh, col: out }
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
