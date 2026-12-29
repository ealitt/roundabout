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
