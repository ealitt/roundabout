// What the photos say about empty space. A surface fitted through points alone has nothing
// to go by where no photo found points: it swells into a balloon or leaves a hole. But every
// photo also shows where the object is NOT: in front of whatever it saw, and outside the
// object's outline. What is left over is the object, give or take, and its outside gives
// points for the missing parts. The idea is old and well tried (silhouette and stereo
// fusion: Esteban and Schmitt 2004; Shan et al., "Occluding contours", CVPR 2014).

const turn = (R, x, y, z, r) => R[r][0] * x + R[r][1] * y + R[r][2] * z

/**
 * A camera in the numbers this file needs, in units of its own picture (0..1 across and
 * down), so masks and depth pictures of any size fit. `frame` moves it: upright = R(p − center).
 */
export function viewOf(cam, frame) {
  const { R, center } = frame
  // x_cam = Rc p + t and p = Rᵀ q + center  →  x_cam = (Rc Rᵀ) q + (Rc center + t)
  const M = cam.R.map((row) => R.map((r) => row[0] * r[0] + row[1] * r[1] + row[2] * r[2]))
  const t = [0, 1, 2].map((i) => turn(cam.R, ...center, i) + cam.t[i])
  const { fx, fy, cx, cy, width, height, k1 = 0, k2 = 0, k3 = 0 } = cam.lens
  return { m: Float64Array.from([...M.flat(), ...t]), fx: fx / width, fy: fy / height, cx: cx / width, cy: cy / height, k1, k2, k3, aspect: width / height }
}

/** Where q lands in the picture: out = [u, v, depth], u and v in 0..1. false when behind it. */
export function look(view, x, y, z, out) {
  const { m } = view
  const d = m[6] * x + m[7] * y + m[8] * z + m[11]
  if (!(d > 1e-9)) return false
  const a = (m[0] * x + m[1] * y + m[2] * z + m[9]) / d
  const b = (m[3] * x + m[4] * y + m[5] * z + m[10]) / d
  const r2 = a * a + b * b
  // Past the edge of the picture a lens formula can fold back in, so it stops growing there.
  const k = r2 < 1.5 ? 1 + r2 * (view.k1 + r2 * (view.k2 + r2 * view.k3)) : 1
  out[0] = view.fx * a * k + view.cx
  out[1] = view.fy * b * k + view.cy
  out[2] = d
  return true
}

/** The nearest thing each view saw, drawn from the points: a small depth picture per view. */
export function depthPictures({ pos, nrm, count, views, size = 160 }) {
  const out = []
  const p = [0, 0, 0]
  // Every photo has the whole cloud to draw from; a few hundred thousand points are plenty.
  const step = Math.max(1, Math.floor(count / 400_000))
  for (const view of views) {
    const w = view.aspect >= 1 ? size : Math.max(8, Math.round(size * view.aspect))
    const h = view.aspect >= 1 ? Math.max(8, Math.round(size / view.aspect)) : size
    const depth = new Float32Array(w * h)
    const { m } = view
    // The camera's own position, for telling front from back.
    const eye = [0, 1, 2].map((a) => -(m[a] * m[9] + m[3 + a] * m[10] + m[6 + a] * m[11]))
    for (let i = 0; i < count; i += step) {
      const x = pos[i * 3]
      const y = pos[i * 3 + 1]
      const z = pos[i * 3 + 2]
      if (nrm && nrm[i * 3] * (eye[0] - x) + nrm[i * 3 + 1] * (eye[1] - y) + nrm[i * 3 + 2] * (eye[2] - z) < 0) continue
      if (!look(view, x, y, z, p)) continue
      const u = Math.floor(p[0] * w)
      const v = Math.floor(p[1] * h)
      if (u < 0 || v < 0 || u >= w || v >= h) continue
      const k = v * w + u
      if (!depth[k] || p[2] < depth[k]) depth[k] = p[2]
    }
    // For each pixel the nearest and farthest of its surroundings, and how many were seen:
    // space is called empty only where all of them agree.
    const near = new Float32Array(w * h)
    for (let v = 1; v < h - 1; v++)
      for (let u = 1; u < w - 1; u++) {
        let lo = Infinity
        let n = 0
        for (let dv = -1; dv <= 1; dv++)
          for (let du = -1; du <= 1; du++) {
            const d = depth[(v + dv) * w + u + du]
            if (d > 0) {
              n++
              if (d < lo) lo = d
            }
          }
        if (n >= 4) near[v * w + u] = lo
      }
    out.push({ w, h, near })
  }
  return out
}

