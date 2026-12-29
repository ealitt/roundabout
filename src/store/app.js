// The app's state and every action on it. The interface, the page API and the MCP server
// all go through these functions, so they can't disagree.
import { computed, markRaw, reactive, shallowRef } from 'vue'
import { DEFAULT_QUALITY, FEW_PHOTOS, QUALITY_LEVELS, getQuality, spread } from '../engine/quality.js'
import { extractFrames, isPhoto, isVideo, readPhoto, readVideo } from '../engine/media.js'
import { pickFrames, pickPhotos } from '../engine/pick.js'
import { readRecording, recordingKind, unpack } from '../lidar/recording.js'
import { asCamera } from '../lidar/pose.js'
import { checkLever, tuned } from '../engine/levers.js'
import { PROBLEMS, ScanError, toScanError } from '../engine/errors.js'
import { finished, NO_EDITS, quarterTurn, turnedBounds } from '../geometry/model.js'
import * as db from './db.js'
import * as room from './room.js'
import { EXAMPLES, exampleUrl, getExample } from '../examples.js'

export const app = reactive({
  screen: 'add', // add · live · setup · building · result
  scans: [],
  scan: null, // { id, name, createdAt, kind, items, video?, lidar?, quality, options, builds }
  reading: null, // { label, fraction }
  progress: null, // { stage, fraction }
  problem: null, // { title, body }
  buildId: null,
  saveFailed: false,
  room: null, // { scans: Map(id → bytes), scansBytes, tools, leftovers, total }
})
export const live = shallowRef(null) // cameras and points while a build runs
export const current = shallowRef(null) // { model, pages, stats }
// Bumped on each edit, since the geometry itself is kept out of Vue's reactivity.
export const edits = reactive({ version: 0 })

const thumbs = new Map() // item key → object URL
export const thumbUrl = (item) => thumbs.get(item.key) ?? ''
const keepThumb = (key, blob) => blob && thumbs.set(key, URL.createObjectURL(blob))
const newId = () => crypto.randomUUID()
const byName = new Intl.Collator(undefined, { numeric: true })

export const problemFrom = (err) => {
  const e = toScanError(err)
  return { code: e.code, ...PROBLEMS[e.code], detail: e.detail || '' }
}

// ── What will be used ───────────────────────────────────────────────────────

// Frames of a video are only compared with their neighbors, so a few more cost little, and
// close neighbors are what keeps a quick or plain video in one piece.
const VIDEO_SHARE = 1.3
export const depthOnly = (scan) => scan?.kind === 'lidar' && scan.options.from !== 'photos'

/** The quality level with the person's own values from the full set of controls. */
export const levelFor = (scan, qualityId = scan.quality) => tuned(getQuality(qualityId), scan.options.own)

/** The frames or photos a build at this level uses, with the ones left out and why. */
export function planFor(scan, qualityId = scan.quality) {
  const level = levelFor(scan, qualityId)
  const chosen = (key, auto) => scan.choices?.[key] ?? auto
  if (scan.kind === 'video') {
    return pickFrames(scan.video.samples, Math.round(level.frames * VIDEO_SHARE)).map((p) => {
      const key = `s${p.index}`
      return { key, t: p.t, sharp: p.sharp, use: chosen(key, p.use), reason: p.use ? '' : 'Blurry' }
    })
  }
  // Depth alone uses every depth picture; the photos only lend it their color.
  if (depthOnly(scan)) return scan.items.map((i) => ({ key: i.key, name: i.name, sharp: i.sharp, use: true, reason: '' }))
  const items = scan.items.map((i) => ({ key: i.key, name: i.name, sharp: i.sharp, use: chosen(i.key, i.ok), reason: i.ok ? '' : 'Blurry' }))
  const used = items.filter((i) => i.use)
  const keep = new Set(spread(used, level.frames).map((i) => i.key))
  return items.map((i) => (i.use && !keep.has(i.key) ? { ...i, use: false, spare: true, reason: `Not needed at ${level.label}` } : i))
}
export const plan = computed(() => (app.scan ? planFor(app.scan) : []))
export const usedCount = computed(() => (depthOnly(app.scan) ? app.scan.lidar.frames.length : plan.value.filter((p) => p.use).length))
export const tooFew = computed(() => usedCount.value < FEW_PHOTOS)

// ── Scans ───────────────────────────────────────────────────────────────────

