// Runs WebSfM's engine without its interface: photos in, a point cloud, the camera
// positions and a surface out. The only file (with engine/ops.js) that knows WebSfM.
import { createPinia, setActivePinia } from 'pinia'
import { computed, nextTick, watch } from 'vue'
import { storeToRefs } from 'pinia'
import { useProjectsStore } from '../../engine/src/stores/useProjectsStore.js'
import { useImagesStore } from '../../engine/src/stores/useImagesStore.js'
import { useSensorsStore } from '../../engine/src/stores/useSensorsStore.js'
import { useMatchesStore } from '../../engine/src/stores/useMatchesStore.js'
import { useReconstructionStore } from '../../engine/src/stores/useReconstructionStore.js'
import { usePosesStore } from '../../engine/src/stores/usePosesStore.js'
import { useGcpsStore } from '../../engine/src/stores/useGcpsStore.js'
import { useExternalStore } from '../../engine/src/stores/useExternalStore.js'
import { useFootprintsStore } from '../../engine/src/stores/useFootprintsStore.js'
import '../../engine/src/stores/useLogStore.js'
import '../../engine/src/stores/useMeasurementsStore.js'
import '../../engine/src/stores/useScaleBarsStore.js'
import { makeFrameModelResolver } from '../../engine/src/core/sfm/displayFrame.js'
import { clearProjectStores } from '../../engine/src/stores/projectStores.js'
import { usePipeline } from '../../engine/src/composables/usePipeline.js'
import { useComputeSettings } from '../../engine/src/composables/useComputeSettings.js'
import { useLog } from '../../engine/src/composables/useLog.js'
import { installBrowserCoreIo } from '../../engine/src/utils/installCoreIo.js'
import { flushPersistence } from '../../engine/src/utils/persistence.js'
import { depthRunSettings, denseRunSettings, textureRunSettings } from '../../engine/src/core/runSettings.js'
import { MATCH_DEFAULTS, RECONSTRUCT_DEFAULTS, DETECT_SIFT_DEFAULTS, TEXTURE_PRESETS } from '../../engine/src/core/defaults.user.js'
import { meshify, releaseIdleWorkers, stopRun, resetRun } from '../../engine/src/workers/computeClient.js'
import { pageBytes } from '../../engine/src/core/bigArray.js'
import { focusOf, spreadViews } from '../geometry/cameras.js'
import { toBytes } from '../geometry/finish.js'
import { graphicsCard } from './device.js'
import { ScanError } from './errors.js'
import { SHORTLIST } from './sparse/shortlist.js'
import { COARSE, guessedShare, isBalloon, isTangled, NEAR, surfaceSettings } from './surface.js'

const PROJECT_NAME = 'roundabout-build'

/** Something that moves under every step, so that a slow one is seen to be working. */
function noteFor(step, f, photos) {
  if (['photos', 'features', 'depth'].includes(step) && photos) return `${Math.min(photos, Math.round(f * photos))} of ${photos} photos`
  return f > 0 ? `${Math.floor(Math.min(1, f) * 100)}%` : ''
}
let core = null

function boot() {
  if (core) return core
  installBrowserCoreIo()
  setActivePinia(createPinia())
  const projects = useProjectsStore()
  const images = useImagesStore()
  useSensorsStore() // its watcher groups the photos into cameras
  const matches = useMatchesStore()
  const recon = useReconstructionStore()
  usePosesStore()
  useGcpsStore()
  useExternalStore()
  useFootprintsStore()
  const { images: list } = storeToRefs(images)
  const pipeline = usePipeline({
    images: list,
    detectAll: images.detectAll,
    matchAll: matches.matchAll,
    reconstruct: recon.reconstruct,
    computeDepthMaps: recon.computeDepthMaps,
    densify: recon.densify,
    generateDem: recon.generateDem,
    generateOrtho: recon.generateOrtho,
    generateMesh: recon.generateMesh,
    editClouds: recon.editClouds,
    textureMesh: recon.textureMesh,
  })
  const log = useLog()
  const lines = []
  log.onLog?.(() => {
    for (const e of log.takePending()) {
      lines.push(e)
      if (lines.length > 4000) lines.splice(0, 1000)
    }
  })
  core = { projects, images, matches, recon, pipeline, compute: useComputeSettings(), log, lines }
  return core
}

