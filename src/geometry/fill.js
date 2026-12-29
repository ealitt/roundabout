// Fills what the photos missed (plain or shiny parts) with points from the phone's LiDAR.

/**
 * cloud, extra: { count, pos, nrm, col }, both in the photos' frame. Points of `extra` are
 * added where the photos have nothing within about `gap`, so the finer photo shape is kept
 * everywhere it exists. → { cloud, added }
 */
export function fillGaps({ cloud, extra, gap }) {
  const min = [0, 1, 2].map((a) => {
    let v = Infinity
    for (let i = a; i < extra.pos.length; i += 3) if (extra.pos[i] < v) v = extra.pos[i]
    return v - gap * 2
  })
  const key = (x, y, z) => (x * 4096 + y) * 4096 + z
  const cellOf = (pos, i, a) => Math.floor((pos[i * 3 + a] - min[a]) / gap)
  const seen = new Set()
  for (let i = 0; i < cloud.count; i++) {
    const [x, y, z] = [0, 1, 2].map((a) => cellOf(cloud.pos, i, a))
    if (x < 0 || y < 0 || z < 0 || x > 4095 || y > 4095 || z > 4095) continue
    seen.add(key(x, y, z))
  }
  const near = (x, y, z) => {
    for (let i = -1; i <= 1; i++) for (let j = -1; j <= 1; j++) for (let k = -1; k <= 1; k++) if (seen.has(key(x + i, y + j, z + k))) return true
    return false
  }
  const add = []
  for (let i = 0; i < extra.count; i++) if (!near(...[0, 1, 2].map((a) => cellOf(extra.pos, i, a)))) add.push(i)
  if (!add.length) return { cloud, added: 0 }
  const count = cloud.count + add.length
  const join = (key, Kind) => {
    const out = new Kind(count * 3)
    out.set(cloud[key])
    add.forEach((i, n) => out.set(extra[key].subarray(i * 3, i * 3 + 3), (cloud.count + n) * 3))
    return out
  }
  return {
    cloud: { count, pos: join('pos', Float64Array), nrm: join('nrm', Float32Array), col: cloud.col && extra.col ? join('col', Uint8Array) : cloud.col },
    added: add.length,
  }
}
