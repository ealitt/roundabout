// One volume that depth pictures are merged into. The work is in wasm/kernels/src/fuse.rs.
import { withMemory } from '../engine/kernels/kernels.js'

/** The box to fill: a cube around what the cameras look at, `cells` along each side. */
export function boxFor(focus, cells) {
  const half = focus.radius * 1.15
  const cell = (2 * half) / cells
  return { n: [cells, cells, cells], cell, origin: focus.center.map((v) => v - half + cell / 2) }
}

export class Volume {
  /** `X`: the loaded kernels. `farthest`: ignore depth beyond this many meters. */
  constructor(X, { n, cell, origin, farthest = 5 }) {
    this.X = X
    this.box = { n, cell, origin }
    this.farthest = farthest
    // Wide enough for the sensor's noise of about a centimeter.
    this.band = Math.max(cell * 3, 0.015)
    this.cells = n[0] * n[1] * n[2]
    this.views = 0
    const bytes = this.cells * 8
    this.bytes = bytes
    this.at = X.alloc(bytes)
    if (!this.at) throw new Error('Not enough memory for the volume')
    new Uint8Array(X.memory.buffer, this.at, bytes).fill(0)
  }

  parts() {
    return [this.at, this.at + this.cells * 2, this.at + this.cells * 4]
  }

  head(take, { K, R, t }) {
    const p = take(100)
    new Float32Array(this.X.memory.buffer, p, 25).set([...this.box.n, this.box.cell, ...this.box.origin, this.band, ...K, ...R.flat(), ...t, this.farthest])
    return p
  }

  /** frame { depth (mm), conf, R, t, K }, color { data (RGBA), width, height } or null */
  add(frame, width, height, color = null) {
    const { X } = this
    withMemory(X, (take) => {
      const depth = take(width * height * 2)
      const conf = frame.conf ? take(width * height) : 0
      const rgba = color ? take(color.data.length) : 0
      const scratch = take(width * height * 4)
      const view = this.head(take, frame)
      const m = X.memory.buffer
      new Uint16Array(m, depth, width * height).set(frame.depth)
      if (conf) new Uint8Array(m, conf, width * height).set(frame.conf)
      if (rgba) new Uint8Array(m, rgba, color.data.length).set(color.data)
      X.fuse_add(...this.parts(), view, depth, conf, width, height, rgba, color?.width ?? 0, color?.height ?? 0, scratch)
    })
    this.views++
  }

  /** The surface so far as points with directions and colors. `least`: how sure, 256 = one sure look at 1 m. */
  points({ least = 128, most = 1_500_000 } = {}) {
    const { X } = this
    const none = { K: [1, 1, 0, 0], R: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], t: [0, 0, 0] }
    const cap = withMemory(X, (take) => Math.min(most, X.fuse_points(...this.parts(), this.head(take, none), least, 0, 0, 0, 0)))
    return withMemory(X, (take) => {
      const [pos, nrm, col] = [take(cap * 12 + 4), take(cap * 12 + 4), take(cap * 3 + 4)]
      X.fuse_points(...this.parts(), this.head(take, none), least, pos, nrm, col, cap)
      const m = X.memory.buffer
      return { count: cap, pos: new Float32Array(m, pos, cap * 3).slice(), nrm: new Float32Array(m, nrm, cap * 3).slice(), col: new Uint8Array(m, col, cap * 3).slice() }
    })
  }

  free() {
    if (this.at) this.X.dealloc(this.at, this.bytes)
    this.at = 0
  }
}
