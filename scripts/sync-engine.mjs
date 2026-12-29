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
    file: 'core/i18n/index.js',
    why: 'The interface has its own words, so the German catalogue (555 KB) stays out.',
    find: "const LOADERS = { de: () => import('./de/index.js') }",
    replace: 'const LOADERS = {}',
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
    if (!text.includes(p.find)) throw new Error(`Patch no longer fits ${p.file}: ${p.why}`)
    text = text.replace(p.find, p.replace)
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
  if (extname(file) === '.js') writeFileSync(to, patched(file, readFileSync(file, 'utf8')))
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