const plain = (v) => JSON.parse(JSON.stringify(v))
async function persist(scan = app.scan) {
  if (!scan) return
  try {
    await db.saveScan(plain(scan))
    app.saveFailed = false
  } catch {
    app.saveFailed = true
  }
}

export async function loadScans() {
  const scans = await db.allScans().catch(() => [])
  // The pictures first: the list is drawn once, as soon as it is set.
  await Promise.all(scans.map(async (s) => keepThumb(`${s.id}/cover`, await db.readMedia(`${s.id}/cover`).catch(() => null))))
  app.scans = scans.sort((a, b) => b.createdAt - a.createdAt)
  // A tab closed during a build leaves its working files behind, over a gigabyte at High.
  await room.clearWorkFiles().catch(() => {})
}

function freshScan(name, kind) {
  return {
    id: newId(),
    name,
    createdAt: Date.now(),
    kind,
    items: [],
    video: null,
    choices: {},
    quality: DEFAULT_QUALITY,
    options: { removeTable: true, flatBase: true, still: false, cutout: { by: 'off' }, own: {} },
    builds: [],
  }
}

/** Take in photos or one video. Photos added later join the open scan. */
export async function addFiles(list, { into = null } = {}) {
  app.problem = null
  let files = [...list]
  if (!into && files.some((f) => /\.(zip|json|csv)$/i.test(f.name))) {
    app.reading = { label: 'Opening your LiDAR scan', fraction: 0 }
    try {
      files = await unpack(files)
      if (recordingKind(files)) return await addRecording(files)
      // A zip with nothing but photos in it is a set of photos.
      if (!files.some((f) => isPhoto(f) || isVideo(f))) throw new ScanError('bad-recording')
    } catch (err) {
      app.problem = problemFrom(err instanceof ScanError ? err : new ScanError('bad-recording', err?.message))
      return null
    } finally {
      app.reading = null
    }
  }
  const videos = files.filter(isVideo)
  const photos = files.filter((f) => !isVideo(f) && isPhoto(f)).sort((a, b) => byName.compare(a.name, b.name))
  try {
    if (videos.length && !into) return await addVideo(videos[0])
    if (!photos.length) throw new ScanError(into || !files.length ? 'unreadable' : 'unreadable')
    const scan = into ?? freshScan(tidyName(photos[0].name), 'photos')
    const start = scan.items.length
    let done = 0
    let unreadable = 0
    app.reading = { label: 'Looking at your photos', fraction: 0 }
    const queue = photos.map((file, i) => ({ file, i }))
    const items = new Array(photos.length)
    // A few at a time: each open photo takes tens of megabytes.
    await Promise.all(
      Array.from({ length: 3 }, async () => {
        while (queue.length) {
          const { file, i } = queue.shift()
          const r = await readPhoto(file)
          if (!r) unreadable++
          else {
            const key = `p${start + i}`
            await db.saveMedia(`${scan.id}/${key}`, file)
            await db.saveMedia(`${scan.id}/${key}/thumb`, r.thumb)
            keepThumb(key, r.thumb)
            items[i] = { key, name: file.name, width: r.width, height: r.height, sharpness: r.sharpness }
          }
          app.reading = { label: 'Looking at your photos', fraction: ++done / photos.length }
        }
      }),
    )
    const good = items.filter(Boolean)
    if (!good.length) throw new ScanError('unreadable')
    scan.items.push(...good)
    pickPhotos(scan.items.map((i) => i.sharpness)).forEach((p, i) => Object.assign(scan.items[i], { sharp: p.sharp, ok: p.use }))
    await open(scan, good[0].key)
    if (unreadable) app.problem = { title: `${unreadable} of ${photos.length} photos couldn’t be opened`, body: PROBLEMS.unreadable.body }
    return scan.id
  } catch (err) {
    app.problem = problemFrom(err)
    return null
  } finally {
    app.reading = null
  }
}

async function withProgress(response, tell) {
  const parts = []
  let got = 0
  for (const reader = response.body.getReader(); ; ) {
    const { done, value } = await reader.read()
    if (done) return new Blob(parts, { type: response.headers.get('content-type') ?? '' })
    parts.push(value)
    tell((got += value.length))
  }
}