/**
 * Which part of a box can hold the object. `views` (from viewOf), `pictures` (from
 * depthPictures), `masks`: per view { w, h, data } with 1 on the object, or null.
 * → { size, n: [nx, ny, nz], lo, solid } ; solid[k] = 1 where nothing says it is empty.
 */
export function carve({ lo, hi, cells = 112, views, pictures, masks = [], agree = 2 }) {
  const size = Math.max(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]) / cells
  const n = [0, 1, 2].map((a) => Math.max(3, Math.ceil((hi[a] - lo[a]) / size) + 2))
  const from = lo.map((v) => v - size)
  const [nx, ny, nz] = n
  const solid = new Uint8Array(nx * ny * nz).fill(1)
  const free = new Uint8Array(solid.length)
  const outside = new Uint8Array(solid.length)
  const inside = new Uint8Array(solid.length)
  const p = [0, 0, 0]
  views.forEach((view, c) => {
    const pic = pictures?.[c]
    const mask = masks[c]
    if (!pic && !mask) return
    for (let k = 0, i = 0; k < nz; k++)
      for (let j = 0; j < ny; j++)
        for (let x = 0; x < nx; x++, i++) {
          if (!solid[i] || !look(view, from[0] + (x + 0.5) * size, from[1] + (j + 0.5) * size, from[2] + (k + 0.5) * size, p)) continue
          const [u, v, d] = p
          if (u < 0 || v < 0 || u >= 1 || v >= 1) continue
          if (mask) {
            if (mask.data[Math.floor(v * mask.h) * mask.w + Math.floor(u * mask.w)]) inside[i]++
            else outside[i]++
          }
          if (pic) {
            const near = pic.near[Math.floor(v * pic.h) * pic.w + Math.floor(u * pic.w)]
            if (near > 0 && d < near * 0.985 - size * 1.5 && ++free[i] >= agree) solid[i] = 0
          }
        }
  })
  // One outline can be wrong, so a few must agree.
  // A place that few of them show at all is not the object either: nobody can tell.
  const enough = Math.max(1, masks.filter(Boolean).length * SHOWN)
  for (let i = 0; i < solid.length; i++) if (outside[i] > Math.max(1, (inside[i] + outside[i]) * OUTSIDE) || (masks.length && inside[i] < enough)) solid[i] = 0
  return { size, n, lo: from, solid, inside, outlines: masks.filter(Boolean).length }
}

// A point is off the object when more than this share of the outlines leave it out.
const OUTSIDE = 0.15
const SHOWN = 0.3
// Cells with less than this share of the usual number of points don't count as measured.
const STRAY = 0.25
// How far, in cells, a gap has to reach from the measured points before it is filled.
const GAP = 8

/**
 * 1 for each point that lies inside the outlines, by the same vote. With `pictures`, a point
 * also has to be one that an outlined photo sees, not something hidden behind it.
 */
export function insideMasks({ pos, count, views, masks, pictures = null }) {
  const out = new Uint8Array(count).fill(1)
  const p = [0, 0, 0]
  const pairs = views.map((view, c) => ({ view, mask: masks[c], pic: pictures?.[c] })).filter((x) => x.mask)
  if (!pairs.length) return out
  for (let i = 0; i < count; i++) {
    let yes = 0
    let no = 0
    let shown = !pictures
    for (const { view, mask, pic } of pairs) {
      if (!look(view, pos[i * 3], pos[i * 3 + 1], pos[i * 3 + 2], p) || p[0] < 0 || p[1] < 0 || p[0] >= 1 || p[1] >= 1) continue
      if (mask.data[Math.floor(p[1] * mask.h) * mask.w + Math.floor(p[0] * mask.w)]) yes++
      else no++
      if (pic && !shown) {
        const near = pic.near[Math.floor(p[1] * pic.h) * pic.w + Math.floor(p[0] * pic.w)]
        shown = near > 0 && p[2] < near * 1.05
      }
    }
    if (!shown || no > Math.max(pairs.length > 3 ? 1 : 0, (yes + no) * OUTSIDE)) out[i] = 0
  }
  return out
}

