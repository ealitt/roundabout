#!/usr/bin/env node
// Rebuilds engine/ from the pinned WebSfM commit: only the files src/engine/ reaches.
// Never edit engine/ by hand. Changes we need live in PATCHES below, so they survive a sync.
//
//   node scripts/sync-engine.mjs                 download the pinned commit
//   node scripts/sync-engine.mjs --from <folder> use an unpacked copy of WebSfM
import { execFileSync } from 'node:child_process'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, extname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const REPO = 'felixdahle/websfm'
const COMMIT = '14833409a09e9b10ea0c3a163c0e479cfbd6893a'
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const out = join(root, 'engine')

// What our own code imports from the engine. Everything they reach comes along.
const ENTRIES = [
  'core/sfm/relativePlacement.js',
  'stores/useProjectsStore.js',
  'stores/useImagesStore.js',
  'stores/useSensorsStore.js',
  'stores/useMatchesStore.js',
  'stores/useReconstructionStore.js',
  'stores/usePosesStore.js',
  'stores/useGcpsStore.js',
  'stores/useExternalStore.js',
  'stores/useFootprintsStore.js',
  'stores/useLogStore.js',
  'stores/useMeasurementsStore.js',
  'stores/useScaleBarsStore.js',
  'stores/projectStores.js',
  'composables/usePipeline.js',
  'composables/useComputeSettings.js',
  'composables/useLog.js',
  'core/runSettings.js',
  'core/io/videoFrames.js',
  'utils/videoSource.js',
  'utils/installCoreIo.js',
  'utils/persistence.js',
]

