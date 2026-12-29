/** The start of a JPEG that says which way up it was held. */
export function withExif(turn) {
  const tiff = [0x49, 0x49, 0x2a, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, turn, 0, 0, 0, 0, 0, 0, 0]
  const body = [0x45, 0x78, 0x69, 0x66, 0, 0, ...tiff]
  const size = body.length + 2
  return Uint8Array.from([0xff, 0xd8, 0xff, 0xe1, size >> 8, size & 255, ...body, 0xff, 0xda, 0, 2])
}
