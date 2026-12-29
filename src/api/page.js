// window.roundabout: the app's actions for agents and scripts. The MCP server drives the
// app through this and nothing else. Every call returns plain JSON; wrong input throws a
// message that says what to do instead.
import { APP } from '../config.js'
import { FEW_PHOTOS, getQuality, QUALITY_LEVELS } from '../engine/quality.js'
import { creditLine, EXAMPLES } from '../examples.js'
import { LEVERS } from '../engine/levers.js'
import * as store from '../store/app.js'
import { exportModel, FORMATS } from '../export/index.js'

const { app } = store
const needScan = () => {
  if (!app.scan) throw new Error('No scan is open. Call openScan(id) first; listScans() has the ids.')
}
const needModel = () => {
  needScan()
  if (!store.current.value) throw new Error('This scan has no model yet. Call build() first.')
}

const spots = (list, what) => {
  const ok = Array.isArray(list) && list.every((p) => Array.isArray(p) && p.length === 2 && p.every((v) => v >= 0 && v <= 1))
  if (!ok) throw new Error(`${what} must be a list of [u, v], each from 0 to 1: across from the left, down from the top`)
  return list.map(([u, v]) => [u, v])
}
function readHint(cutout) {
  if (cutout === 'off' || cutout === 'auto') return { by: cutout }
  if (cutout?.word) return { by: 'word', word: String(cutout.word).trim() }
  if (cutout?.photo) {
    if (!store.plan.value.some((p) => p.key === cutout.photo && p.use)) throw new Error('cutout.photo must be the key of a photo that will be used. plan() lists them.')
    const points = spots(cutout.points, 'cutout.points')
    if (!points.length) throw new Error('cutout.points needs at least one point on the object')
    return { by: 'photo', photo: cutout.photo, points, not: spots(cutout.not ?? [], 'cutout.not') }
  }
  throw new Error("cutout must be 'off', 'auto', { word } or { photo, points, not }")
}

const describeScan = (s) => ({
  id: s.id,
  name: s.name,
  example: s.example ?? null,
  kind: s.kind,
  createdAt: new Date(s.createdAt).toISOString(),
  quality: s.quality,
  models: s.builds.map((b) => ({ id: b.id, quality: b.quality, seconds: b.stats.seconds, placed: b.stats.placed, photos: b.stats.photos })),
})

const mb = (bytes) => Math.round(bytes / 1e5) / 10
const describeRoom = (r) => ({
  megabytes: mb(r.total),
  scans: app.scans.map((s) => ({ id: s.id, name: s.name, megabytes: mb(r.scans.get(s.id) ?? 0) })),
  outlineTools: mb(r.tools),
  leftovers: mb(r.leftovers),
})

