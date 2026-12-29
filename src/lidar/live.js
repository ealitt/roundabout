// Live scanning. Safari gives web pages no LiDAR, so the depth comes from outside the page:
// the small companion iPhone app in ios/ shows this same page and hands it one frame after
// another through window.roundaboutLidar. Merging, drawing and saving happen here.
import { reactive } from 'vue'
import { cvPose } from './pose.js'
import { scaled } from './recording.js'
import { lidar, smallPicture, stopLidar } from './fuse.js'

const CELLS = 128
const MOST_KEPT = 200
const REDRAW_MS = 400
export const SIZES = [
  { id: 'small', label: 'Small', meters: 0.4, about: 'up to 30 cm' },
  { id: 'medium', label: 'Medium', meters: 1, about: 'up to 80 cm' },
  { id: 'large', label: 'Large', meters: 2.2, about: 'furniture' },
]

export const live = reactive({
  ready: false, // a phone app with LiDAR is around this page
  state: 'off', // off · aim · scan
  size: 'medium',
  sides: Array(24).fill(false), // directions the object was seen from
  frames: 0,
  hint: '',
})

let phone = null // tells the phone app to begin or stop sending
let see = null // called with { frame, points, box } for drawing
let box = null
let points = null
let kept = []
let last = null
let drawnAt = 0
let busy = false

/** Bytes from the phone app come as base64, the one form its bridge can pass on. */
const bytes = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0))

/** One frame as the phone app sends it (see ios/README.md) → the form the rest uses. */
export function readFrame(m) {
  const pose = cvPose(m.pose)
  const raw = bytes(m.depth)
  return {
    id: String(m.id),
    ...pose,
    depth: new Uint16Array(raw.buffer, 0, m.width * m.height),
    conf: m.confidence ? bytes(m.confidence) : null,
    width: m.width,
    height: m.height,
    K: scaled(m.lens, m.photoSize, [m.width, m.height]),
    lens: m.lens,
    at: m.photoSize,
    photo: new Blob([bytes(m.photo)], { type: 'image/jpeg' }),
    steady: m.tracking !== 'limited',
  }
}

/** Where the middle of the picture meets something, in the room. */
export function aimAt({ depth, width, height, K, R, t }) {
  const near = []
  for (let y = -6; y <= 6; y++) for (let x = -6; x <= 6; x++) {
    const d = depth[((height >> 1) + y) * width + (width >> 1) + x]
    if (d > 0) near.push(d / 1000)
  }
  if (near.length < 40) return null
  const z = near.sort((a, b) => a - b)[near.length >> 1]
  const c = [((width / 2 - K[2]) / K[0]) * z, ((height / 2 - K[3]) / K[1]) * z, z].map((v, i) => v - t[i])
  return [0, 1, 2].map((i) => R[0][i] * c[0] + R[1][i] * c[1] + R[2][i] * c[2])
}

const eyeOf = ({ R, t }) => [0, 1, 2].map((i) => -(R[0][i] * t[0] + R[1][i] * t[1] + R[2][i] * t[2]))
const boxAt = (center, meters) => ({ center, half: meters / 2 })

/** Whether the phone moved enough since the last picture for a new one to add something. */
export function isNewView(a, b, size) {
  if (!a) return true
  const [p, q] = [eyeOf(a), eyeOf(b)]
  const turn = a.R[2][0] * b.R[2][0] + a.R[2][1] * b.R[2][1] + a.R[2][2] * b.R[2][2]
  return Math.hypot(...p.map((v, i) => v - q[i])) > size * 0.06 || turn < Math.cos((5 * Math.PI) / 180)
}

async function onFrame(message) {
  if (live.state === 'off' || busy) return
  busy = true
  try {
    const frame = readFrame(message)
    const meters = SIZES.find((s) => s.id === live.size).meters
    if (live.state === 'aim') {
      const at = aimAt(frame)
      box = at && boxAt(at, meters)
      live.hint = box ? 'Point at the middle of the object, then start.' : 'Move until the object is in the middle of the picture.'
      see?.({ frame, points: null, box })
      return
    }
    const fresh = frame.steady && isNewView(last, frame, meters)
    if (fresh) {
      last = frame
      const color = await smallPicture(frame.photo)
      await lidar('add', { frames: [{ depth: frame.depth.slice(), conf: frame.conf?.slice() ?? null, R: frame.R, t: frame.t, K: frame.K, color }], width: frame.width, height: frame.height }, [color.data.buffer])
      kept.push(frame)
      // Full: keep every second one, so the whole walk stays covered.
      if (kept.length > MOST_KEPT) kept = kept.filter((_, i) => i % 2 === 0)
      live.frames++
      const eye = eyeOf(frame)
      const side = Math.atan2(eye[2] - box.center[2], eye[0] - box.center[0]) / (2 * Math.PI) + 1
      live.sides[Math.floor(side * live.sides.length) % live.sides.length] = true
      if (performance.now() - drawnAt > REDRAW_MS) {
        points = await lidar('points', { most: 60_000 })
        drawnAt = performance.now()
      }
    }
    live.hint = !frame.steady ? 'Slow down a little.' : live.sides.every(Boolean) ? 'All sides seen. Finish, or go around once more from above.' : 'Walk slowly around the object.'
    see?.({ frame, points, box })
  } finally {
    busy = false
  }
}

/** Show the camera picture and wait for start(). `draw` gets every frame. */
export function aim(draw) {
  see = draw
  clear()
  live.state = 'aim'
  phone?.('start')
}
function clear() {
  kept = []
  last = points = box = null
  drawnAt = 0
  live.frames = 0
  live.sides.fill(false)
  live.hint = 'Starting the camera.'
}

export async function start() {
  if (live.state !== 'aim' || !box) return false
  const cell = (box.half * 2) / CELLS
  const frozen = box
  await lidar('start', { n: [CELLS, CELLS, CELLS], cell, origin: frozen.center.map((v) => v - frozen.half + cell / 2), farthest: 5 })
  box = frozen
  live.state = 'scan'
  return true
}

export function stop() {
  live.state = 'off'
  see = null
  phone?.('stop')
  stopLidar()
}

/** End the scan. → what readRecording() gives, for addLidarScan(), or null with too little */
export function finish() {
  const frames = kept
  stop()
  if (frames.length < 3) return null
  return {
    app: 'live scan',
    width: frames[0].width,
    height: frames[0].height,
    video: null,
    frames: frames.map(({ id, depth, conf, R, t, K }) => ({ id, depth, conf, R, t, K })),
    photos: frames.map((f) => ({ id: f.id, file: new File([f.photo], `${f.id}.jpg`, { type: 'image/jpeg' }), R: f.R, t: f.t, K: f.lens, at: f.at })),
  }
}

/** Called once at start. The phone app adds its message handler before the page runs. */
export function installLive() {
  const handler = window.webkit?.messageHandlers?.lidar
  if (!handler) return
  phone = (word) => handler.postMessage(word)
  live.ready = true
  // frame() resolves when the page is done with a frame, so the phone never sends too many.
  window.roundaboutLidar = Object.freeze({ frame: onFrame })
}