// What to try in turn: the level as it is, then every second and third pixel of the same
// depth pictures (a quarter and a ninth of the points), then smaller depth pictures.
// `maxDim` 1 stands for the level's own size. The last try shares nothing with the first: no
// graphics card, small pictures, and points that only one other photo agrees with.
const EASES = [{ maxDim: 1, step: 1 }, { step: 2 }, { step: 3 }, { maxDim: 800, step: 1 }, { maxDim: 480, step: 1, plain: true }]
const lastError = (c) => [...c.lines].reverse().find((l) => l.level === 'error' || l.level === 'warn')?.message ?? ''

/** Said in the report and, reworded, on the result screen. */
export const NO_ROOM = 'the browser’s storage was full'
const reasonOf = (text) => (/storage is full|quota/i.test(text ?? '') ? NO_ROOM : text)
// Depth pictures wait on disk, at 15 bytes a pixel: 1.5 GB for 80 of them at High. A private
// window, a full disk or many saved scans leave less than that.
async function sizeThatFits(maxDim, maps, shape) {
  const { quota = 0, usage = 0 } = (await navigator.storage?.estimate?.().catch(() => null)) ?? {}
  const need = maps * maxDim * maxDim * shape * 15 * 1.2
  const room = quota - usage
  return !quota || room > need ? maxDim : Math.max(320, Math.floor(maxDim * Math.sqrt(Math.max(0, room) / need)))
}

const until = async (test, ms = 120_000) => {
  const end = Date.now() + ms
  while (!test()) {
    if (Date.now() > end) throw new ScanError('timeout')
    await new Promise((r) => setTimeout(r, 60))
  }
}

/** Throws away what the engine holds, on disk too. The scan's own files are not touched. */
export async function resetEngine() {
  const c = boot()
  resetRun()
  await flushPersistence().catch(() => {})
  c.images.clearAll(() => {})
  useSensorsStore().clearSensors()
  clearProjectStores()
  releaseIdleWorkers()
  await c.projects.loadIndex()
  for (const p of [...c.projects.projects].filter((p) => p.name === PROJECT_NAME)) {
    await c.projects.deleteProjectById(p.id).catch(() => {})
  }
}

/** The engine's lines as it keeps them: { time, level, source, message }. */
export const engineLines = () => core?.lines ?? []
export function engineLog() {
  return (core?.lines ?? []).map((e) => `${e.level}\t${e.source}\t${e.message}`)
}

// Safari and Firefox don't say how much memory there is, and the engine then plans with
// 2 GB: too little for High, on computers that have plenty. A desktop gets 4.
const GB = 1024 ** 3
const handheld = () => /iPhone|iPad|Android/.test(navigator.userAgent) || (/Mac/.test(navigator.userAgent) && navigator.maxTouchPoints > 1)
export function memory(own = null) {
  const { memBudgetBytes, memBudgetRamBytes, deviceBudgetInfo } = boot().compute
  const known = deviceBudgetInfo.source !== 'default'
  const ram = own ? own * GB : known || handheld() ? memBudgetRamBytes.value : Math.max(4 * GB, memBudgetRamBytes.value)
  return { memBudgetBytes: own || !known ? Math.min(12 * GB, ram) : memBudgetBytes.value, ramBudgetBytes: ram }
}

/** What this device offers, in plain facts. */
export async function deviceReport() {
  const c = boot()
  return {
    gpu: await graphicsCard(),
    threads: globalThis.crossOriginIsolated === true,
    cores: navigator.hardwareConcurrency ?? null,
    memoryBudgetGb: Math.round((memory().ramBudgetBytes / GB) * 10) / 10,
  }
}

/**
 * Photos → cameras and points. `onStep({ step, fraction, note })`, `onLive({ cameras, points })`.
 * → { cloud, cameras, focus, stats }
 */
