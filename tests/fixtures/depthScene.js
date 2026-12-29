// A made-up scene with known depth: a textured ball on a textured table, seen from a ring
// of cameras. Everything in the reference camera's frame.
const hash = (x, y, z) => {
  const s = Math.sin(x * 127.1 + y * 311.7 + z * 74.7) * 43758.5453
  return s - Math.floor(s)
}
const smooth = (t) => t * t * (3 - 2 * t)
function noise(x, y, z) {
  const [i, j, k] = [Math.floor(x), Math.floor(y), Math.floor(z)]
  const [u, v, w] = [smooth(x - i), smooth(y - j), smooth(z - k)]
  let n = 0
  for (let a = 0; a < 8; a++) {
    const [p, q, r] = [a & 1, (a >> 1) & 1, a >> 2]
    n += hash(i + p, j + q, k + r) * (p ? u : 1 - u) * (q ? v : 1 - v) * (r ? w : 1 - w)
  }
  return n
}
const paint = (p) => 30 + 190 * (0.55 * noise(p[0] * 9, p[1] * 9, p[2] * 9) + 0.45 * noise(p[0] * 27, p[1] * 27, p[2] * 27))

const BALL = { c: [0, 0, 5], r: 1 }
const TABLE = { n: [0, -0.9, -0.4359], d: -3.0 } // n·X = d, facing the camera

function hit(o, dir) {
  let best = Infinity
  const oc = o.map((v, a) => v - BALL.c[a])
  const b = oc.reduce((s, v, a) => s + v * dir[a], 0)
  const aa = dir.reduce((s, v) => s + v * v, 0)
  const disc = b * b - aa * (oc.reduce((s, v) => s + v * v, 0) - BALL.r ** 2)
  if (disc > 0) best = (-b - Math.sqrt(disc)) / aa
  const nd = TABLE.n.reduce((s, v, a) => s + v * dir[a], 0)
  const t = (TABLE.d - TABLE.n.reduce((s, v, a) => s + v * o[a], 0)) / nd
  if (t > 0 && t < best && t < 12) best = t
  return best
}

function render(w, h, K, R, t) {
  const gray = new Uint8Array(w * h)
  const depth = new Float32Array(w * h)
  const o = [0, 1, 2].map((a) => -(R[0][a] * t[0] + R[1][a] * t[1] + R[2][a] * t[2]))
  for (let v = 0; v < h; v++) {
    for (let u = 0; u < w; u++) {
      const c = [(u - K.cx) / K.fx, (v - K.cy) / K.fy, 1]
      const dir = [0, 1, 2].map((a) => R[0][a] * c[0] + R[1][a] * c[1] + R[2][a] * c[2])
      const s = hit(o, dir)
      if (!Number.isFinite(s)) continue
      depth[v * w + u] = s
      gray[v * w + u] = paint(o.map((x, a) => x + s * dir[a]))
    }
  }
  return { gray, depth }
}

export function depthScene({ width: w = 200, height: h = 150, views = 4 } = {}) {
  const K = { fx: w * 1.1, fy: w * 1.1, cx: w / 2, cy: h / 2 }
  const I = [[1, 0, 0], [0, 1, 0], [0, 0, 1]]
  const ref = render(w, h, K, I, [0, 0, 0])
  const sources = Array.from({ length: views }, (_, i) => {
    // Turned about the ball by a few degrees, up and down, left and right.
    const a = ((i & 1 ? 1 : -1) * (6 + 3 * i) * Math.PI) / 180
    const [c, s] = [Math.cos(a), Math.sin(a)]
    const R = i < views / 2 ? [[c, 0, s], [0, 1, 0], [-s, 0, c]] : [[1, 0, 0], [0, c, -s], [0, s, c]]
    const t = BALL.c.map((v, r) => v - (R[r][0] * BALL.c[0] + R[r][1] * BALL.c[1] + R[r][2] * BALL.c[2]))
    return { gray: render(w, h, K, R, t).gray, w, h, K, R, t, mask: null }
  })
  const opts = { depthMin: 3, depthMax: 9, window: 3, iterations: 3, bestK: 2, seed: 7, perturbStart: 1, sigmaSpatial: 3, sigmaColor: 25 }
  return { gray: ref.gray, w, h, K, sources, opts, truth: ref.depth }
}
