// One build, start to finish: chosen photos → a clean, closed, colored model.
import { toBytes, toPhotoFrame } from '../geometry/finish.js'
import { geometry, stopGeometry } from '../geometry/finish.client.js'
import { NO_EDITS } from '../geometry/model.js'
import { inspect, place } from '../geometry/solid.js'
import { cancelEngine, engineLog, reconstructPhotos, resetEngine, surfaceFrom, textureFrom } from './pipeline.js'
import { progressMeter, stagesFor } from './stages.js'
import { alignCameras, toPhotos } from '../lidar/pose.js'
import { fuseScan, stopLidar } from '../lidar/fuse.js'
import { ScanError, toScanError } from './errors.js'
import { cutOut, paintOver } from '../segment/cutout.js'
import { stopSegment } from '../segment/segment.js'

let stopped = false
let running = false
export const isBuilding = () => running

export function cancelBuild() {
  if (!running) return
  stopped = true
  cancelEngine()
  stopGeometry()
  stopLidar()
  stopSegment()
}

const FILL_CELLS = 160

/** What the phone's LiDAR adds to a build from photos: the real size, up, and the gaps. */
async function addLidar(raw, lidar, { cancelled, onStep }) {
  const pairs = raw.cameras.map((c) => ({ c, pose: lidar.poses.get(c.name) })).filter((x) => x.pose)
  const fit = alignCameras(pairs.map((x) => x.c), pairs.map((x) => x.pose))
  if (!fit) return { raw, mmPerUnit: null, stats: { lidar: 'no match' } }
  const up = [0, 1, 2].map((a) => fit.R[1][a]) // the phone's up, seen from the photos
  const cameras = raw.cameras.map((c) => ({ ...c, up }))
  const scan = await fuseScan({ ...lidar, cells: FILL_CELLS, cancelled, onFraction: (f) => onStep({ step: 'points', fraction: f }) })
  const base = { ...raw, cameras }
  const mmPerUnit = fit.scale * 1000
  if (!scan) return { raw: base, mmPerUnit, stats: { lidar: 'size' } }
  // The phone's points lie within about 2 cm of the truth. Closer than that they add noise.
  const gap = Math.max(0.025, (2 * scan.focus.radius) / FILL_CELLS) / fit.scale
  const { cloud, added } = await geometry('fillGaps', { cloud: raw.cloud, extra: { count: scan.cloud.count, col: scan.cloud.col, ...toPhotos(fit, scan.cloud.pos, scan.cloud.nrm) }, gap })
  return { raw: { ...base, cloud }, mmPerUnit, stats: { lidar: 'size', lidarFilled: added, lidarError: fit.error } }
}

/**
 * `source({ level, onProgress, cancelled })` → image files, in order; null builds from LiDAR
 * depth alone. `lidar`: { lidar, packed, readPhoto, poses: Map file name → { R, center } }.
 * → { model, pages, stats } ; throws ScanError
 */