/** Load one of the bundled examples and open it as a new scan. */
export async function addExample(id) {
  const example = getExample(id)
  if (!example) throw new Error(`No example called ${id}. Use one of: ${EXAMPLES.map((e) => e.id).join(', ')}`)
  if (app.reading) return null
  const what = { photos: 'photos', video: 'video', lidar: 'LiDAR scan' }[example.kind]
  const label = `Getting the ${what} of the ${example.name.toLowerCase()}`
  app.problem = null
  app.reading = { label, fraction: 0 }
  try {
    const files = new Array(example.files.length)
    const queue = example.files.map((name, i) => ({ name, i }))
    let done = 0
    await Promise.all(
      Array.from({ length: 6 }, async () => {
        while (queue.length) {
          const { name, i } = queue.shift()
          const r = await fetch(exampleUrl(id, name))
          if (!r.ok) throw new Error(`${name}: ${r.status}`)
          // One large file: count its bytes, or the bar would stand still.
          const total = files.length === 1 ? Number(r.headers.get('content-length')) : 0
          const blob = total ? await withProgress(r, (got) => (app.reading = { label, fraction: Math.min(1, got / total) })) : await r.blob()
          files[i] = new File([blob], name, { type: blob.type })
          done++
          if (!total) app.reading = { label, fraction: done / files.length }
        }
      }),
    )
    const scan = await addFiles(files)
    if (!scan) return null
    app.scan.example = id
    app.scan.name = example.name
    await persist()
    return scan
  } catch (err) {
    app.problem = problemFrom(new ScanError('no-example', err?.message))
    return null
  } finally {
    app.reading = null
  }
}

const showOpening = (from, to) => (f) => (app.reading = { label: 'Opening your LiDAR scan', fraction: from + (to - from) * f })

async function addRecording(files) {
  const rec = await readRecording(files, { onProgress: showOpening(0, 0.5) })
  if (!rec) throw new ScanError('bad-recording')
  if (rec.video) {
    const pictures = await extractFrames(rec.video, rec.photos.map((p) => p.share), { shares: true, onProgress: showOpening(0.5, 0.8) })
    rec.photos.forEach((p, i) => (p.file = pictures[i]))
  }
  return addLidarScan(rec)
}

// A phone held upright still writes its pictures sideways: turn them by where up is.
const quarterTurns = ({ R }) => {
  const [x, y] = [R[0][1], R[1][1]]
  return Math.abs(x) > Math.abs(y) ? (x > 0 ? 3 : 1) : y > 0 ? 2 : 0
}

/** Keep a LiDAR scan, from a recording or a live one. `rec` as readRecording() gives it. */
export async function addLidarScan(rec, name = '') {
  const scan = freshScan(name || `LiDAR scan, ${new Date().toLocaleDateString(undefined, { month: 'short', day: 'numeric' })}`, 'lidar')
  scan.options.from = 'lidar'
  const keys = new Map()
  for (const [i, p] of rec.photos.entries()) {
    const r = await readPhoto(p.file, quarterTurns(p))
    if (!r) continue
    const key = `p${i}`
    await db.saveMedia(`${scan.id}/${key}`, p.file)
    await db.saveMedia(`${scan.id}/${key}/thumb`, r.thumb)
    keepThumb(key, r.thumb)
    keys.set(p.id, key)
    scan.items.push({ key, name: `${p.id}.jpg`, width: r.width, height: r.height, sharpness: r.sharpness, pose: { R: p.R, t: p.t } })
    showOpening(0.8, 1)((i + 1) / rec.photos.length)
  }
  if (!scan.items.length) throw new ScanError('bad-recording')
  pickPhotos(scan.items.map((i) => i.sharpness)).forEach((p, i) => Object.assign(scan.items[i], { sharp: p.sharp, ok: p.use }))
  const { width, height, frames } = rec
  const size = width * height
  const depth = new Uint16Array(size * frames.length)
  const conf = frames.every((f) => f.conf) ? new Uint8Array(size * frames.length) : null
  frames.forEach((f, i) => {
    depth.set(f.depth, i * size)
    conf?.set(f.conf, i * size)
  })
  await db.saveMedia(`${scan.id}/lidar`, { depth, conf })
  scan.lidar = { app: rec.app, width, height, frames: frames.map((f) => ({ R: f.R, t: f.t, K: [...f.K], photo: keys.get(f.id) ?? null })) }
  await open(scan, scan.items[Math.floor(scan.items.length / 2)].key)
  return scan.id
}