// Text replacements, checked: a sync fails if upstream changed under one of them.
const PATCHES = [
  {
    file: 'workers/gpu/device.js',
    why: 'A graphics card that never answers is given up after a while (src/engine/watch.js).',
    find: "let devicePromise = null",
    replace: "import { cardIsSilent, heed, watchDevice } from '../../../../src/engine/watch.js'\n\nlet devicePromise = null",
  },
  {
    file: 'workers/gpu/device.js',
    why: 'As above.',
    find: "  if (!isGpuAvailable()) return Promise.resolve(null)",
    replace: "  if (!isGpuAvailable() || cardIsSilent()) return Promise.resolve(null)",
  },
  {
    file: 'workers/gpu/device.js',
    why: 'As above.',
    find: "const adapter = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' })",
    replace: "const adapter = await heed(navigator.gpu.requestAdapter({ powerPreference: 'high-performance' }))",
  },
  {
    file: 'workers/gpu/device.js',
    why: 'As above.',
    find: "const device = await adapter.requestDevice({ requiredLimits })",
    replace: "const device = watchDevice(await heed(adapter.requestDevice({ requiredLimits })))",
  },
  {
    file: 'stores/matching/matchAll.js',
    why: 'Which photos to compare is settled on their largest features (src/engine/sparse/shortlist.js).',
    find: "import { descriptorLoader, selectRetrievalPairs } from './retrievalRun.js'",
    replace: "import { shortlistPairs } from '../../../../src/engine/sparse/shortlist.js'",
  },
  {
    file: 'stores/matching/matchAll.js',
    why: 'As above.',
    find: `      return selectRetrievalPairs(ready, {
        neighbors: k,
        extra,
        loadDescriptors: descriptorLoader({
          projectId: projects.currentProjectId,
          persisting: projects.isPersisting,
        }),`,
    replace: `      return shortlistPairs(ready, {
        neighbors: k,
        projectId: projects.currentProjectId,
        persisting: projects.isPersisting,`,
  },
  {
    file: 'core/sfm/singleModel.js',
    why: 'The model grows on our own schedule (src/engine/sparse): votes, points from all views, full solves until settled.',
    find: "import { registerImages } from './register.js'",
    replace: "import { growModel as registerImages } from '../../../../src/engine/sparse/grow.js'",
  },
  {
    file: 'workers/ops/depthMapFinish.js',
    why: 'Background glued to the outline of the object is taken off by its color.',
    find: `  await yieldNow()
  const displayBlob`,
    replace: `  const halo = trimHalo(dm.depth, rgb, dm.width, dm.height)
  emit('log', [\`Depth maps: \${img.name} — \${halo} px of background taken off the outline\`, 'debug', 'Dense'])
  await yieldNow()
  const displayBlob`,
  },
  {
    file: 'workers/ops/depthMapFinish.js',
    why: 'As above.',
    find: "import { costStats } from",
    replace: "import { trimHalo } from '../../../../src/engine/halo.js'\nimport { costStats } from",
  },
  {
    file: 'core/i18n/index.js',
    why: 'The interface has its own words, so the German catalogue (555 KB) stays out.',
    find: "const LOADERS = { de: () => import('./de/index.js') }",
    replace: 'const LOADERS = {}',
  },
  {
    file: 'core/dense/depthMap.js',
    why: 'Depth on the processor runs in our own kernel (wasm/kernels), several times faster.',
    find: "import { computeDepthMap, planeCosts } from '../sfm/reconstruction.js'",
    replace:
      "import { planeCosts } from '../sfm/reconstruction.js'\nimport { computeDepthMap } from '../../../../src/engine/kernels/depth.js'",
  },
  {
    file: 'core/dense/depthMap.js',
    why: 'The same for the pass with planar priors.',
    find: '      perturbStart: DENSE_TUNING.priorPerturbStart,',
    replace: '      perturbStart: DENSE_TUNING.priorPerturbStart,\n      box: region,\n      cam: refCamScaled,',
  },
  {
    file: 'core/dense/depthMap.js',
    why: 'And for the pass that compares depth between photos.',
    find: '      perturbStart: DENSE_TUNING.geomPerturbStart,',
    replace: '      perturbStart: DENSE_TUNING.geomPerturbStart,\n      box: region,\n      cam: { R: ref.cam.R, t: ref.cam.t },',
  },
  {
    file: 'workers/gpu/depthMapGpu.js',
    why: 'The graphics card skips those pixels too.',
    find: "import { ensureDevice, lossDetail, lossDetailSoon } from './device.js'",
    replace:
      "import { ensureDevice, lossDetail, lossDetailSoon } from './device.js'\nimport { skipOutside } from '../../../../src/engine/kernels/depth.js'",
  },
  {
    file: 'workers/gpu/depthMapGpu.js',
    why: 'See above.',
    find: '    return await depthMapOnDevice(state, (r) => (owned.push(r), r), scopes, refGray, refW, refH, refK, sources, opts)',
    replace:
      '    const seedDepth = skipOutside(opts.seedDepth, refW, refH, refK, opts.cam, opts.box)\n' +
      '    return await depthMapOnDevice(state, (r) => (owned.push(r), r), scopes, refGray, refW, refH, refK, sources, { ...opts, seedDepth })',
  },
  {
    file: 'workers/gpu/patchmatch.wgsl',
    why: 'The window around a pixel is prepared once, not once per plane and photo.',
    from: '// ZNCC cost of plane (depth at (u,v), normal n) against source `si`.',
    to: '// Any of the four source-mask texels a bilinear sample',
    with: 'src/engine/kernels/planeCost.wgsl',
  },
  {
    file: 'workers/gpu/patchmatch.wgsl',
    why: 'See above, and the skipped pixels: a starting depth below 0.',
    find: '  let i = v * params.refW + u;\n\n  if (ctrl.mode == 0u) {',
    replace:
      '  let i = v * params.refW + u;\n' +
      '  if (params.hasSeed == 1u && seedDepth[i] < 0.0) {\n' +
      '    if (ctrl.mode == 0u) {\n' +
      '      state[i] = vec4<f32>(0.0, 0.0, 0.0, -1.0);\n' +
      '      costBuf[i] = 2.0;\n' +
      '      if (params.acmh == 1u) { selView[i] = 0xFFFFFFFFu; }\n' +
      '    }\n' +
      '    return;\n' +
      '  }\n' +
      '  prepareWindow(u, v);\n\n' +
      '  if (ctrl.mode == 0u) {',
  },
  {
    file: 'core/dense/depthMap.js',
    why: 'The kernel skips pixels whose view never crosses the object.',
    find: '        perturbStart: perturbStarts[li],',
    replace: '        perturbStart: perturbStarts[li],\n        box: region,\n        cam: refCamScaled,',
  },
  {
    file: 'core/features/bruteforce.js',
    why: 'Descriptors stored as bytes are compared as bytes, with the same matches in a third of the time.',
    find: '  await ensureWasm()\n  const raw = match_descriptors(',
    replace: '  const raw = (await matchBytes(descA, descB, { dim, ratioThreshold, crossCheck })) ?? (await ensureWasm(), match_descriptors)(',
  },
  {
    file: 'core/features/bruteforce.js',
    why: 'See above.',
    find: "import { descriptorsAsFloat } from './siftDescriptors.js'",
    replace: "import { descriptorsAsFloat } from './siftDescriptors.js'\nimport { matchBytes } from '../../../../src/engine/kernels/matching.js'",
  },
  {
    file: 'core/features/sift.js',
    why: 'Keypoints on the graphics card where that is faster (src/engine/sift).',
    find: 'export async function detectSift(data, width, height, options = {}) {',
    replace:
      'export async function detectSift(data, width, height, options = {}) {\n' +
      '  return (await siftOnGpu(data, width, height, { subpixel: SIFT_TUNING.siftSubpixel, ...options }, detectOnCpu)) ?? detectOnCpu(data, width, height, options)\n' +
      '}\n\n' +
      'async function detectOnCpu(data, width, height, options = {}) {',
  },
  {
    file: 'core/features/sift.js',
    why: 'See above.',
    find: "import { SIFT_TUNING } from '../tuning.js'",
    replace: "import { SIFT_TUNING } from '../tuning.js'\nimport { siftOnGpu } from '../../../../src/engine/sift/siftGpu.js'",
  },
  {
    file: 'core/tuning.js',
    why: 'One map per worker instead of one map over all cores: no waiting between threads.',
    find: '  cpuDepthThreads: true,',
    replace: '  cpuDepthThreads: false,',
  },
  {
    file: 'workers/computeClient.js',
    why: 'The page sits idle during a build, so a small computer lends every core; a big one more than eight.',
    find: 'Math.max(1, Math.min(8, (navigator.hardwareConcurrency || 4) - 1))',
    replace: 'poolLimit(navigator.hardwareConcurrency || 4)',
  },
  {
    file: 'workers/computeClient.js',
    why: 'See above.',
    find: 'export const MAX_POOL_SIZE =',
    replace: 'const poolLimit = (cores) => Math.max(1, cores <= 4 ? cores : Math.min(14, cores - 1))\nexport const MAX_POOL_SIZE =',
  },
]

