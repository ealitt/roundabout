// Writes sw.js into the build: every built file is kept, so the app opens offline.
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'

const worker = (name, files) => `// Built by scripts/vite-offline.mjs
const CACHE = ${JSON.stringify(name)}
const FILES = ${JSON.stringify(files)}
self.addEventListener('install', (e) => e.waitUntil(caches.open(CACHE).then((c) => c.addAll(FILES.map((f) => new Request(f, { cache: 'no-cache' }))))))
self.addEventListener('activate', (e) =>
  e.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k.startsWith('roundabout-') && k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  ),
)
// A new version takes over on the first screen, and only when no other tab could be building.
self.addEventListener('message', async (e) => {
  if (e.data !== 'update') return
  const tabs = await self.clients.matchAll({ type: 'window', includeUncontrolled: true })
  if (tabs.length === 1) self.skipWaiting()
})
// Threads need these headers. A host that can't send them, such as GitHub Pages, gets them here.
const isolated = (r) => {
  if (!r || r.status === 0) return r
  const headers = new Headers(r.headers)
  headers.set('Cross-Origin-Opener-Policy', 'same-origin')
  headers.set('Cross-Origin-Embedder-Policy', 'require-corp')
  return new Response(r.body, { status: r.status, statusText: r.statusText, headers })
}
self.addEventListener('fetch', (e) => {
  const url = new URL(e.request.url)
  if (e.request.method !== 'GET' || url.origin !== location.origin) return
  const key = e.request.mode === 'navigate' ? './index.html' : e.request
  e.respondWith(caches.open(CACHE).then(async (c) => isolated((await c.match(key, { ignoreSearch: true })) ?? (await fetch(e.request)))))
})
`

// Large and only for segmentation: these are kept once they were used, not before.
const OPTIONAL = /^ort\/|(words|sam)\.worker/

export function offlineCopy() {
  return {
    name: 'roundabout:offline',
    apply: 'build',
    generateBundle(_, bundle) {
      const files = Object.keys(bundle).filter((f) => !f.endsWith('.map') && !OPTIONAL.test(f))
      const hash = createHash('sha256').update(files.sort().join('\n'))
      // Built files carry a hash in their name. These don't, so their contents count.
      for (const f of ['index.html', 'public/icon.svg', 'public/manifest.webmanifest', 'scripts/vite-offline.mjs']) hash.update(readFileSync(new URL(`../${f}`, import.meta.url)))
      // The licenses travel with every build.
      const notices = ['LICENSE', 'THIRD_PARTY.md', 'src/wasm/third-party.json'].map((f) => `=== WebSfM ${f} ===\n${readFileSync(new URL(`../engine/${f}`, import.meta.url), 'utf8')}`)
      notices.unshift(`=== Roundabout LICENSE ===\n${readFileSync(new URL('../LICENSE', import.meta.url), 'utf8')}`)
      this.emitFile({ type: 'asset', fileName: 'notices.txt', source: notices.join('\n\n') })
      const list = ['./index.html', ...files.filter((f) => f !== 'index.html').map((f) => `./${f}`), './icon.svg', './manifest.webmanifest']
      this.emitFile({ type: 'asset', fileName: 'sw.js', source: worker(`roundabout-${hash.digest('hex').slice(0, 12)}`, list) })
    },
  }
}
