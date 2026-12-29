// Opens what a LiDAR scanning app saved, so a phone's depth and positions can be used here.
// Two free iPhone apps write everything down: 3d Scanner App ("All Data") and Stray Scanner.
// Only pictures, depth and positions are read. The place where a scan was made is not.
import { unzipSync } from 'fflate'
import { spread } from '../engine/quality.js'
import { cvPose, fromQuaternion } from './pose.js'
import { readGrayPng } from './png.js'

/** Depth pictures and photos kept from one recording. More of the same view adds nothing. */
export const MOST_FRAMES = 200
export const MOST_PHOTOS = 150

const pathOf = (f) => f.path || f.webkitRelativePath || f.name
const isZip = (f) => /\.zip$/i.test(f.name) || f.type === 'application/zip'
const MIME = { jpg: 'image/jpeg', jpeg: 'image/jpeg', png: 'image/png', mp4: 'video/mp4', mov: 'video/quicktime' }

/** The files inside zip archives beside the ones that aren't, each with its `path`. */
export async function unpack(files) {
  const out = []
  for (const f of files) {
    if (!isZip(f)) {
      out.push(Object.assign(f, { path: pathOf(f) }))
      continue
    }
    const wanted = /\.(json|csv|png|jpe?g|mp4|mov)$/i
    const inside = unzipSync(new Uint8Array(await f.arrayBuffer()), { filter: (e) => wanted.test(e.name) && !/(^|\/)(__MACOSX|\.)/.test(e.name) })
    for (const [path, bytes] of Object.entries(inside)) {
      const name = path.split('/').pop()
      out.push(Object.assign(new File([bytes], name, { type: MIME[name.split('.').pop().toLowerCase()] ?? '' }), { path }))
    }
  }
  return out
}

/** Which app wrote these files, or null. `files` as from unpack(). */
export function recordingKind(files) {
  if (files.some((f) => /(^|\/)odometry\.csv$/i.test(f.path)) && files.some((f) => /(^|\/)camera_matrix\.csv$/i.test(f.path))) return 'stray'
  if (files.some((f) => /(^|\/)depth_\d+\.png$/i.test(f.path)) && files.some((f) => /(^|\/)frame_\d+\.json$/i.test(f.path))) return '3dscanner'
  return null
}

const bytesOf = async (f) => new Uint8Array(await f.arrayBuffer())

/**
 * → { app, width, height, frames, photos }
 *   frames [{ id, depth: Uint16Array (mm), conf: Uint8Array | null, R, t, K }]  K in depth pixels
 *   photos [{ id, file, R, t, K, at }], or with `share` (of the video's length) for `file`
 * World: meters, y up. Camera: x right, y down, z forward; camera = R·world + t.
 */
export async function readRecording(files, { onProgress } = {}) {
  const kind = recordingKind(files)
  if (!kind) return null
  const list = await (kind === 'stray' ? strayFrames(files) : scannerFrames(files))
  const kept = spread(list.frames, MOST_FRAMES)
  const frames = []
  let size = null
  for (const [i, f] of kept.entries()) {
    const depth = readGrayPng(await bytesOf(f.depth))
    const conf = f.conf ? readGrayPng(await bytesOf(f.conf)) : null
    size ??= [depth.width, depth.height]
    if (depth.width !== size[0] || depth.height !== size[1]) continue
    frames.push({
      depth: Uint16Array.from(depth.data),
      conf: conf?.data.length === depth.data.length ? Uint8Array.from(conf.data) : null,
      R: f.R,
      t: f.t,
      K: scaled(f.K, f.at, size),
      id: f.id,
    })
    if (i % 8 === 0) await new Promise((r) => setTimeout(r))
    onProgress?.((i + 1) / kept.length)
  }
  if (frames.length < 3) return null
  // A video has a picture for every depth frame: take the same moments for both.
  const ids = new Set(frames.map((f) => f.id))
  const photos = spread(list.video ? list.photos.filter((p) => ids.has(p.id)) : list.photos, MOST_PHOTOS)
  return { app: list.app, width: size[0], height: size[1], frames, photos, video: list.video ?? null }
}