export function openLive() {
  app.problem = null
  app.screen = 'live'
}
export function leaveLive() {
  app.screen = 'add'
}
/** Save what a live scan saw and build it at once: depth alone takes seconds. */
export async function finishLive(rec) {
  app.screen = 'add'
  if (!rec) {
    app.problem = { title: 'That scan was too short', body: 'Start again and walk slowly all the way around the object.' }
    return
  }
  app.reading = { label: 'Saving your scan', fraction: 0 }
  try {
    await addLidarScan(rec)
    app.reading = null
    await build()
  } catch (err) {
    app.problem = problemFrom(err)
  } finally {
    app.reading = null
  }
}

async function addVideo(file) {
  app.reading = { label: 'Looking through your video', fraction: 0 }
  const info = await readVideo(file, { onProgress: (f) => (app.reading = { label: 'Looking through your video', fraction: f }) })
  const scan = freshScan(tidyName(file.name), 'video')
  await db.saveMedia(`${scan.id}/video`, file)
  scan.video = { name: file.name, duration: info.duration, width: info.width, height: info.height, samples: [] }
  for (const [i, s] of info.samples.entries()) {
    keepThumb(`s${i}`, s.thumb)
    await db.saveMedia(`${scan.id}/s${i}/thumb`, s.thumb)
    scan.video.samples.push({ t: s.t, sharpness: s.sharpness, travel: s.travel })
  }
  await open(scan, `s${Math.floor(info.samples.length / 2)}`)
  return scan.id
}

async function open(scan, coverKey) {
  const cover = await db.readMedia(`${scan.id}/${coverKey}/thumb`)
  await db.saveMedia(`${scan.id}/cover`, cover)
  keepThumb(`${scan.id}/cover`, cover)
  app.scan = scan
  app.scans = [scan, ...app.scans.filter((s) => s.id !== scan.id)]
  app.buildId = null
  current.value = null
  app.screen = 'setup'
  await persist(scan)
}

export async function openScan(id) {
  const scan = app.scans.find((s) => s.id === id)
  if (!scan) throw new Error('There is no scan with that id')
  app.problem = null
  const keys = scan.kind === 'video' ? scan.video.samples.map((_, i) => `s${i}`) : scan.items.map((i) => i.key)
  for (const [k, url] of thumbs) {
    if (k.endsWith('/cover')) continue
    URL.revokeObjectURL(url)
    thumbs.delete(k)
  }
  await Promise.all(keys.map(async (k) => keepThumb(k, await db.readMedia(`${id}/${k}/thumb`))))
  app.scan = scan
  const last = scan.builds[scan.builds.length - 1]
  if (last) await openBuild(last.id)
  else {
    current.value = null
    app.buildId = null
    app.screen = 'setup'
  }
}

/** One photo at full size, for pointing at the object. A video gives the frame at that moment. */
export async function photoFile(key) {
  const { id, kind, video } = app.scan
  if (kind !== 'video') return db.readMedia(`${id}/${key}`)
  const film = new File([await db.readMedia(`${id}/video`)], video.name)
  return (await extractFrames(film, [video.samples[Number(key.slice(1))].t], { maxDim: 1280 }))[0]
}

export async function openBuild(buildId) {
  const saved = await db.readModel(`${app.scan.id}/${buildId}`)
  if (!saved) throw new Error('That model is no longer saved here')
  current.value = markRaw(saved)
  app.buildId = buildId
  app.scan.quality = saved.model.quality
  edits.version++
  app.screen = 'result'
}

// ── Clearing ────────────────────────────────────────────────────────────────

const notNow = () => {
  if (app.screen === 'building' || app.reading) throw new Error('Wait for the work to finish, or stop it, before you delete anything')
}
const dropThumb = (key) => {
  URL.revokeObjectURL(thumbs.get(key))
  thumbs.delete(key)
}

/** How much room the app takes on this device. Also kept in app.room for the interface. */
export async function measureRoom() {
  app.room = markRaw(await room.measure(app.scans.map((s) => s.id)))
  return app.room
}

export async function removeScan(id) {
  if (!app.scans.some((s) => s.id === id)) throw new Error('There is no scan with that id')
  notNow()
  if (app.scan?.id === id) clearTimeout(saving) // or a late save brings its model back
  await db.deleteScan(id)
  dropThumb(`${id}/cover`)
  app.scans = app.scans.filter((s) => s.id !== id)
  if (app.scan?.id === id) goHome()
}

