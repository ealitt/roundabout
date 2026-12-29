// GLB and USDZ through three.js. Both use metres with y up.
import * as THREE from 'three'

export async function toScene(id, { solid, textured, caps, units }, pages) {
  const scene = new THREE.Scene()
  const root = new THREE.Group()
  root.name = 'Scan'
  root.rotation.x = -Math.PI / 2
  // Without a real size, the longest side becomes 10 cm, so viewers show something sensible.
  const box = new THREE.Box3().setFromArray(solid.pos)
  root.scale.setScalar(units === 'mm' ? 0.001 : 0.1 / Math.max(...box.getSize(new THREE.Vector3()).toArray()))
  scene.add(root)
  const geometry = (pos, idx) => {
    const g = new THREE.BufferGeometry()
    g.setAttribute('position', new THREE.BufferAttribute(Float32Array.from(pos), 3))
    g.setIndex(new THREE.BufferAttribute(idx, 1))
    return g
  }
  const coloured = (m) => {
    const g = geometry(m.pos, m.idx)
    if (m.col) {
      const c = new THREE.Color()
      const out = new Float32Array(m.col.length)
      for (let i = 0; i < out.length; i += 3) out.set(c.setRGB(m.col[i] / 255, m.col[i + 1] / 255, m.col[i + 2] / 255, THREE.SRGBColorSpace).toArray(), i)
      g.setAttribute('color', new THREE.BufferAttribute(out, 3))
    }
    g.computeVertexNormals()
    return new THREE.Mesh(g, new THREE.MeshStandardMaterial({ vertexColors: !!m.col, roughness: 1, metalness: 0 }))
  }
  if (textured && pages.length) {
    for (const group of textured.groups) {
      const map = await pageTexture(pages[group.page])
      const g = geometry(textured.pos, textured.idx.slice(group.start * 3, (group.start + group.count) * 3))
      g.setAttribute('uv', new THREE.BufferAttribute(textured.uv, 2))
      g.computeVertexNormals()
      root.add(new THREE.Mesh(id === 'usdz' ? compact(g) : g, new THREE.MeshStandardMaterial({ map, roughness: 1, metalness: 0 })))
    }
    if (caps?.idx.length) root.add(coloured(caps))
  } else root.add(coloured(solid))
  scene.updateMatrixWorld(true)
  if (id === 'glb') {
    const { GLTFExporter } = await import('three/examples/jsm/exporters/GLTFExporter.js')
    return new Uint8Array(await new GLTFExporter().parseAsync(scene, { binary: true }))
  }
  const { USDZExporter } = await import('three/examples/jsm/exporters/USDZExporter.js')
  return new Uint8Array(await new USDZExporter().parseAsync(scene, { quickLookCompatible: true }))
}

async function pageTexture(bytes) {
  const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/jpeg' }))
  const canvas = document.createElement('canvas')
  canvas.width = bitmap.width
  canvas.height = bitmap.height
  canvas.getContext('2d').drawImage(bitmap, 0, 0)
  const map = new THREE.CanvasTexture(canvas)
  map.colorSpace = THREE.SRGBColorSpace
  map.flipY = false
  map.userData.mimeType = 'image/jpeg'
  return map
}

// Only the vertices a page uses: USDZ writes each mesh in full.
function compact(g) {
  const index = g.index.array
  const map = new Map()
  const idx = new Uint32Array(index.length)
  index.forEach((v, i) => {
    if (!map.has(v)) map.set(v, map.size)
    idx[i] = map.get(v)
  })
  const out = new THREE.BufferGeometry()
  for (const [name, a] of Object.entries(g.attributes)) {
    const arr = new Float32Array(map.size * a.itemSize)
    for (const [from, to] of map) for (let k = 0; k < a.itemSize; k++) arr[to * a.itemSize + k] = a.array[from * a.itemSize + k]
    out.setAttribute(name, new THREE.BufferAttribute(arr, a.itemSize))
  }
  return out.setIndex(new THREE.BufferAttribute(idx, 1))
}
