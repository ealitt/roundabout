// One entry for every file the app can write: the interface and agents both use it.
import { finished } from '../geometry/model.js'
import { fileName, to3mf, toObj, toStl } from './formats.js'

export const FORMATS = [
  { id: '3mf', label: '3MF', use: 'Best for 3D printing, keeps the size', ext: '3mf', type: 'model/3mf' },
  { id: 'stl', label: 'STL', use: 'Any slicer', ext: 'stl', type: 'model/stl' },
  { id: 'obj', label: 'OBJ', use: 'With colour, zipped', ext: 'zip', type: 'application/zip' },
  { id: 'glb', label: 'GLB', use: 'Web and Blender', ext: 'glb', type: 'model/gltf-binary' },
  { id: 'usdz', label: 'USDZ', use: 'iPhone and Mac', ext: 'usdz', type: 'model/vnd.usdz+zip' },
]

/** → { bytes, name, type, units, triangles, closed } */
export async function exportModel({ model, pages }, id, title = 'scan') {
  const format = FORMATS.find((f) => f.id === id)
  if (!format) throw new Error(`Format must be one of ${FORMATS.map((f) => f.id).join(', ')}`)
  const m = finished(model, { withTexture: id !== 'stl' && id !== '3mf' })
  if (!m.solid) throw new Error('The crop leaves nothing to export')
  const name = fileName(title)
  let bytes
  if (id === 'stl') bytes = toStl(m.solid)
  else if (id === '3mf') bytes = to3mf(m.solid, title)
  else if (id === 'obj') bytes = toObj(m, pages, name)
  else bytes = await (await import('./scene.js')).toScene(id, m, pages)
  return { bytes, name: `${name}.${format.ext}`, type: format.type, units: m.units, triangles: m.check.triangles, closed: m.check.closed }
}