export const CLEARABLE = ['scans', 'tools', 'leftovers', 'everything']
/** Clear one kind of data, or everything this app keeps. The app itself and exported files stay. */
export async function clearData(what) {
  if (!CLEARABLE.includes(what)) throw new Error(`Clear one of ${CLEARABLE.join(', ')}`)
  notNow()
  const all = what === 'everything'
  if (all || what === 'scans') {
    for (const { id } of [...app.scans]) await removeScan(id)
  }
  if (all || what === 'tools') await room.clearTools()
  if (all || what === 'leftovers') {
    await db.deleteStrays(app.scans.map((s) => s.id))
    await room.clearWorkFiles()
  }
  if (all) {
    try {
      localStorage.removeItem('roundabout.times')
    } catch {
      /* private window: there was nothing */
    }
    app.saveFailed = false
  }
  return measureRoom()
}

export function renameScan(name) {
  app.scan.name = name.trim() || 'Untitled scan'
  persist()
}
export function goHome() {
  app.scan = null
  app.problem = null
  current.value = null
  app.screen = 'add'
}
export function setQuality(id) {
  if (!getQuality(id)) throw new Error(`Quality must be one of ${QUALITY_LEVELS.map((q) => q.id).join(', ')}`)
  app.scan.quality = id
  persist()
}
/** One of the full set of controls (engine/levers.js); null gives it back to the level. */
export function setLever(id, value) {
  const v = checkLever(id, value)
  const own = { ...app.scan.options.own }
  if (v === null) delete own[id]
  else own[id] = v
  app.scan.options.own = own
  persist()
}
export function resetLevers() {
  app.scan.options.own = {}
  persist()
}
/** How to find the object: { by: 'off' | 'auto' | 'photo' | 'word', photo: item key, points, not, word }. */
export function setCutout(hint) {
  app.scan.options.cutout = plain(hint)
  persist()
}
export function setOption(key, value) {
  app.scan.options[key] = key === 'from' ? value : !!value
  persist()
}
export function toggleItem(key) {
  const p = plan.value.find((x) => x.key === key)
  if (!p || p.spare) return
  app.scan.choices[key] = !p.use
  persist()
}

// ── Building ────────────────────────────────────────────────────────────────

// Depth alone takes seconds, so its times are kept apart.
const timeKey = (scan, level) => (depthOnly(scan) ? `lidar-${level}` : level)
const usual = (scan) => !Object.keys(scan.options.own ?? {}).length

/** How long this level took on this device before, in seconds, or null. */
export function lastTime(qualityId) {
  const times = JSON.parse(localStorage.getItem('roundabout.times') ?? '{}')
  return times[timeKey(app.scan, qualityId)] ?? null
}
function noteTime(qualityId, seconds) {
  try {
    localStorage.setItem('roundabout.times', JSON.stringify({ ...JSON.parse(localStorage.getItem('roundabout.times') ?? '{}'), [qualityId]: seconds }))
  } catch {
    /* private window: no estimate next time */
  }
}

