// Files a printer, a slicer or another 3D app can open. Every one starts from finished().
import { strToU8, zipSync } from 'fflate'

/** Binary STL. STL has no units; slicers read the numbers as millimetres. */
export function toStl({ pos, idx }) {
  const n = idx.length / 3
  const buffer = new ArrayBuffer(84 + n * 50)
  const view = new DataView(buffer)
  view.setUint32(80, n, true)
  let o = 84
  for (let t = 0; t < idx.length; t += 3) {
    const [a, b, c] = [idx[t] * 3, idx[t + 1] * 3, idx[t + 2] * 3]
    const u = [pos[b] - pos[a], pos[b + 1] - pos[a + 1], pos[b + 2] - pos[a + 2]]
    const v = [pos[c] - pos[a], pos[c + 1] - pos[a + 1], pos[c + 2] - pos[a + 2]]
    const n3 = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
    const l = Math.hypot(...n3) || 1
    for (const x of n3) {
      view.setFloat32(o, x / l, true)
      o += 4
    }
    for (const i of [a, b, c]) {
      for (let k = 0; k < 3; k++) {
        view.setFloat32(o, pos[i + k], true)
        o += 4
      }
    }
    o += 2
  }
  return new Uint8Array(buffer)
}

const short = (v) => String(Math.round(v * 10000) / 10000)

/** 3MF: one closed object in millimetres. Slicers open it at the right size. */
export function to3mf({ pos, idx }, name = 'Scan') {
  const parts = []
  let text = `<?xml version="1.0" encoding="UTF-8"?>\n<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">\n<metadata name="Title">${escapeXml(name)}</metadata>\n<resources><object id="1" type="model" name="${escapeXml(name)}"><mesh><vertices>\n`
  const push = (s) => {
    text += s
    if (text.length > 1 << 20) {
      parts.push(strToU8(text))
      text = ''
    }
  }
  for (let i = 0; i < pos.length; i += 3) push(`<vertex x="${short(pos[i])}" y="${short(pos[i + 1])}" z="${short(pos[i + 2])}"/>`)
  push('\n</vertices><triangles>\n')
  for (let t = 0; t < idx.length; t += 3) push(`<triangle v1="${idx[t]}" v2="${idx[t + 1]}" v3="${idx[t + 2]}"/>`)
  push('\n</triangles></mesh></object></resources>\n<build><item objectid="1"/></build>\n</model>\n')
  parts.push(strToU8(text))
  return zipSync({
    '[Content_Types].xml': strToU8(
      '<?xml version="1.0" encoding="UTF-8"?>\n<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>',
    ),
    '_rels/.rels': strToU8(
      '<?xml version="1.0" encoding="UTF-8"?>\n<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>',
    ),
    '3D/3dmodel.model': concat(parts),
  })
}

/** OBJ with its photo texture, zipped. Without a texture, colours go on the points. */
export function toObj({ solid, textured, caps }, pages, name = 'scan') {
  const lines = ['# units: millimetres when a size was set', `mtllib ${name}.mtl`]
  const files = {}
  let mtl = 'newmtl plain\nKd 0.72 0.72 0.70\n'
  let offset = 0
  const vertices = ({ pos, col }) => {
    for (let i = 0; i < pos.length; i += 3)
      lines.push(`v ${short(pos[i])} ${short(pos[i + 1])} ${short(pos[i + 2])}${col ? ` ${short(col[i] / 255)} ${short(col[i + 1] / 255)} ${short(col[i + 2] / 255)}` : ''}`)
  }
  const plain = (mesh) => {
    vertices(mesh)
    lines.push('usemtl plain')
    for (let t = 0; t < mesh.idx.length; t += 3) lines.push(`f ${mesh.idx[t] + 1 + offset} ${mesh.idx[t + 1] + 1 + offset} ${mesh.idx[t + 2] + 1 + offset}`)
    offset += mesh.pos.length / 3
  }
  if (textured && pages.length) {
    vertices(textured)
    // The engine's v runs down the picture; OBJ's runs up.
    for (let i = 0; i < textured.uv.length; i += 2) lines.push(`vt ${textured.uv[i].toFixed(6)} ${(1 - textured.uv[i + 1]).toFixed(6)}`)
    for (const g of textured.groups) {
      lines.push(`usemtl photo${g.page}`)
      for (let t = g.start * 3; t < (g.start + g.count) * 3; t += 3) lines.push(`f ${[0, 1, 2].map((k) => `${textured.idx[t + k] + 1}/${textured.idx[t + k] + 1}`).join(' ')}`)
    }
    pages.forEach((bytes, p) => {
      files[`${name}_${p}.jpg`] = [bytes, { level: 0 }]
      mtl += `newmtl photo${p}\nKd 1 1 1\nmap_Kd ${name}_${p}.jpg\n`
    })
    offset = textured.pos.length / 3
    if (caps?.idx.length) plain(caps)
  } else plain(solid)
  const parts = []
  for (let i = 0; i < lines.length; i += 50_000) parts.push(strToU8(`${lines.slice(i, i + 50_000).join('\n')}\n`))
  return zipSync({ [`${name}.obj`]: concat(parts), [`${name}.mtl`]: strToU8(mtl), ...files })
}

function concat(parts) {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0))
  let o = 0
  for (const p of parts) {
    out.set(p, o)
    o += p.length
  }
  return out
}
const escapeXml = (s) => s.replace(/[<>&"']/g, (c) => `&#${c.charCodeAt(0)};`)
export const fileName = (s) => s.trim().replace(/[^\p{L}\p{N}_-]+/gu, '-').replace(/^-+|-+$/g, '').slice(0, 60) || 'scan'
