/** The photo's own facts (its lens above all), upright now: the turn is already done. */
export async function exifOf(file) {
  const b = new Uint8Array(await file.slice(0, 200_000).arrayBuffer())
  if (b[0] !== 0xff || b[1] !== 0xd8) return null
  for (let i = 2; i + 4 < b.length && b[i] === 0xff; ) {
    const size = (b[i + 2] << 8) | b[i + 3]
    if (b[i + 1] === 0xe1 && String.fromCharCode(...b.subarray(i + 4, i + 8)) === 'Exif') {
      const part = b.slice(i, i + 2 + size)
      const v = new DataView(part.buffer, 10)
      const little = v.getUint16(0) === 0x4949
      const dir = v.getUint32(4, little)
      for (let k = 0, n = v.getUint16(dir, little); k < n; k++) {
        const at = dir + 2 + k * 12
        if (v.getUint16(at, little) === 0x0112) v.setUint16(at + 8, 1, little)
      }
      return part
    }
    i += 2 + size
  }
  return null
}
