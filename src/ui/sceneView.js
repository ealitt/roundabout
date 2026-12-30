// The 3D view: a model on a cutting mat, or the points and cameras of a running build.
// Plain three.js, no Vue. Upright means z up here, as on a printer's bed.
import * as THREE from 'three'
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js'

const css = (name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim()
// light-dark() only resolves on a painted property, so read it back from one.
function themeColor(name) {
  const probe = document.createElement('i')
  probe.style.color = `var(${name})`
  document.body.append(probe)
  const c = getComputedStyle(probe).color
  probe.remove()
  return new THREE.Color(c || css(name))
}

/** A view in `host`, or null where the browser can't draw 3D. Building and exporting still work. */
export function openView(host) {
  try {
    return new SceneView(host)
  } catch (err) {
    console.warn('[view]', err)
    return null
  }
}
export const NO_VIEW = 'This browser can’t show 3D. You can still build and export. To see the model, turn on graphics acceleration in the browser’s settings, or try another browser.'

export class SceneView {
  constructor(host) {
    this.host = host
    this.renderer = new THREE.WebGLRenderer({ antialias: true, preserveDrawingBuffer: true })
    this.renderer.setPixelRatio(Math.min(2, devicePixelRatio))
    this.renderer.localClippingEnabled = true
    host.append(this.renderer.domElement)
    this.scene = new THREE.Scene()
    this.camera = new THREE.PerspectiveCamera(35, 1, 0.01, 1000)
    this.camera.up.set(0, 0, 1)
    this.controls = new OrbitControls(this.camera, this.renderer.domElement)
    this.controls.enableDamping = !matchMedia('(prefers-reduced-motion: reduce)').matches
    this.controls.addEventListener('change', () => this.draw())
    // Soft even light, as in a light tent, plus one lamp for shape.
    this.scene.add(new THREE.HemisphereLight(0xffffff, 0xb8c4c0, 2.1))
    this.lamp = new THREE.DirectionalLight(0xffffff, 1.7)
    this.scene.add(this.lamp, this.lamp.target)
    this.content = new THREE.Group()
    this.marks = new THREE.Group()
    this.scene.add(this.content, this.marks)
    this.resize = new ResizeObserver(() => this.fit())
    this.resize.observe(host)
    this.theme = matchMedia('(prefers-color-scheme: dark)')
    this.onTheme = () => this.paint()
    this.theme.addEventListener('change', this.onTheme)
    this.chosen = new MutationObserver(this.onTheme)
    this.chosen.observe(document.documentElement, { attributeFilter: ['data-theme'] })
    this.radius = 1
    this.paint()
    this.fit()
  }

  paint() {
    this.scene.background = themeColor('--stage')
    if (this.mat) this.setMat(this.matSize, this.matCell)
    this.draw()
  }
  fit() {
    const { clientWidth: w, clientHeight: h } = this.host
    if (!w || !h) return
    const was = this.camera.aspect
    this.renderer.setSize(w, h)
    this.camera.aspect = w / h
    this.camera.updateProjectionMatrix()
    // A turned phone or a very different window: show the whole model again.
    if (this.box && Math.abs(Math.log(this.camera.aspect / was)) > 0.3) this.frame(this.box)
    this.draw()
  }
  draw() {
    if (this.pending || this.gone) return
    this.pending = requestAnimationFrame(() => {
      this.pending = 0
      if (this.gone) return
      this.controls.update()
      this.lamp.position.copy(this.camera.position).add(new THREE.Vector3(this.radius, -this.radius * 0.4, this.radius * 2))
      this.lamp.target.position.copy(this.controls.target)
      this.renderer.render(this.scene, this.camera)
    })
  }
  clear(group = this.content) {
    for (const o of [...group.children]) {
      group.remove(o)
      o.traverse((c) => {
        c.geometry?.dispose()
        for (const m of [c.material].flat()) {
          m?.map?.dispose()
          m?.dispose?.()
        }
      })
    }
  }

  /** Look at a box from the front, slightly above. */
  frame({ min, max }, { keep = false } = {}) {
    const before = this.box ? this.radius : 0
    this.box = { min, max }
    const center = new THREE.Vector3(...min).add(new THREE.Vector3(...max)).multiplyScalar(0.5)
    this.radius = Math.max(1e-6, new THREE.Vector3(...max).sub(new THREE.Vector3(...min)).length() / 2)
    this.camera.near = this.radius / 100
    this.camera.far = this.radius * 100
    this.camera.updateProjectionMatrix()
    // Setting a size changes the numbers a lot: then the old view would be far off.
    if (!keep || before / this.radius > 1.6 || before / this.radius < 0.6) {
      const room = this.camera.aspect < 1 ? 1 / this.camera.aspect : 1
      this.controls.target.copy(center)
      this.camera.position.copy(center).add(new THREE.Vector3(-0.35, -1, 0.55).normalize().multiplyScalar(this.radius * 3.9 * room))
    }
    this.controls.minDistance = this.radius * 0.3
    this.controls.maxDistance = this.radius * 14
    this.draw()
  }

  /** The mat: a line every `cell`, a stronger one every five. */
  setMat(size, cell) {
    if (this.mat) {
      this.scene.remove(this.mat)
      this.clear(this.mat)
    }
    this.matSize = size
    this.matCell = cell
    this.mat = new THREE.Group()
    const half = Math.ceil(size / cell / 5) * 5 * cell
    const lines = (step) => {
      const p = []
      for (let v = -half; v <= half + cell / 2; v += step) p.push(-half, v, 0, half, v, 0, v, -half, 0, v, half, 0)
      return new THREE.BufferGeometry().setAttribute('position', new THREE.Float32BufferAttribute(p, 3))
    }
    const color = themeColor('--mat')
    const sheet = new THREE.Mesh(
      new THREE.PlaneGeometry(2 * half, 2 * half),
      new THREE.MeshBasicMaterial({ color, transparent: true, opacity: 0.13, depthWrite: false, side: THREE.DoubleSide }),
    )
    sheet.position.z = -half * 0.002
    this.mat.add(
      sheet,
      new THREE.LineSegments(lines(cell), new THREE.LineBasicMaterial({ color, transparent: true, opacity: 0.22 })),
      new THREE.LineSegments(lines(cell * 5), new THREE.LineBasicMaterial({ color, transparent: true, opacity: 0.6 })),
    )
    this.scene.add(this.mat)
    this.draw()
  }

  /** Show a finished model. `color`: photo color, or plain clay to judge the shape. */
  setModel({ solid, textured, caps }, pages, { color = true } = {}) {
    this.clear()
    this.clear(this.marks)
    this.pickable = []
    const geometry = (m) => {
      const g = new THREE.BufferGeometry()
      g.setAttribute('position', new THREE.BufferAttribute(Float32Array.from(m.pos), 3))
      g.setIndex(new THREE.BufferAttribute(m.idx, 1))
      return g
    }
    const add = (g, material) => {
      const mesh = new THREE.Mesh(g, material)
      this.content.add(mesh)
      this.pickable.push(mesh)
      return mesh
    }
    if (color && textured && pages.length) {
      const g = geometry(textured)
      g.setAttribute('uv', new THREE.BufferAttribute(textured.uv, 2))
      const materials = pages.map((bytes) => {
        const material = new THREE.MeshBasicMaterial({ side: THREE.DoubleSide })
        createImageBitmap(new Blob([bytes], { type: 'image/jpeg' })).then((bitmap) => {
          const map = new THREE.Texture(bitmap)
          map.colorSpace = THREE.SRGBColorSpace
          map.flipY = false
          map.anisotropy = 4
          map.needsUpdate = true
          material.map = map
          material.needsUpdate = true
          this.draw()
        })
        return material
      })
      for (const group of textured.groups) g.addGroup(group.start * 3, group.count * 3, group.page)
      add(g, materials)
      if (caps?.idx.length) add(this.colored(geometry(caps), caps.col), new THREE.MeshBasicMaterial({ vertexColors: !!caps.col, side: THREE.DoubleSide }))
    } else {
      const g = geometry(solid)
      g.computeVertexNormals()
      if (color && solid.col) add(this.colored(g, solid.col), new THREE.MeshLambertMaterial({ vertexColors: true, side: THREE.DoubleSide }))
      else add(g, new THREE.MeshStandardMaterial({ color: 0xb9b4a8, roughness: 0.85, side: THREE.DoubleSide }))
    }
    this.content.quaternion.identity()
    this.draw()
  }
  colored(g, col) {
    const c = new Float32Array(col.length)
    const t = new THREE.Color()
    for (let i = 0; i < col.length; i += 3) {
      t.setRGB(col[i] / 255, col[i + 1] / 255, col[i + 2] / 255, THREE.SRGBColorSpace)
      c.set([t.r, t.g, t.b], i)
    }
    return g.setAttribute('color', new THREE.BufferAttribute(c, 3))
  }

  /** Show the crop while it is being set, without recutting the model. */
  setCrop(box) {
    const planes = box
      ? [0, 1, 2].flatMap((a) => {
          const n = new THREE.Vector3().setComponent(a, 1)
          return [new THREE.Plane(n.clone(), -box.min[a]), new THREE.Plane(n.clone().negate(), box.max[a])]
        })
      : []
    for (const m of this.pickable ?? []) for (const x of [m.material].flat()) {
      x.clippingPlanes = planes
      x.needsUpdate = true
    }
    if (this.cropBox) {
      this.scene.remove(this.cropBox)
      this.cropBox.geometry.dispose()
      this.cropBox = null
    }
    if (box) {
      this.cropBox = new THREE.Box3Helper(new THREE.Box3(new THREE.Vector3(...box.min), new THREE.Vector3(...box.max)), themeColor('--mark'))
      this.scene.add(this.cropBox)
    }
    this.draw()
  }

  /** Points and camera positions of a running build. */
  setLive({ eyes, up, pos, col }) {
    this.clear()
    if (!pos.length && !eyes.length) return
    const at = (list) => new THREE.BufferGeometry().setAttribute('position', new THREE.Float32BufferAttribute(list, 3))
    const cloud = at(pos)
    if (col) this.colored(cloud, col)
    const ring = at(eyes)
    this.content.add(
      new THREE.Points(cloud, new THREE.PointsMaterial({ size: 2.5, sizeAttenuation: false, vertexColors: !!col, color: col ? 0xffffff : 0x7d8c89 })),
      new THREE.Points(ring, new THREE.PointsMaterial({ size: 9, sizeAttenuation: false, color: themeColor('--mark') })),
    )
    const lift = new THREE.Vector3(...up)
    if (lift.lengthSq() > 0) this.content.quaternion.setFromUnitVectors(lift.normalize(), new THREE.Vector3(0, 0, 1))
    this.content.updateMatrixWorld(true)
    const box = new THREE.Box3().setFromBufferAttribute(ring.attributes.position)
    if (!box.isEmpty()) {
      box.applyMatrix4(this.content.matrixWorld)
      this.frame({ min: box.min.toArray(), max: box.max.toArray() })
    }
  }

  /** The point on the model under the pointer, or null. */
  pick(event) {
    const r = this.renderer.domElement.getBoundingClientRect()
    const at = new THREE.Vector2(((event.clientX - r.left) / r.width) * 2 - 1, 1 - ((event.clientY - r.top) / r.height) * 2)
    const ray = new THREE.Raycaster()
    ray.setFromCamera(at, this.camera)
    return ray.intersectObjects(this.pickable ?? [], false)[0]?.point.toArray() ?? null
  }
  /** Two points being measured, with the line between them. */
  setMarks(points) {
    this.clear(this.marks)
    const color = themeColor('--mark')
    for (const p of points) {
      const dot = new THREE.Mesh(new THREE.SphereGeometry(this.radius * 0.018, 20, 14), new THREE.MeshBasicMaterial({ color, depthTest: false }))
      dot.renderOrder = 3
      dot.position.set(...p)
      this.marks.add(dot)
    }
    if (points.length === 2) {
      const line = new THREE.Line(
        new THREE.BufferGeometry().setFromPoints(points.map((p) => new THREE.Vector3(...p))),
        new THREE.LineBasicMaterial({ color, depthTest: false }),
      )
      line.renderOrder = 2
      this.marks.add(line)
    }
    this.draw()
  }
  /** Turn the view by keyboard. */
  nudge(dx, dy) {
    const offset = this.camera.position.clone().sub(this.controls.target)
    const s = new THREE.Spherical().setFromVector3(new THREE.Vector3(offset.x, offset.z, -offset.y))
    s.theta += dx
    s.phi = Math.min(Math.PI - 0.05, Math.max(0.05, s.phi + dy))
    const v = new THREE.Vector3().setFromSpherical(s)
    this.camera.position.copy(this.controls.target).add(new THREE.Vector3(v.x, -v.z, v.y))
    this.draw()
  }
  picture() {
    this.renderer.render(this.scene, this.camera)
    return this.renderer.domElement.toDataURL('image/png')
  }
  dispose() {
    this.gone = true
    this.resize.disconnect()
    this.theme.removeEventListener('change', this.onTheme)
    this.chosen.disconnect()
    this.controls.dispose()
    this.clear()
    this.clear(this.marks)
    this.renderer.dispose()
    this.renderer.domElement.remove()
  }
}

/** A round mat square for a model this big: 1, 2, 5, 10, 20 … */
export function matCell(extent) {
  const raw = extent / 12
  const p = 10 ** Math.floor(Math.log10(raw))
  return [1, 2, 5, 10].map((k) => k * p).find((v) => v >= raw)
}
