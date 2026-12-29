// How the surface is fitted through the points (WebSfM's mesh settings).
export const surfaceSettings = (level) => ({
  depth: level.mesh, // WebSfM lowers it when the points can't fill it
  leafSpacings: 1,
  maxTriangles: 0,
  screening: 4,
  trim: 'off', // keep it closed: our own cut makes the base
  fillHoles: true,
  removeFloaters: true,
  minPiecePct: 5,
  distanceTrim: 0,
  colorize: true,
  tiles: 'off',
})

// A first, coarse surface shows in seconds whether the points describe one thing. An object
// comes to about 30,000 triangles here. Photos that contradict each other (an object turned
// over partway) come to millions, and the full surface would then take all the memory.
export const COARSE = 6
export const isTangled = (triangles) => triangles > 300_000