export async function reconstructPhotos({ files, level, fromVideo, onStep, onLive, onCameras }) {
  const c = boot()
  const { pipeline, recon, images, compute } = c
  // A software "graphics card" is slower than the engine's own processor path.
  const gpu = await graphicsCard()
  const runtime = { useGpu: compute.useGpu.value && !!gpu && !gpu.software, ...memory(level.memoryGb) }
  await resetEngine()
  await c.projects.createProject(PROJECT_NAME, 'object')
  c.projects.endSwitch()

  let step = 'photos'
  let mapped = 0
  const stops = [
    watch(pipeline.progressFraction, (f) => onStep({ step, fraction: f, note: noteFor(step, f, step === 'depth' ? mapped : images.images.length) })),
    watch(
      () => recon.liveSparse,
      (live) => live && onLive?.(snapshot(live)),
    ),
  ]
  const begin = (id) => {
    step = id
    onStep({ step, fraction: 0 })
  }
  const check = (r, code) => {
    if (r?.cancelled) throw new ScanError('cancelled')
    if (!r?.ok) throw new ScanError(code, r?.reason)
  }
  try {
    begin('photos')
    await images.addImages(files)
    await until(() => images.images.every((i) => i.meta || i.previewFailed))
    const broken = images.images.filter((i) => i.previewFailed)
    if (images.images.length - broken.length < 3) throw new ScanError('unreadable')
    for (const i of broken) await images.removeImage(i.id)
    await nextTick()

    begin('features')
    const found = await pipeline.runDetect({
      detector: 'sift',
      ...DETECT_SIFT_DEFAULTS,
      maxDimMode: 'absolute',
      ...level.detect,
      overwrite: true,
      useGpu: runtime.useGpu,
      memBudgetBytes: runtime.memBudgetBytes,
    })
    if (found?.cancelled) throw new ScanError('cancelled')
    // One blank photo must not stop the build: it is only left unplaced.
    if (images.images.filter((i) => (i.kpCount ?? 0) > 0).length < 3) throw new ScanError('no-features', found?.reason)

    begin('matching')
    const n = images.images.length
    check(
      await pipeline.runMatch({
        matcher: 'bruteforce',
        ...MATCH_DEFAULTS,
        // Video frames come in order. Up to 100 photos, every pair is tried on a sample first; more
        // go through our shortlist (sparse/shortlist.js).
        strategy: fromVideo ? 'sequential' : n <= 100 ? 'exhaustive' : 'retrieval',
        retrievalNeighbors: SHORTLIST.partners,
        sequentialOverlap: 8,
        sequentialLoopClosure: !!fromVideo || level.match?.strategy === 'sequential',
        ...level.match,
        useGpu: runtime.useGpu,
      }),
      'no-matches',
    )

    begin('cameras')
    check(await pipeline.runReconstruct({ ...RECONSTRUCT_DEFAULTS, ...level.place }), 'no-cameras')
    const sparse = recon.mainSparseCloud
    const placed = sparse?.cameras?.size ?? 0
    if (placed < 3) throw new ScanError('no-cameras')
    const cameras = cameraList(sparse, images.images)
    const focus = focusOf(cameras)
    onLive?.(snapshot(sparse))
    onCameras?.(cameras)
    if (focus) {
      const h = focus.radius * 1.15
      recon.setRegion({ min: focus.center.map((v) => v - h), max: focus.center.map((v) => v + h) })
    }

    // Depth maps are the slow part, so past `maps` only the views that add the most get one.
    const keep = new Set(spreadViews(cameras, level.maps))
    mapped = keep.size
    const rest = images.images.filter((i) => !keep.has(i.uuid)).map((i) => i.id)
    if (rest.length) images.setImagesEnabled(rest, false)

    // Cameras that fit are most of the way. Should depth or points fail after that, mostly
    // for want of memory, the same photos are measured again with less detail instead of
    // throwing everything away.
    let dense = null
    let eased = null
    let measured = false
    const why = []
    const one = images.images[0]
    const shape = Math.min(one.width, one.height) / Math.max(one.width, one.height) || 0.75
    for (const ease of EASES) {
      // Thinning out depth pictures helps only where there are some.
      if (!ease.maxDim && !measured) continue
      if (ease.maxDim) {
        if (ease.maxDim > 1 && !ease.plain && level.depth.maxDim <= ease.maxDim) continue
        begin('depth')
        const depth = { ...level.depth }
        if (ease.maxDim > 1) Object.assign(depth, { maxDim: Math.min(ease.maxDim, depth.maxDim), maxSources: Math.min(6, depth.maxSources) })
        if (ease.plain) depth.minConsistent = 1
        if (why.includes(NO_ROOM)) {
          // The browser said no once, and what it did keep still takes up the room. From here
          // the depth pictures stay in memory, small enough for that.
          c.projects.setPersistenceAvailable(false)
          depth.maxDim = Math.min(depth.maxDim, 640)
        } else {
          const fits = await sizeThatFits(depth.maxDim, Math.min(level.maps, cameras.length), shape)
          if (fits < depth.maxDim) {
            depth.maxDim = fits
            eased = NO_ROOM
          }
        }
        const mark = c.lines[c.lines.length - 1]
        const r = await pipeline.runComputeDepthMaps(depthRunSettings(depth, ease.plain ? { ...runtime, useGpu: false } : runtime))
        if (r?.cancelled) throw new ScanError('cancelled')
        measured = !!r?.ok && recon.depthMapCount > 0
        if (!measured) {
          why.push(reasonOf(c.lines.slice(c.lines.lastIndexOf(mark) + 1).find((l) => l.level === 'error')?.message || r?.reason || lastError(c)))
          continue
        }
      }
      begin('points')
      const r = await pipeline.runDensify(denseRunSettings({ step: Math.max(level.step, ease.step) }, runtime))
      if (r?.cancelled) throw new ScanError('cancelled')
      dense = r?.ok ? recon.mainDenseCloud : null
      if (dense?.count) {
        if (ease !== EASES[0]) eased ??= why.filter(Boolean).pop() || 'not enough memory'
        break
      }
      why.push(reasonOf(r?.reason || lastError(c)))
      c.log.log(`Roundabout: no points (${why[why.length - 1] || 'no reason given'}), trying again with less detail`, 'warn', 'Dense')
    }
    if (!dense?.count) throw new ScanError('no-depth', why.filter(Boolean).join(' | '))
    // All of them again, for the photo texture.
    if (rest.length) images.setImagesEnabled(rest, true)
    return {
      cloud: { count: dense.count, pos: dense.pos, nrm: dense.nrm, col: dense.col },
      cameras,
      focus,
      stats: {
        photos: n,
        placed,
        unplaced: images.images.filter((i) => !sparse.cameras.has(i.uuid)).map((i) => i.name),
        points: dense.count,
        ...(eased && { eased }),
        error: recon.summary?.meanReprojectionError ?? recon.summary?.medianReprojError ?? null,
      },
    }
  } finally {
    c.projects.setPersistenceAvailable(true)
    for (const s of stops) s()
  }
}

