// Runs only the geometry steps on a saved point cloud, in seconds and without a browser.
// For tuning src/geometry: node scripts/finish-offline.mjs <cloud.json> <quality> <out.stl> [height mm]
// tests/browser/engine.html makes the cloud (window.result after reconstructPhotos).
import { readFileSync, writeFileSync } from 'node:fs'
import init from '../engine/src/wasm/mesh/mesh.js'
import { makeMeshOps } from '../engine/src/workers/ops/mesh.js'
import { closeObject, prepareObject } from '../src/geometry/finish.js'
import { finished, NO_EDITS } from '../src/geometry/model.js'
import { getQuality } from '../src/engine/quality.js'
import { surfaceSettings } from '../src/engine/surface.js'
import { toStl } from '../src/export/formats.js'

const [file, quality = 'preview', out, mm] = process.argv.slice(2)
await init({ module_or_path: readFileSync(new URL('../engine/src/wasm/mesh/mesh_bg.wasm', import.meta.url)) })
const saved = JSON.parse(readFileSync(file, 'utf8'))
const read = (text, Type) => {
  const b = Buffer.from(text, 'base64')
  return new Type(b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength))
}
const types = { Float64Array, Float32Array, Uint8Array, Uint8ClampedArray }
const pos = read(saved.pos, types[saved.types[0]])
const cloud = { pos, count: pos.length / 3, nrm: read(saved.nrm, types[saved.types[1]]), col: read(saved.col, types[saved.types[2]]) }
let t = performance.now()
const lap = (name) => {
  console.log(name, `${Math.round(performance.now() - t)} ms`)
  t = performance.now()
}
const ready = prepareObject({ cloud, cameras: saved.cameras, focus: saved.focus })
lap('prepare')
console.log(ready.report, { gap: ready.gap, height: ready.height, points: ready.points.count })
const { result } = await makeMeshOps().meshify([{ dense: ready.points, settings: surfaceSettings(getQuality(quality)) }], { emit: (kind, args) => kind === 'log' && console.log('  ', args[0]) })
lap('surface')
const solid = closeObject({ mesh: result.mesh, base: ready.report.base })
lap('close')
const model = { solid, textured: null, edits: NO_EDITS() }
if (mm) model.edits.mmPerUnit = Number(mm) / finished(model).check.size[2]
const r = finished(model)
console.log(r.check)
if (out) writeFileSync(out, toStl(r.solid))
