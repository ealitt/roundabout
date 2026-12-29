import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import { fileURLToPath } from 'node:url'
import { offlineCopy } from './scripts/vite-offline.mjs'

// Threads need these two headers. A host that can't send them (GitHub Pages) still
// works: the engine then runs its slower steps on one thread.
const isolation = {
  'Cross-Origin-Opener-Policy': 'same-origin',
  'Cross-Origin-Embedder-Policy': 'require-corp',
}

const stub = (name) => fileURLToPath(new URL(`./src/engine/stubs/${name}`, import.meta.url))

export default defineConfig(() => ({
  base: process.env.BASE_PATH || './',
  plugins: [vue(), offlineCopy()],
  worker: { format: 'es' },
  resolve: {
    alias: [
      { find: 'onnxruntime-web/webgpu', replacement: stub('absent.js') },
      { find: '@sqlite.org/sqlite-wasm', replacement: stub('absent.js') },
      { find: /^epsg-index\/all\.json/, replacement: stub('epsg.json') },
    ],
  },
  server: { headers: isolation, watch: { ignored: ['**/engine/**'] } },
  preview: { headers: isolation },
  build: { target: 'es2022', chunkSizeWarningLimit: 4000 },
  test: { include: ['tests/unit/**/*.test.js'] },
}))