const api = {
  version: APP.version,

  help: () => ({
    order: ['listScans or add media', 'plan', 'build at preview', 'report', 'build higher only if report.advice says so', 'setSize', 'crop or turn if needed', 'exportFile'],
    qualities: QUALITY_LEVELS.map((q) => ({ id: q.id, summary: q.summary, frames: q.frames, meshDetail: q.mesh })),
    formats: FORMATS.map(({ id, use }) => ({ id, use })),
  }),

  device: async () => (await import('../engine/pipeline.js')).deviceReport(),
  /** What the engine wrote down since the page was opened, for finding out why a build went wrong. */
  log: async (last = 200) => (await import('../engine/pipeline.js')).engineLog().slice(-last),
  listScans: () => app.scans.map(describeScan),
  /** Real scans that come with the app (photos, a video, a LiDAR recording), with who to credit. */
  listExamples: () => EXAMPLES.map((e) => ({ id: e.id, name: e.name, about: e.about, kind: e.kind, files: e.files.length, megabytes: e.megabytes, realSize: e.size, credit: creditLine(e), source: e.credit.source })),
  /** Starts loading an example as a new scan and returns at once. Follow it with status(). */
  addExample: (id) => {
    if (!EXAMPLES.some((e) => e.id === id)) throw new Error(`No example called ${id}. listExamples() has the ids.`)
    store.addExample(id)
    return api.status()
  },
  openScan: async (id) => {
    await store.openScan(id)
    return describeScan(app.scan)
  },
  deleteScan: async (id) => {
    await store.removeScan(id)
    return { deleted: id }
  },
  /** What the app keeps in this browser, in megabytes, and what can be cleared. */
  storage: async () => describeRoom(await store.measureRoom()),
  /** Clears 'scans', 'tools' (the outline models), 'leftovers' (stopped builds) or 'everything'. Can't be undone. */
  clearData: async (what) => ({ cleared: what, ...describeRoom(await store.clearData(what)) }),

  /** What a build would use at a quality, before spending time on it. */
  plan: (quality) => {
    needScan()
    const p = store.planFor(app.scan, quality ?? app.scan.quality)
    const alone = store.depthOnly(app.scan)
    const used = alone ? app.scan.lidar.frames.length : p.filter((x) => x.use).length
    return {
      quality: quality ?? app.scan.quality,
      ...(app.scan.lidar && { from: alone ? 'lidar' : 'photos', recordedWith: app.scan.lidar.app }),
      used,
      blurry: p.filter((x) => x.reason === 'Blurry').length,
      total: p.length,
      enough: alone || used >= FEW_PHOTOS,
      items: p.map(({ key, name, t, use, reason }) => ({ key, name, seconds: t, use, reason })),
    }
  },
  /** One photo as a small JPEG in base64, for looking at it before pointing at the object. */
  photo: async (key) => {
    needScan()
    if (!store.plan.value.some((p) => p.key === key)) throw new Error('There is no photo with that key. plan() lists them.')
    const picture = await createImageBitmap(await store.photoFile(key), { imageOrientation: 'from-image' })
    const k = Math.min(1, 900 / Math.max(picture.width, picture.height))
    const canvas = new OffscreenCanvas(Math.round(picture.width * k), Math.round(picture.height * k))
    canvas.getContext('2d').drawImage(picture, 0, 0, canvas.width, canvas.height)
    const bytes = new Uint8Array(await (await canvas.convertToBlob({ type: 'image/jpeg', quality: 0.8 })).arrayBuffer())
    let text = ''
    for (let i = 0; i < bytes.length; i += 8192) text += String.fromCharCode(...bytes.subarray(i, i + 8192))
    return btoa(text)
  },
  setUse: (key, use) => {
    needScan()
    if (store.plan.value.find((x) => x.key === key)?.use !== use) store.toggleItem(key)
    return api.plan()
  },

  /** The full set of controls, with the value each one has now. Set them through build(). */
  controls: () => {
    needScan()
    const level = getQuality(app.scan.quality)
    return LEVERS.map(({ id, group, label, about, unit, min, max, step, choices, toggle, get }) => ({
      id, group, label, about, unit,
      ...(toggle ? { values: [true, false] } : choices ? { values: choices.map((c) => c.id) } : { min, max, step }),
      levelValue: get(level),
      ownValue: app.scan.options.own?.[id] ?? null,
    }))
  },

  /**
   * Starts a build and returns at once. Follow it with status(). `cutout` finds the object:
   * 'off', 'auto', { word: 'pot' } or { photo: item key from plan(), points: [[u, v]], not: [] }
   * with u and v in 0..1. `controls`: { id: value } from controls(), null for the level's own.
   */
  build: ({ quality, removeTable, flatBase, from, cutout, objectTurned, controls } = {}) => {
    needScan()
    if (app.screen === 'building') throw new Error('A build is already running. Wait for status().state to change, or call cancel().')
    if (quality !== undefined) store.setQuality(quality)
    if (from !== undefined) {
      if (!app.scan.lidar) throw new Error('This scan has no LiDAR depth, so `from` does not apply.')
      if (!['lidar', 'photos'].includes(from)) throw new Error("from must be 'lidar' (depth alone, seconds) or 'photos' (fine detail, sized by LiDAR)")
      store.setOption('from', from)
    }
    if (removeTable !== undefined) store.setOption('removeTable', removeTable)
    if (flatBase !== undefined) store.setOption('flatBase', flatBase)
    if (objectTurned !== undefined) store.setOption('still', objectTurned)
    if (cutout !== undefined) store.setCutout(readHint(cutout))
    for (const [id, value] of Object.entries(controls ?? {})) store.setLever(id, value)
    if (store.usedCount.value < 3) throw new Error('At least 3 photos are needed, and 30 or more work best.')
    store.build()
    return api.status()
  },
  cancel: async () => {
    await store.stopBuild()
    return api.status()
  },
  status: () => ({
    state: app.reading ? 'reading' : app.screen === 'building' ? 'building' : app.problem ? 'problem' : app.screen === 'result' ? 'ready' : 'idle',
    stage: app.progress?.stage ?? null,
    doing: app.progress?.note || null,
    percent: Math.floor(100 * (app.progress?.fraction ?? app.reading?.fraction ?? 0)),
    scan: app.scan?.id ?? null,
    model: app.buildId,
    problem: app.problem ? { title: app.problem.title, whatToDo: app.problem.body, detail: app.problem.detail ?? '' } : null,
  }),

  /** The numbers that say whether a model is good enough, and what to do next. */
  report: () => {
    needModel()
    const { model, stats } = store.current.value
    const r = store.result.value
    const share = stats.placed / stats.photos
    const advice = []
    if (share < 0.9) advice.push(`Only ${stats.placed} of ${stats.photos} photos were placed. Take photos with more overlap before trying a higher quality.`)
    if (app.scan.options.removeTable && !stats.isolated) advice.push('The table was not removed. Crop the model from the bottom.')
    if (!r.check?.closed) advice.push('The surface is not closed. Build again with flatBase, or repair it in the slicer.')
    if (stats.shell) advice.push('Large parts were never seen, so the model is a thin wall of what was seen, not a full body. Photos from the missing sides would fix that.')
    if (stats.eased) advice.push(`This is less detailed than the level can be: ${stats.eased}. ${/storage/.test(stats.eased) ? 'Delete old scans to make room.' : 'Close other tabs, or raise the memory control on a computer with plenty.'}`)
    if (stats.cutout === 0) advice.push(`The outline was not used: ${/^no-word/.test(stats.cutoutWhy) ? 'nothing matched that word' : /^no-model/.test(stats.cutoutWhy) ? 'the outline tools did not load' : 'it did not fit the object in the other photos'}. The model was made without it. Point at the object with cutout: { photo, points }, or crop it.`)
    if (stats.lidar === 'no match') advice.push('The photos did not line up with the LiDAR positions, so LiDAR set no size here.')
    if (r.units !== 'mm') advice.push('No real size is set. Ask the person for one measured length, then call setSize. Do not guess it.')
    if (!advice.length) advice.push('Ready to export.')
    return {
      quality: model.quality,
      seconds: stats.seconds,
      photosPlaced: stats.placed,
      photosUsed: stats.photos,
      placedShare: Math.round(share * 100) / 100,
      points: stats.points,
      triangles: r.check?.triangles ?? 0,
      closed: r.check?.closed ?? false,
      openEdges: r.check?.openEdges ?? null,
      tableRemoved: !!stats.isolated,
      // Share of the surface that no photo confirmed, before anything was left out.
      ...(stats.guessed != null && { unseenShare: Math.round(stats.guessed * 100) / 100 }),
      ...(stats.eased && { builtWithLessDetail: stats.eased }),
      ...(stats.cutoutWhy && { cutoutFailed: stats.cutoutWhy }),
      ...(stats.cutout && { outlinesUsed: stats.cutout }),
      ...(stats.filled && { pointsFilled: stats.filled }),
      units: r.units,
      sizedBy: r.units !== 'mm' ? null : model.edits.byHand || !stats.lidar || stats.lidar === 'no match' ? 'person' : 'lidar',
      ...(stats.lidarFilled && { pointsFilledByLidar: stats.lidarFilled }),
      size: r.check?.size.map((v) => Math.round(v * 1000) / 1000) ?? null,
      volume: r.check ? Math.round(r.check.volume * 1000) / 1000 : null,
      advice,
    }
  },

  /** side: 'width' | 'depth' | 'height' | 'longest', and its real length in mm. */
  setSize: ({ side = 'longest', mm }) => {
    needModel()
    const size = store.result.value.check.size
    const i = { width: 0, depth: 1, height: 2, longest: size.indexOf(Math.max(...size)) }[side]
    if (i === undefined) throw new Error('side must be width, depth, height or longest')
    if (!(mm > 0) || mm > 100_000) throw new Error('mm must be the measured length in millimeters, above 0')
    store.sizeModel(size[i] / (store.current.value.model.edits.mmPerUnit ?? 1), mm)
    return api.report()
  },
  /** Cut by share of each side: { width: [0, 1], depth: [0, 1], height: [0.1, 1] }. */
  crop: (box) => {
    needModel()
    if (!box) store.cropModel(null)
    else {
      const b = store.bounds.value
      const sides = ['width', 'depth', 'height'].map((k) => box[k] ?? [0, 1])
      if (sides.some(([lo, hi]) => !(lo >= 0 && hi <= 1 && hi - lo > 0.01))) throw new Error('Each side is [from, to] between 0 and 1, from below to')
      store.cropModel({ min: sides.map(([lo], a) => b.min[a] + lo * b.size[a]), max: sides.map(([, hi], a) => b.min[a] + hi * b.size[a]) })
    }
    return api.report()
  },
  turn: (axis) => {
    needModel()
    if (!'xyz'.includes(axis) || axis.length !== 1) throw new Error('axis must be x, y or z')
    store.turnModel(axis)
    return api.report()
  },

  /** The file as base64. Print formats need a real size unless allowNoSize is true. */
  exportFile: async (format, { allowNoSize = false } = {}) => {
    needModel()
    if (['3mf', 'stl'].includes(format) && store.result.value.units !== 'mm' && !allowNoSize) {
      throw new Error('No real size is set, so a print would come out wrong. Call setSize with a measured length first.')
    }
    const { bytes, ...info } = await exportModel(store.current.value, format, app.scan.name)
    let text = ''
    for (let i = 0; i < bytes.length; i += 32768) text += String.fromCharCode(...bytes.subarray(i, i + 32768))
    return { ...info, byteLength: bytes.length, base64: btoa(text) }
  },
}

export function installPageApi() {
  window.roundabout = Object.freeze(api)
}
