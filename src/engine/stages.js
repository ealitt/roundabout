// What people see while it works, and roughly how the time divides.
export const STAGES = [
  { id: 'open', label: 'Opening your photos', steps: { frames: 1, photos: 1 }, share: 6 },
  { id: 'features', label: 'Finding details to follow', steps: { features: 1 }, share: 12 },
  { id: 'matching', label: 'Matching photos to each other', steps: { matching: 1 }, share: 20 },
  { id: 'cameras', label: 'Working out where each photo was taken', steps: { cameras: 1 }, share: 8 },
  { id: 'depth', label: 'Measuring depth', steps: { depth: 9, points: 1 }, share: 40 },
  { id: 'cut', label: 'Cutting out the object', steps: { cut: 1 }, share: 20 },
  { id: 'surface', label: 'Building the surface', steps: { clean: 2, surface: 8 }, share: 7 },
  { id: 'color', label: 'Adding color', steps: { texture: 1 }, share: 7 },
]

/** The steps a build goes through. LiDAR depth alone needs no photo matching. */
export const stagesFor = (level, depthOnly, cut = false) => STAGES.filter((s) => (s.id !== 'cut' || (cut && !depthOnly)) && (s.id !== 'color' || (level.texture && !depthOnly)) && (!depthOnly || ['open', 'depth', 'surface'].includes(s.id)))

/** Turns the engine's steps into one bar that only moves forward. */
export function progressMeter(report, stages = STAGES) {
  const total = stages.reduce((n, s) => n + s.share, 0)
  let top = 0
  return ({ step, fraction = 0, note = '' }) => {
    let before = 0
    for (const s of stages) {
      if (step in s.steps) {
        const keys = Object.keys(s.steps)
        const weight = keys.reduce((n, k) => n + s.steps[k], 0)
        const done = keys.slice(0, keys.indexOf(step)).reduce((n, k) => n + s.steps[k], 0)
        const inside = (done + s.steps[step] * Math.min(1, Math.max(0, fraction))) / weight
        top = Math.max(top, (before + s.share * inside) / total)
        report({ stage: s.id, fraction: top, inside, note })
        return
      }
      before += s.share
    }
  }
}
