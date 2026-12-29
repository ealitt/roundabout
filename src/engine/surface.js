// How the surface is fitted through the points (WebSfM's mesh settings).
export const surfaceSettings = (level) => ({
  depth: 0, // chosen from the points and the triangle limit
  leafSpacings: level.leaf,
  maxTriangles: level.triangles,
  screening: 4,
  trim: 'off', // keep it closed: our own cut makes the base
  fillHoles: true,
  removeFloaters: true,
  minPiecePct: 5,
  distanceTrim: 0,
  colorize: true,
  tiles: 'off',
})