/**
 * A surface through oriented points (screened Poisson). `closed`: the points already go all
 * the way around. → mesh; `open`: it has holes to close, `eased`: why it has less detail
 */
export async function surfaceFrom({ points, level, near = false, closed = false, cancelled = () => false, onStep }) {
  boot() // a LiDAR scan comes here first, with no engine step before it
  resetRun()
  releaseIdleWorkers()
  onStep({ step: 'surface', fraction: 0 })
  const { count, pos, nrm, col } = points
  const fine = level.mesh > COARSE
  const stoppedByHand = (err) => cancelled() || err?.name === 'AbortError' || /cancelled/i.test(err?.message ?? '')
  const copy = () => ({ count, pos: pos.slice(), nrm: nrm.slice(), col: col?.slice() ?? null })
  const solve = async (depth, dense, share, near = 0) =>
    (
      await meshify(
        { dense, settings: { ...surfaceSettings(level, near), depth } },
        {
          onLog: (m, l) => core.log.log(m, l, 'Products'),
          onProgress: (d, t, _l, f) => onStep({ step: 'surface', fraction: share[0] + (share[1] - share[0]) * (f ?? (t ? d / t : 0)) }),
          transfer: [dense.pos.buffer, dense.nrm.buffer, ...(dense.col ? [dense.col.buffer] : [])],
        },
      )
    ).mesh
  // `near`: LiDAR points are few and even, so what was not seen can stay open from the start.
  let open = near
  let mesh = await solve(COARSE, copy(), fine ? [0, 0.15] : [0, 1], open ? NEAR : 0)
  const guessed = open ? null : guessedShare(mesh)
  if (!open) core.log.log(`Roundabout: ${Math.round(guessed * 100)}% of the coarse surface has no point near it, ${mesh.count} triangles`, 'info', 'Products')
  if (!open && (isTangled(mesh?.count ?? 0) || (!closed && isBalloon(mesh)))) {
    open = true
    mesh = await solve(COARSE, copy(), [0.15, 0.2], NEAR)
  }
  if (isTangled(mesh?.count ?? 0)) throw new ScanError('photos-disagree', `${mesh.count} triangles from ${count} points in a first, coarse surface`)
  // A finer surface can run out of memory. The one before it is still a good model.
  let detail = COARSE
  for (let depth = level.mesh; fine && depth > COARSE; depth--) {
    try {
      const finer = await solve(depth, copy(), [0.2, 1], open ? NEAR : 0)
      if (!finer?.nVerts) throw new Error('an empty surface')
      mesh = finer
      detail = depth
      break
    } catch (err) {
      if (stoppedByHand(err)) throw err
      core.log.log(`Roundabout: mesh detail ${depth} failed (${err?.message ?? err}), one step less`, 'warn', 'Products')
      resetRun()
      releaseIdleWorkers()
    }
  }
  if (!mesh?.nVerts) throw new ScanError('no-surface')
  return Object.assign(mesh, { open, guessed, eased: fine && detail < level.mesh ? 'the finest surface needed more memory' : null })
}