export async function buildModel({ source, level, fromVideo, lidar = null, options, onProgress, onLive }) {
  if (running) throw new ScanError('unknown', 'A build is already running')
  running = true
  stopped = false
  const started = performance.now()
  const cancelled = () => stopped
  const guard = () => {
    if (stopped) throw new ScanError('cancelled')
  }
  const { cutout, still = false, ...shape } = options
  const wantsCut = !!source && (!!cutout?.by && cutout.by !== 'off')
  const onStep = progressMeter(onProgress, stagesFor(level, !source, wantsCut || !!still))
  try {
    onStep({ step: 'frames' })
    let raw
    let mmPerUnit = null
    let extra = {}
    let files = []
    let masks = null
    if (source) {
      files = await source({ level, cancelled, onProgress: (f) => onStep({ step: 'frames', fraction: f }) })
      guard()
      if (still) {
        ;({ files, masks } = await paintOver({ hint: wantsCut ? cutout : { by: 'auto' }, files, cancelled, onFraction: (f) => onStep({ step: 'frames', fraction: f }) }))
        guard()
      }
      raw = await reconstructPhotos({ files, level, fromVideo, onStep, onLive })
      raw.cloud.col &&= toBytes(raw.cloud.col)
      guard()
      if (lidar) ({ raw, mmPerUnit, stats: extra } = await addLidar(raw, lidar, { cancelled, onStep }))
    } else {
      raw = await fuseScan({ ...lidar, cells: level.cells, cancelled, onFraction: (f) => onStep({ step: 'depth', fraction: f }) })
      guard()
      if (!raw?.cloud.count) throw new ScanError('no-depth')
      mmPerUnit = 1000
      extra = { lidar: 'only' }
      onLive?.({ eyes: raw.cameras.flatMap((c) => c.center), up: [0, 1, 0], pos: raw.cloud.pos.slice(), col: raw.cloud.col.slice(), placed: raw.cameras.length })
    }
    guard()
    if (!raw.focus) throw new ScanError('no-cameras')

    onStep(wantsCut && !masks ? { step: 'cut' } : { step: 'clean', fraction: 0.2 })
    const prepare = (more) => {
      const cloud = { count: raw.cloud.count, pos: raw.cloud.pos.slice(), nrm: raw.cloud.nrm.slice(), col: raw.cloud.col?.slice() ?? null }
      return geometry('prepareObject', { cloud, cameras: raw.cameras, focus: raw.focus, ...shape, fill: !!source && level.fill !== false, ...more }, [cloud.pos.buffer, cloud.nrm.buffer])
    }
    let ready = await prepare({ masks, ask: wantsCut && !masks })
    guard()
    if (wantsCut && !masks) {
      try {
        masks = await cutOut({
          hint: cutout,
          files: new Map(files.map((f) => [f.name, f])),
          names: raw.cameras.map((c) => c.name),
          first: ready,
          look: (some, seen) => prepare({ masks: some, seen, ask: true }),
          onFraction: (f, note) => onStep({ step: 'cut', fraction: f, note }),
          cancelled,
        })
        guard()
        const cut = await prepare({ masks })
        // Outlines that contradict the points are worse than none.
        if (cut.report.cut) ready = cut
        else if (cutout.by !== 'auto') throw new ScanError('no-pick')
        extra = { ...extra, cutout: cut.report.cut ? Object.keys(masks).length : 0 }
      } catch (err) {
        // Nobody asked for this outline by name, so the build goes on without it.
        if (stopped || cutout.by !== 'auto') throw err
        extra = { ...extra, cutout: 0, cutoutWhy: [err?.code, err?.detail ?? err?.message].filter(Boolean).join(': ') }
      } finally {
        stopSegment()
      }
    }
    guard()
    if (ready.points.count < 300) throw new ScanError('no-object')
    const surface = await surfaceFrom({ points: ready.points, level, near: !source, closed: ready.report.cut, cancelled, onStep })
    guard()
    const solid = await geometry('closeObject', { mesh: { pos: surface.pos, idx: surface.idx, col: surface.col }, base: ready.report.base, open: surface.open })
    guard()
    if (!solid.idx.length) throw new ScanError('no-surface')

    let textured = null
    let pages = []
    if (level.texture && source) {
      const back = { ...solid, pos: toPhotoFrame(solid.pos, ready.frame) }
      const t = await textureFrom({ mesh: back, card: level.texture, memoryGb: level.memoryGb, onStep }).catch((err) => {
        // A model without its photo color is still a model.
        if (toScanError(err).code === 'cancelled') throw err
        return null
      })
      guard()
      if (t) {
        textured = {
          pos: Float32Array.from(place(t.pos, { R: ready.frame.R, center: ready.frame.center })),
          idx: Uint32Array.from(t.idx),
          uv: Float32Array.from(t.uv),
          groups: t.groups,
        }
        pages = t.pages
      }
    }
    const check = inspect(solid)
    const seconds = Math.round((performance.now() - started) / 1000)
    return {
      model: {
        quality: level.id,
        createdAt: Date.now(),
        solid: { pos: Float32Array.from(solid.pos), idx: solid.idx, col: solid.col ?? null },
        textured,
        check,
        cameras: raw.cameras.map((c) => ({
          name: c.name,
          center: [...place(Float64Array.from(c.center), { R: ready.frame.R, center: ready.frame.center })],
          dir: ready.frame.R.map((r) => r[0] * c.dir[0] + r[1] * c.dir[1] + r[2] * c.dir[2]),
        })),
        edits: { ...NO_EDITS(), mmPerUnit },
      },
      pages,
      stats: { ...raw.stats, ...extra, ...ready.report, shell: solid.shell, guessed: surface.guessed, eased: raw.stats.eased ?? surface.eased ?? null, openRims: surface.open, seconds, triangles: check.triangles, closed: check.closed, openEdges: check.openEdges },
    }
  } catch (err) {
    const e = stopped ? new ScanError('cancelled') : toScanError(err)
    if (e.code !== 'cancelled') console.error('[build]', e.code, e.detail || err, engineLog().filter((l) => /^(error|warn)/.test(l)).slice(-8))
    throw e
  } finally {
    running = false
    await resetEngine().catch(() => {})
  }
}