/** Focal lengths and center for a picture of another size. */
export function scaled([fx, fy, cx, cy], [w, h], [to, tall]) {
  const [sx, sy] = [to / w, tall / h]
  return [fx * sx, fy * sy, (cx + 0.5) * sx - 0.5, (cy + 0.5) * sy - 0.5]
}

async function scannerFrames(files) {
  const by = new Map(files.map((f) => [f.path.split('/').pop().toLowerCase(), f]))
  const frames = []
  const photos = []
  for (const f of files.filter((f) => /(^|\/)frame_\d+\.json$/i.test(f.path)).sort((a, b) => (a.path < b.path ? -1 : 1))) {
    const id = /(\d+)\.json$/i.exec(f.path)[1]
    const j = JSON.parse(await f.text())
    if (j.cameraPoseARFrame?.length !== 16 || j.intrinsics?.length !== 9) continue
    const pose = cvPose(j.cameraPoseARFrame)
    const K = [j.intrinsics[0], j.intrinsics[4], j.intrinsics[2], j.intrinsics[5]]
    // The lens numbers belong to the full photo: its center is about the middle.
    const at = photoSize(K)
    const depth = by.get(`depth_${id}.png`)
    if (depth) frames.push({ id, depth, conf: by.get(`conf_${id}.png`), ...pose, K, at })
    const photo = by.get(`frame_${id}.jpg`)
    if (photo) photos.push({ id, file: photo, ...pose, K, at })
  }
  return { app: '3d Scanner App', frames, photos }
}

// iPhones record these videos at 1920 by 1440, or 1280 by 960 to save space.
const photoSize = ([, , cx]) => [[1920, 1440], [1280, 960], [640, 480], [3840, 2880], [4032, 3024]].reduce((best, s) => (Math.abs(s[0] / 2 - cx) < Math.abs(best[0] / 2 - cx) ? s : best))

async function strayFrames(files) {
  const find = (name) => files.find((f) => new RegExp(`(^|/)${name}$`, 'i').test(f.path))
  const rows = (text) => text.trim().split(/\r?\n/).map((l) => l.split(',').map((v) => v.trim()))
  const M = rows(await find('camera_matrix\\.csv').text()).map((r) => r.map(Number))
  const K = [M[0][0], M[1][1], M[0][2], M[1][2]]
  const at = photoSize(K)
  const [head, ...lines] = rows(await find('odometry\\.csv').text())
  const col = (name) => head.indexOf(name)
  const c = ['frame', 'x', 'y', 'z', 'qx', 'qy', 'qz', 'qw'].map(col)
  const lens = ['fx', 'fy', 'cx', 'cy'].map(col) // newer versions write them per frame
  const inFolder = (folder) => new Map(files.filter((f) => new RegExp(`(^|/)${folder}/\\d+\\.png$`, 'i').test(f.path)).map((f) => [Number(/(\d+)\.png$/i.exec(f.path)[1]), f]))
  const depths = inFolder('depth')
  const confs = inFolder('confidence')
  const video = find('rgb\\.(mp4|mov)') ?? null
  const all = lines
    .filter((l) => l.length >= 8)
    .map((l) => {
      const [frame, x, y, z, qx, qy, qz, qw] = c.map((i) => Number(l[i]))
      // Positions here already have x right, y down, z forward.
      const R = fromQuaternion([qx, qy, qz, qw])
      const own = lens.every((i) => i >= 0) ? lens.map((i) => Number(l[i])) : K
      return { id: String(frame), index: frame, ...invert(R, [x, y, z]), K: own, at }
    })
    .filter((f) => f.t.every(Number.isFinite))
  const last = Math.max(1, ...all.map((f) => f.index))
  return {
    app: 'Stray Scanner',
    frames: all.filter((f) => depths.has(f.index)).map((f) => ({ ...f, depth: depths.get(f.index), conf: confs.get(f.index) })),
    photos: video ? all.map((f) => ({ ...f, share: f.index / (last + 1) })) : [],
    video,
  }
}

// camera → world to world → camera.
const invert = (R, p) => {
  const Rt = R[0].map((_, i) => R.map((r) => r[i]))
  return { R: Rt, t: Rt.map((r) => -(r[0] * p[0] + r[1] * p[1] + r[2] * p[2])) }
}