const args = process.argv.slice(2)
const from = args.includes('--from') ? resolve(args[args.indexOf('--from') + 1]) : null

async function fetchUpstream() {
  if (from) return from
  const dir = mkdtempSync(join(tmpdir(), 'websfm-'))
  const res = await fetch(`https://codeload.github.com/${REPO}/tar.gz/${COMMIT}`)
  if (!res.ok) throw new Error(`Could not download WebSfM (${res.status})`)
  writeFileSync(join(dir, 'src.tgz'), Buffer.from(await res.arrayBuffer()))
  execFileSync('tar', ['xzf', 'src.tgz', '--strip-components=1'], { cwd: dir })
  return dir
}

const up = await fetchUpstream()
const src = join(up, 'src')
const seen = new Set()
const queue = ENTRIES.map((e) => join(src, e))
const packages = new Set()
const SPEC = /(?:\bfrom\s*|\bimport\s*\(\s*|\bimport\s+|new\s+URL\(\s*)(['"])([^'"\n]+)\1/g

const patched = (file, text) => {
  for (const p of PATCHES.filter((p) => join(src, p.file) === file)) {
    // Either `find` → `replace`, or everything from `from` up to `to` → our own file `with`.
    const a = text.indexOf(p.find ?? p.from)
    const b = p.find ? a + p.find.length : text.indexOf(p.to, a)
    if (a < 0 || b < 0) throw new Error(`Patch no longer fits ${p.file}: ${p.why}`)
    text = text.slice(0, a) + (p.replace ?? readFileSync(join(root, p.with), 'utf8')) + text.slice(b)
  }
  return text
}
const locate = (base, spec) => {
  const p = spec.startsWith('/src/') ? join(up, spec) : resolve(dirname(base), spec)
  return [p, `${p}.js`, `${p}.ts`, join(p, 'index.js')].find((f) => existsSync(f) && statSync(f).isFile())
}

while (queue.length) {
  const file = queue.pop()
  if (seen.has(file)) continue
  seen.add(file)
  if (!['.js', '.ts', '.mjs'].includes(extname(file))) continue
  const text = patched(file, readFileSync(file, 'utf8')).replace(/^\s*\/\/.*$/gm, '')
  for (const [, , raw] of text.matchAll(SPEC)) {
    const spec = raw.split('?')[0]
    // Our own code, reached by a patch.
    if (spec.includes('/../src/engine/')) continue
    if (/^[./]/.test(spec)) {
      // wasm-bindgen-rayon's helper imports its own package folder.
      const hit = locate(file, spec)
      if (hit) queue.push(hit)
      else if (spec !== '../../..') console.warn(`  not found: ${spec} in ${relative(src, file)}`)
    } else if (/\.wasm$/.test(spec)) {
      // wasm-bindgen names its module without "./".
      const hit = locate(file, `./${spec}`)
      if (!hit) throw new Error(`Missing ${spec} beside ${relative(src, file)}`)
      queue.push(hit)
    } else if (/^[@a-z][\w@./-]*$/i.test(spec)) packages.add(spec.split('/').slice(0, spec[0] === '@' ? 2 : 1).join('/'))
  }
}

// The threaded module's helper imports its own folder, which its package.json resolves.
for (const file of [...seen]) {
  const m = /^(.*\/src\/wasm\/[^/]+)\//.exec(file)
  if (m && existsSync(join(m[1], 'package.json'))) seen.add(join(m[1], 'package.json'))
}

rmSync(out, { recursive: true, force: true })
let bytes = 0
for (const file of [...seen].sort()) {
  const rel = relative(up, file)
  const to = join(out, rel)
  mkdirSync(dirname(to), { recursive: true })
  if (['.js', '.wgsl'].includes(extname(file))) writeFileSync(to, patched(file, readFileSync(file, 'utf8')))
  else cpSync(file, to)
  bytes += statSync(to).size
}
// The license and every notice travel with the code.
for (const f of ['LICENSE', 'THIRD_PARTY.md', 'licenses']) if (existsSync(join(up, f))) cpSync(join(up, f), join(out, f), { recursive: true })
if (existsSync(join(src, 'wasm/third-party.json'))) cpSync(join(src, 'wasm/third-party.json'), join(out, 'src/wasm/third-party.json'))
const { name, version, license } = JSON.parse(readFileSync(join(up, 'package.json'), 'utf8'))
writeFileSync(join(out, 'package.json'), JSON.stringify({ name, version, license, private: true, type: 'module' }, null, 2) + '\n')
writeFileSync(
  join(out, 'README.md'),
  `# WebSfM engine (copied)\n\nCopied from https://github.com/${REPO} at commit \`${COMMIT}\` (version ${version}, ${license} license, Felix Dahle).\nDo not edit these files. Run \`npm run sync-engine\` to rebuild them; our changes are listed in \`scripts/sync-engine.mjs\`.\n\n${seen.size} files.\n`,
)
console.log(`engine/: ${seen.size} files, ${(bytes / 1e6).toFixed(1)} MB. Packages it uses: ${[...packages].sort().join(', ')}`)
