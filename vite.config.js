import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import { fileURLToPath } from 'node:url'
import { offlineCopy } from './scripts/vite-offline.mjs'
import { ortFiles } from './scripts/vite-ort.mjs'

// Threads need these two headers. A host that can't send them (GitHub Pages) still
// works: the engine then runs its slower steps on one thread.
const isolation = {
  'Cross-Origin-Opener-Policy': 'same-origin',
  'Cross-Origin-Embedder-Policy': 'require-corp',
}

const stub = (name) => fileURLToPath(new URL(`./src/engine/stubs/${name}`, import.meta.url))

// The engine's own model code is not used. Ours (src/segment) loads the real runtime.
const engineStubs = () => ({
  name: 'roundabout:engine-stubs',
  enforce: 'pre',
  resolveId: (id, from) => (id === 'onnxruntime-web/webgpu' && /[\/\\]engine[\/\\]src[\/\\]/.test(from ?? '') ? stub('absent.js') : null),
})

export default defineConfig(() => ({
  base: process.env.BASE_PATH || './',
  plugins: [vue(), engineStubs(), ortFiles(), offlineCopy()],
  worker: { format: 'es', plugins: () => [engineStubs()] },
  resolve: {
    alias: [
      { find: '@sqlite.org/sqlite-wasm', replacement: stub('absent.js') },
      { find: /^epsg-index\/all\.json/, replacement: stub('epsg.json') },
    ],
  },
  server: { headers: isolation, watch: { ignored: ['**/engine/**'] } },
  preview: { headers: isolation },
  build: { target: 'es2022', chunkSizeWarningLimit: 4000 },
  test: { include: ['tests/unit/**/*.test.js'] },
}))
