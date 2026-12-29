// Compares two photos' descriptors, stored as one byte per value, on the processor. The
// matches are exactly the engine's (wasm/kernels/src/matching.rs says why).
import { kernels, withMemory } from './kernels.js'

/** [index in a, index in b, distance, …] as a Float32Array, or null for descriptors of another kind. */
export async function matchBytes(a, b, { dim, ratioThreshold, crossCheck }) {
  if (!(a instanceof Uint8Array && b instanceof Uint8Array) || dim !== 128) return null
  const X = await kernels()
  if (!X) return null
  const na = Math.floor(a.length / dim)
  const nb = Math.floor(b.length / dim)
  if (!na || !nb) return new Float32Array(0)
  return withMemory(X, (take) => {
    const pa = take(a.length)
    const pb = take(b.length)
    const po = take(12 * na)
    const u8 = new Uint8Array(X.memory.buffer)
    u8.set(a, pa)
    u8.set(b, pb)
    const n = X.match_bytes(pa, na, pb, nb, ratioThreshold, crossCheck ? 1 : 0, po)
    return new Float32Array(X.memory.buffer, po, 3 * n).slice()
  })
}