export async function build() {
  const scan = app.scan
  const level = levelFor(scan)
  const chosen = plan.value.filter((p) => p.use)
  app.problem = null
  live.value = null
  app.progress = { stage: 'open', fraction: 0, startedAt: Date.now() }
  app.screen = 'building'
  // The engine is most of the app's size, so it loads on the first build.
  const { buildModel } = await import('../engine/build.js')
  let awake = null
  try {
    awake = await navigator.wakeLock?.request('screen').catch(() => null)
    const source =
      scan.kind === 'video'
        ? async ({ onProgress, cancelled }) =>
            extractFrames(new File([await db.readMedia(`${scan.id}/video`)], scan.video.name), chosen.map((c) => c.t), { maxDim: level.frameSize, onProgress, cancelled })
        : async () =>
            Promise.all(chosen.map(async (c, i) => {
              const blob = await db.readMedia(`${scan.id}/${c.key}`)
              return new File([blob], `${String(i).padStart(4, '0')}_${c.name}`, { type: blob.type })
            }))
    const alone = depthOnly(scan)
    // The files get new names above and in extractFrames(); a hint has to follow them.
    const { own, cutout, ...options } = plain(scan.options)
    if (cutout?.by === 'photo') {
      const spot = (c) => (scan.kind === 'video' ? Math.abs(c.t - scan.video.samples[Number(cutout.photo.slice(1))].t) : c.key === cutout.photo ? 0 : 1)
      const i = chosen.reduce((best, c, n) => (spot(c) < spot(chosen[best]) ? n : best), 0)
      if (spot(chosen[i]) > 0.5) throw new ScanError('no-pick')
      const pad = String(i).padStart(4, '0')
      cutout.photo = scan.kind === 'video' ? `${scan.video.name.replace(/\.[^.]+$/, '')}_${pad}.jpg` : `${pad}_${chosen[i].name}`
    }
    const lidar = scan.lidar && {
      lidar: plain(scan.lidar),
      packed: await db.readMedia(`${scan.id}/lidar`),
      readPhoto: (key) => db.readMedia(`${scan.id}/${key}`),
      // By the names the files get above.
      poses: new Map(alone ? [] : chosen.map((c, i) => [`${String(i).padStart(4, '0')}_${c.name}`, asCamera({ ...plain(scan.items.find((x) => x.key === c.key).pose), K: [1] }, c.key, [2, 2])])),
    }
    const result = await room.whileBuilding(() => buildModel({
      source: alone ? null : source,
      lidar,
      level,
      fromVideo: scan.kind === 'video',
      options: { ...options, cutout },
      onProgress: (p) => (app.progress = { ...app.progress, ...p }),
      onLive: (l) => (live.value = l),
    }))
    const id = newId()
    await db.saveModel(`${scan.id}/${id}`, result).catch(() => (app.saveFailed = true))
    scan.builds.push({ id, quality: level.id, createdAt: Date.now(), stats: { ...result.stats, unplaced: result.stats.unplaced.length } })
    if (usual(scan)) noteTime(timeKey(scan, level.id), result.stats.seconds)
    current.value = markRaw(result)
    app.buildId = id
    edits.version++
    app.screen = 'result'
    await persist(scan)
    return id
  } catch (err) {
    app.problem = problemFrom(err)
    app.screen = 'setup'
    return null
  } finally {
    app.progress = null
    awake?.release?.()
  }
}

export async function stopBuild() {
  const { cancelBuild } = await import('../engine/build.js')
  cancelBuild()
}

// ── Edits on the result ─────────────────────────────────────────────────────

let saving = null
function edited() {
  edits.version++
  clearTimeout(saving)
  const key = `${app.scan.id}/${app.buildId}`
  const value = current.value
  saving = setTimeout(() => db.saveModel(key, value).catch(() => (app.saveFailed = true)), 400)
}
export function turnModel(axis) {
  const e = current.value.model.edits
  e.turn = quarterTurn(e.turn, axis)
  e.crop = null
  edited()
}
export function cropModel(crop) {
  current.value.model.edits.crop = crop ? { min: [...crop.min], max: [...crop.max] } : null
  edited()
}
/** Set the real size: `length` in the model's own units is `mm` millimeters. */
export function sizeModel(length, mm) {
  if (!(length > 0) || !(mm > 0)) throw new Error('A size needs two different points and a length above 0')
  Object.assign(current.value.model.edits, { mmPerUnit: mm / length, byHand: true })
  edited()
}
export function resetEdits() {
  const { mmPerUnit, byHand } = current.value.model.edits
  // A size that LiDAR measured is part of the scan, not an edit.
  current.value.model.edits = { ...NO_EDITS(), mmPerUnit: byHand ? null : mmPerUnit }
  edited()
}
export const bounds = computed(() => (edits.version >= 0 && current.value ? turnedBounds(current.value.model) : null))
export const result = computed(() => (edits.version >= 0 && current.value ? finished(current.value.model, { withTexture: true }) : null))

function tidyName(file) {
  const stem = file.replace(/\.[^.]+$/, '').replace(/[_-]+/g, ' ').trim()
  // Camera names say nothing about the object.
  if (/^(img|dsc|dscn|dscf|pxl|p|mvi|vid|gopr|image|photo)?\s*[\d\s]*$/i.test(stem)) return `Scan, ${new Date().toLocaleDateString(undefined, { month: 'short', day: 'numeric' })}`
  return stem.replace(/\s*\d+$/, '') || stem
}