const DIRS = (() => {
  const list = []
  for (let i = 0; i < 128; i++) {
    const z = 1 - (2 * i + 1) / 128
    const r = Math.sqrt(1 - z * z)
    const a = i * Math.PI * (3 - Math.sqrt(5))
    list.push([r * Math.cos(a), r * Math.sin(a), z])
  }
  return list
})()

/**
 * Empties every cell outside the shape that points would have if they were shrink-wrapped.
 * Past it only a place that most outlines agree on stays, like a top without a single point.
 */
export function wrap(grid, pos, count) {
  const far = DIRS.map((d) => {
    let top = -Infinity
    for (let i = 0; i < count; i++) top = Math.max(top, d[0] * pos[i * 3] + d[1] * pos[i * 3 + 1] + d[2] * pos[i * 3 + 2])
    return top
  })
  const { n, lo, size, solid, inside, outlines } = grid
  const sure = outlines ? outlines * 0.7 : Infinity
  for (let k = 0, i = 0; k < n[2]; k++)
    for (let j = 0; j < n[1]; j++)
      for (let x = 0; x < n[0]; x++, i++) {
        if (!solid[i] || inside[i] >= sure) continue
        const q = [lo[0] + (x + 0.5) * size, lo[1] + (j + 0.5) * size, lo[2] + (k + 0.5) * size]
        for (let d = 0; d < DIRS.length; d++)
          if (DIRS[d][0] * q[0] + DIRS[d][1] * q[1] + DIRS[d][2] * q[2] > far[d]) {
            solid[i] = 0
            break
          }
      }
  return grid
}

/**
 * Points for the parts no photo measured: the outside of the solid cells, away from the
 * points there are. `reach`: how far from a point still counts as measured, in cells.
 * `floor`: nothing below this height, where the flat underside takes over.
 * → { count, pos, nrm, weak }: weak[i] = 1 for given points too thin on the ground to trust
 */
