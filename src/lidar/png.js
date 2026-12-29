// Reads a gray PNG with its full 16 bits. A canvas would cut depth down to 8.
import { unzlibSync } from 'fflate'

/** bytes → { width, height, data } with one Uint16 (or Uint8) per pixel. */
export function readGrayPng(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  if (view.getUint32(0) !== 0x89504e47) throw new Error('Not a PNG')
  let head = null
  const parts = []
  for (let at = 8; at + 8 <= bytes.length; ) {
    const size = view.getUint32(at)
    const kind = view.getUint32(at + 4)
    if (kind === 0x49484452) head = { width: view.getUint32(at + 8), height: view.getUint32(at + 12), bits: bytes[at + 16], color: bytes[at + 17], laced: bytes[at + 20] }
    else if (kind === 0x49444154) parts.push(bytes.subarray(at + 8, at + 8 + size))
    else if (kind === 0x49454e44) break
    at += size + 12
  }
  if (!head || head.color !== 0 || head.laced || ![8, 16].includes(head.bits)) throw new Error('Not a plain gray PNG')
  const packed = new Uint8Array(parts.reduce((n, p) => n + p.length, 0))
  parts.reduce((at, p) => (packed.set(p, at), at + p.length), 0)
  const { width, height, bits } = head
  const bpp = bits / 8
  const stride = width * bpp
  const raw = unzlibSync(packed, { out: new Uint8Array((stride + 1) * height) })
  const px = new Uint8Array(stride * height)
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (stride + 1)]
    const from = y * (stride + 1) + 1
    const to = y * stride
    for (let i = 0; i < stride; i++) {
      const a = i >= bpp ? px[to + i - bpp] : 0
      const b = y ? px[to + i - stride] : 0
      const c = y && i >= bpp ? px[to + i - stride - bpp] : 0
      let guess = 0
      if (filter === 1) guess = a
      else if (filter === 2) guess = b
      else if (filter === 3) guess = (a + b) >> 1
      else if (filter === 4) {
        const [pa, pb, pc] = [Math.abs(b - c), Math.abs(a - c), Math.abs(a + b - 2 * c)]
        guess = pa <= pb && pa <= pc ? a : pb <= pc ? b : c
      }
      px[to + i] = raw[from + i] + guess
    }
  }
  if (bits === 8) return { width, height, data: px }
  const data = new Uint16Array(width * height)
  for (let i = 0; i < data.length; i++) data[i] = (px[i * 2] << 8) | px[i * 2 + 1]
  return { width, height, data }
}
