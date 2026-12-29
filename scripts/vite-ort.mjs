// Serves ONNX Runtime's own files (15 MB, or 28 MB with a graphics card; loaded only for segmentation) next to the app.
import { createReadStream, readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const FILES = ['ort-wasm-simd-threaded.mjs', 'ort-wasm-simd-threaded.wasm', 'ort-wasm-simd-threaded.asyncify.mjs', 'ort-wasm-simd-threaded.asyncify.wasm']
const at = (f) => fileURLToPath(new URL(`../node_modules/onnxruntime-web/dist/${f}`, import.meta.url))

export function ortFiles() {
  return {
    name: 'roundabout:ort',
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        const f = FILES.find((name) => new URL(req.url, 'http://x').pathname.endsWith(`/ort/${name}`))
        if (!f) return next()
        res.setHeader('Content-Type', f.endsWith('.wasm') ? 'application/wasm' : 'text/javascript')
        res.setHeader('Cross-Origin-Embedder-Policy', 'require-corp')
        res.setHeader('Cross-Origin-Resource-Policy', 'same-origin')
        createReadStream(at(f)).pipe(res)
      })
    },
    generateBundle: { order: 'post', handler(_, bundle) {
      // Vite adds a second copy of each .wasm, because the packages name it. wasmPaths wins.
      for (const f of Object.keys(bundle)) if (/assets\/ort-wasm.*\.wasm$/.test(f)) delete bundle[f]
      for (const f of FILES) this.emitFile({ type: 'asset', fileName: `ort/${f}`, source: readFileSync(at(f)) })
    } },
  }
}
