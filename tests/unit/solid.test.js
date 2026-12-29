import { IcosahedronGeometry } from 'three'
import { describe, expect, it } from 'vitest'
import { closeHoles, inspect, thicken, weld } from '../../src/geometry/solid.js'

const ball = weld({ pos: new IcosahedronGeometry(1, 12).attributes.position.array, idx: Uint32Array.from({ length: 13 * 13 * 60 }, (_, i) => i) }, 1e-4)
/** The ball without the triangles whose middle `cut` says yes to. */
const without = (cut) => {
  const keep = []
  for (let t = 0; t < ball.idx.length; t += 3) {
    const tri = [...ball.idx.subarray(t, t + 3)]
    const mid = [0, 1, 2].map((a) => tri.reduce((s, i) => s + ball.pos[i * 3 + a] / 3, 0))
    if (!cut(mid)) keep.push(...tri)
  }
  return { ...ball, idx: Uint32Array.from(keep) }
}

describe('closing what was never seen', () => {
  it('leaves a closed solid as it is', () => {
    expect(inspect(ball).closed).toBe(true)
    expect(closeHoles(ball)).toBe(ball)
  })

  it('puts a flat face across a big opening', () => {
    const r = inspect(closeHoles(without(([, , z]) => z < 0)))
    expect(r.closed).toBe(true)
    // Half a ball, less a little for the jagged rim.
    expect(r.volume).toBeGreaterThan(((2 * Math.PI) / 3) * 0.94)
    expect(r.volume).toBeLessThan(((2 * Math.PI) / 3) * 1.04)
  })

  it('closes several holes, also ones that touch in a corner', () => {
    const few = without(([x, y, z]) => x > 0.95 || y > 0.9 || z > 0.97)
    expect(inspect(few).closed).toBe(false)
    expect(inspect(closeHoles(few)).closed).toBe(true)
    let n = 0
    const many = without(() => n++ % 5 === 0)
    expect(inspect(closeHoles(many)).closed).toBe(true)
  })

  it('leaves large openings when asked, and makes a wall of what is there', () => {
    const half = without(([x, y, z]) => z < 0 || z > 0.95)
    const some = closeHoles(half, 3)
    expect(inspect(some).openEdges).toBeLessThan(inspect(half).openEdges)
    expect(inspect(some).closed).toBe(false)
    // A long rim that is nearly flat, like the edge of a cup, still gets its lid.
    expect(inspect(closeHoles(half, 3, 0.2)).closed).toBe(true)
    const wall = inspect(thicken(some, 0.05))
    expect(wall.closed).toBe(true)
    // Half a sphere's skin, 0.05 thick.
    expect(wall.volume).toBeGreaterThan(2 * Math.PI * 0.05 * 0.9)
    expect(wall.volume).toBeLessThan(2 * Math.PI * 0.05 * 1.02)
  })
})
