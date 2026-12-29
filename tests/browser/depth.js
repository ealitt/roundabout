// Compares the depth kernels on this computer: the engine's own, ours on the processor and
// the one on the graphics card. `npm run dev`, then open /tests/browser/depth.html.
import { computeDepthMap as engineKernel } from '/engine/src/core/sfm/reconstruction.js'
import { computeDepthMap as ownKernel } from '/src/engine/kernels/depth.js'
import { computeDepthMapGPU, prepareDepthMapGPU } from '/engine/src/workers/gpu/depthMapGpu.js'
import { depthScene } from '../fixtures/depthScene.js'

const out = document.getElementById('out')
const median = (a) => Float32Array.from(a).sort()[a.length >> 1]

export function judge(r, truth) {
  const off = []
  let good = 0
  for (let i = 0; i < truth.length; i++) {
    if (!(truth[i] > 0) || !(r.cost[i] < 0.5)) continue
    const e = Math.abs(r.depth[i] / truth[i] - 1)
    off.push(e)
    if (e < 0.01) good++
  }
  return { within1pct: Math.round((1000 * good) / truth.filter((d) => d > 0).length) / 10, medianErrorPct: +(100 * median(off)).toFixed(3) }
}

async function compare(scene = depthScene({ width: 400, height: 300 })) {
  const { gray, w, h, K, sources, opts, truth } = scene
  const rows = {}
  const run = async (name, fn, times = 1) => {
    let r
    let best = Infinity
    for (let i = 0; i < times; i++) {
      const t = performance.now()
      r = await fn(gray, w, h, K, sources, opts)
      best = Math.min(best, performance.now() - t)
    }
    rows[name] = r && { ms: Math.round(best), ...(truth ? judge(r, truth) : {}), medianCost: +median(r.cost).toFixed(4) }
    return r
  }
  await run('engine, one core', engineKernel)
  await run('ours, one core', ownKernel, 2)
  if (navigator.gpu && (await prepareDepthMapGPU())) {
    await run('graphics card', computeDepthMapGPU, 3)
    await run('graphics card, thorough', (g, a, b, k, s, o) => computeDepthMapGPU(g, a, b, k, s, { ...o, viewSelection: 'acmh' }), 2)
  }
  return rows
}
window.compare = compare
window.depthScene = depthScene
window.kernels = { engineKernel, ownKernel, computeDepthMapGPU, prepareDepthMapGPU }
// `?manual` leaves the page to a script, which calls compare() itself.
const rows = location.search === '?manual' ? {} : await compare()
out.textContent = Object.entries(rows).map(([k, v]) => `${k.padEnd(26)} ${v ? JSON.stringify(v) : 'no result'}`).join('\n')
window.done = rows
