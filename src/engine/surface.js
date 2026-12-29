// How the surface is fitted through the points (WebSfM's mesh settings).
// `near`: keep only the surface this close to points (in input spacings), and leave it open
// elsewhere. For things seen from one side, where a closed surface has nothing to go by.
export const surfaceSettings = (level, near = 0) => ({
  depth: level.mesh, // WebSfM lowers it when the points can't fill it
  leafSpacings: 1,
  maxTriangles: 0,
  screening: level.screening ?? 4,
  trim: 'off', // keep it closed: our own cut makes the base
  fillHoles: true,
  removeFloaters: level.smallest !== 0,
  minPiecePct: level.smallest ?? 5,
  distanceTrim: near,
  colorize: true,
  tiles: 'off',
})

// A first, coarse surface shows in seconds whether the points describe one thing. An object
// comes to about 30,000 triangles here. Where large parts were never seen, or photos
// contradict each other (an object turned over partway), the empty space fills with
// millions, and the full surface would take all the memory. Then only the surface near the
// points is kept, and our own code closes it.
export const COARSE = 6
export const isTangled = (triangles) => triangles > 300_000
export const NEAR = 3

// WebSfM paints a corner of the surface this gray when no point is near it: there the
// surface is only a guess. Under a small hollow that is fine. Over a whole missing side it
// is a balloon, so past this share the guess is left out.
export const GUESS = [180, 180, 180]
const MOST_GUESSED = 0.35
export function guessedShare({ nVerts, col }) {
  if (!col || !nVerts) return 0
  let n = 0
  const k = col instanceof Float32Array ? 255 : 1
  for (let i = 0; i < nVerts * 3; i += 3) if (GUESS.every((g, a) => Math.round(col[i + a] * k) === g)) n++
  return n / nVerts
}
export const isBalloon = (mesh) => guessedShare(mesh) > MOST_GUESSED