export function fillFromCarve(grid, { pos, count, reach = 3, floor = -Infinity }) {
  const { n, lo, size } = grid
  const [nx, ny, nz] = n
  const at = (x, y, z) => (z * ny + y) * nx + x
  const cellOf = (i) => [0, 1, 2].map((a) => Math.floor((pos[i * 3 + a] - lo[a]) / size))
  // Only what hangs together with the measured points is the object.
  const mark = new Uint8Array(grid.solid.length)
  const queue = []
  for (let i = 0; i < count; i++) {
    const [x, y, z] = cellOf(i)
    if (x < 0 || y < 0 || z < 0 || x >= nx || y >= ny || z >= nz) continue
    const k = at(x, y, z)
    if (mark[k]) continue
    mark[k] = 1
    queue.push(k)
  }
  // A few stray points are no measured surface. Left as one, they would keep the filling out
  // and the model would get pits there.
  let crowd = new Float32Array(mark.length)
  for (let i = 0; i < count; i++) {
    const [x, y, z] = cellOf(i)
    if (x >= 0 && y >= 0 && z >= 0 && x < nx && y < ny && z < nz) crowd[at(x, y, z)]++
  }
  crowd = blur(crowd, n)
  const usual = Float32Array.from(queue, (k) => crowd[k]).sort()[queue.length >> 1]
  const measured = Uint8Array.from(mark, (v, k) => (v && crowd[k] > usual * STRAY ? 1 : 0))
  const solid = grid.solid
  for (let head = 0; head < queue.length; head++) {
    const k = queue[head]
    const x = k % nx
    const y = Math.floor(k / nx) % ny
    const z = Math.floor(k / (nx * ny))
    for (const [a, b, c] of [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]]) {
      const p = x + a
      const q = y + b
      const r = z + c
      if (p < 0 || q < 0 || r < 0 || p >= nx || q >= ny || r >= nz) continue
      const j = at(p, q, r)
      if (mark[j] || !solid[j]) continue
      mark[j] = 1
      queue.push(j)
    }
  }
  // Softened, so the steps of the cells don't show in the directions.
  let soft = Float32Array.from(mark)
  for (let round = 0; round < 3; round++) soft = blur(soft, n)
  let near = measured
  for (let r = 0; r < reach; r++) near = grow(near, n)
  // A small gap closes better by itself: the surface fit is smoother there than the outside
  // of the cells. So only patches with a place far from every measured point are filled.
  let far = near
  for (let r = reach; r < GAP; r++) far = grow(far, n)
  const rim = new Uint8Array(mark.length)
  for (let k = nx * ny; k < mark.length - nx * ny; k++) if (mark[k] && !near[k] && !(mark[k - 1] && mark[k + 1] && mark[k - nx] && mark[k + nx] && mark[k - nx * ny] && mark[k + nx * ny])) rim[k] = 1
  const large = new Uint8Array(mark.length)
  const todo = []
  for (let k = 0; k < rim.length; k++) if (rim[k] && !far[k]) todo.push(k) && (large[k] = 1)
  while (todo.length) {
    const k = todo.pop()
    for (let c = -1; c < 2; c++) for (let b = -1; b < 2; b++) for (let a = -1; a < 2; a++) {
      const j = k + a + b * nx + c * nx * ny
      if (rim[j] && !large[j]) {
        large[j] = 1
        todo.push(j)
      }
    }
  }
  const outPos = []
  const outNrm = []
  let filled = new Uint8Array(mark.length)
  for (let z = 1; z < nz - 1; z++)
    for (let y = 1; y < ny - 1; y++)
      for (let x = 1; x < nx - 1; x++) {
        const k = at(x, y, z)
        if (!large[k] || lo[2] + (z + 0.5) * size < floor) continue
        const g = [soft[k - 1] - soft[k + 1], soft[k - nx] - soft[k + nx], soft[k - nx * ny] - soft[k + nx * ny]]
        const l = Math.hypot(...g)
        if (l < 1e-6) continue
        // From the middle of the cell to where the soft shape crosses one half.
        filled[k] = 1
        const push = Math.max(-1, Math.min(1, ((soft[k] - 0.5) * 2) / l))
        ;[x, y, z].forEach((v, a) => {
          outPos.push(lo[a] + (v + 0.5 + (g[a] / l) * push) * size)
          outNrm.push(g[a] / l)
        })
      }
  // Points in those thin places are more noise than shape once the filling is there.
  for (let r = 0; r < reach; r++) filled = grow(filled, n)
  const weak = new Uint8Array(count)
  for (let i = 0; i < count; i++) {
    const [x, y, z] = cellOf(i)
    if (x >= 0 && y >= 0 && z >= 0 && x < nx && y < ny && z < nz && !measured[at(x, y, z)] && filled[at(x, y, z)]) weak[i] = 1
  }
  return { weak, count: outPos.length / 3, pos: Float64Array.from(outPos), nrm: Float32Array.from(outNrm), solid: mark, soft }
}

function blur(f, [nx, ny, nz]) {
  for (const step of [1, nx, nx * ny]) {
    const g = new Float32Array(f.length)
    for (let k = 0; k < f.length; k++) g[k] = ((f[k - step] ?? 0) + 2 * f[k] + (f[k + step] ?? 0)) / 4
    f = g
  }
  return f
}

function grow(f, [nx, ny]) {
  const g = Uint8Array.from(f)
  for (let k = 0; k < f.length; k++) if (f[k]) for (const s of [1, nx, nx * ny]) {
    if (k + s < f.length) g[k + s] = 1
    if (k >= s) g[k - s] = 1
  }
  return g
}
