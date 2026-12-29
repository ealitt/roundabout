// A ball of 0.2 m on the floor, as a phone's depth sensor would see it from a walk around it.
import { cvPose } from '../../src/lidar/pose.js'

export const BALL = { center: [0.3, 0.2, -0.1], radius: 0.2 }

const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
const unit = (v) => v.map((x) => x / Math.hypot(...v))

/** An ARKit camera → world matrix, row by row, for a phone at `eye` that looks at `at`. */
export function arkitPose(eye, at) {
  const back = unit(eye.map((v, i) => v - at[i]))
  const right = unit(cross([0, 1, 0], back))
  const up = cross(back, right)
  return [0, 1, 2].flatMap((i) => [right[i], up[i], back[i], eye[i]]).concat([0, 0, 0, 1])
}

export function lidarScene({ views = 24, width = 128, height = 96, noise = 0 } = {}) {
  const f = width * 0.75
  const K = [f, f, (width - 1) / 2, (height - 1) / 2]
  let s = 3
  const rnd = () => (s = (s * 48271) % 2147483647) / 2147483647 - 0.5
  const frames = Array.from({ length: views }, (_, n) => {
    const a = (n / views) * 2 * Math.PI
    const matrix = arkitPose([BALL.center[0] + Math.cos(a), 0.7 + 0.2 * (n % 2), BALL.center[2] + Math.sin(a)], BALL.center)
    const { R, t } = cvPose(matrix)
    const eye = [matrix[3], matrix[7], matrix[11]]
    const depth = new Uint16Array(width * height)
    for (let y = 0; y < height; y++) for (let x = 0; x < width; x++) {
      const c = [(x - K[2]) / f, (y - K[3]) / f, 1]
      const d = [0, 1, 2].map((i) => R[0][i] * c[0] + R[1][i] * c[1] + R[2][i] * c[2])
      const o = eye.map((v, i) => v - BALL.center[i])
      const [aa, b, cc] = [d[0] ** 2 + d[1] ** 2 + d[2] ** 2, o[0] * d[0] + o[1] * d[1] + o[2] * d[2], o[0] ** 2 + o[1] ** 2 + o[2] ** 2 - BALL.radius ** 2]
      const q = b * b - aa * cc
      let z = q > 0 ? (-b - Math.sqrt(q)) / aa : Infinity
      if (d[1] < 0) z = Math.min(z, -eye[1] / d[1])
      depth[y * width + x] = z < 6 ? Math.round(z * 1000 + rnd() * noise * 1000) : 0
    }
    return { id: String(n).padStart(5, '0'), matrix, depth, conf: new Uint8Array(width * height).fill(2), R, t, K }
  })
  return { width, height, K, frames }
}