/** Photo texture for a mesh in the photos' own frame. → textured mesh, or null when it can't. */
export async function textureFrom({ mesh, card, memoryGb = null, onStep }) {
  const { recon, pipeline, compute } = core
  recon.importCloud({ nVerts: mesh.pos.length / 3, count: mesh.idx.length / 3, pos: mesh.pos.slice(), idx: mesh.idx.slice(), col: mesh.col?.slice() ?? null }, 'surface')
  const source = recon.clouds[recon.clouds.length - 1]
  // The surface shares the photos' frame, so the photos can color it.
  source.imported = false
  const stop = watch(pipeline.progressFraction, (f) => onStep({ step: 'texture', fraction: f }))
  onStep({ step: 'texture', fraction: 0 })
  try {
    const r = await pipeline.runTextureMesh({
      sourceId: source.id,
      settings: textureRunSettings(TEXTURE_PRESETS[card] ?? {}, {
        useGpu: compute.useGpu.value,
        memBudgetBytes: memory(memoryGb).memBudgetBytes,
      }),
      name: 'textured',
    })
    if (r?.cancelled) throw new ScanError('cancelled')
    const t = recon.clouds.find((x) => x.kind === 'mesh' && x.texture)
    if (!t) return null
    return {
      pos: t.pos,
      idx: t.idx,
      uv: t.uv,
      groups: t.texture.groups.map((g) => ({ page: g.page, start: g.start, count: g.count })),
      pages: t.texture.pages.map((p) => Uint8Array.from(pageBytes(t.texture.data, p))),
    }
  } finally {
    stop()
  }
}

export function cancelEngine() {
  if (!core) return
  core.pipeline.cancelRun()
  stopRun('cancelled')
}

export const engineBusy = computed(() => !!core?.pipeline.progressOpen.value)

// The running reconstruction as the 3D view draws it.
function snapshot({ cameras, points }) {
  return {
    eyes: [...cameras.values()].flatMap(({ R, t }) => [0, 1, 2].map((i) => -(R[0][i] * t[0] + R[1][i] * t[1] + R[2][i] * t[2]))),
    up: [0, 1, 2].map((i) => [...cameras.values()].reduce((n, c) => n - c.R[1][i], 0)),
    pos: Float32Array.from(points?.pos ?? []),
    col: points?.col ? toBytes(points.col) : null,
    placed: cameras.size,
  }
}

// How a photo bends straight lines, for drawing points into it. Enough for outlines.
function lens(K, image, lensOf) {
  const { dist, selfCal } = lensOf(image) ?? {}
  const sum = (k) => (dist?.fisheye ? 0 : (dist?.[k] ?? 0) + (selfCal?.[k] ?? 0))
  const { width, height } = image?.meta ?? {}
  return { fx: K.fx, fy: K.fy ?? K.fx, cx: K.cx, cy: K.cy, width: width || 2 * K.cx, height: height || 2 * K.cy, k1: sum('k1'), k2: sum('k2'), k3: sum('k3') }
}

// Plain copies: these go to our own worker and to the 3D view.
function cameraList(sparse, images) {
  const byId = new Map(images.map((i) => [i.uuid, i]))
  const names = new Map(images.map((i) => [i.uuid, i.name]))
  const lensOf = makeFrameModelResolver({ calibration: sparse.calibration ?? null, sensors: useSensorsStore().sensors })
  return [...sparse.cameras].map(([uuid, cam]) => {
    const R = cam.R.map((row) => [...row])
    const t = [...cam.t]
    return {
      uuid,
      name: names.get(uuid) ?? '',
      R,
      t,
      center: [0, 1, 2].map((i) => -(R[0][i] * t[0] + R[1][i] * t[1] + R[2][i] * t[2])),
      dir: [...R[2]],
      up: R[1].map((v) => -v),
      f: cam.K.fx,
      half: Math.min(cam.K.cx, cam.K.cy),
      lens: lens(cam.K, byId.get(uuid), lensOf),
    }
  })
}
