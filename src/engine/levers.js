// The controls behind "Show all controls". Each one changes a single number of the chosen
// quality level and says in plain words what that buys. Unset, the level decides.
// The screen, the page API and the MCP server all read this table.
export const LEVERS = [
  // Placing the photos
  { id: 'frames', group: 'Placing the photos', label: 'Photos to place', about: 'More photos close gaps. Fewer build faster.', min: 20, max: 300, step: 10, get: (l) => l.frames, set: (l, v) => ({ frames: v }) },
  { id: 'points', group: 'Placing the photos', label: 'Points per photo', about: 'Raise it when too few photos are placed.', min: 1000, max: 24000, step: 500, get: (l) => l.detect.maxKeypoints, set: (l, v) => ({ detect: { ...l.detect, maxKeypoints: v } }) },
  { id: 'faint', group: 'Placing the photos', label: 'Faint detail', about: 'Higher also follows weak marks, as on plain or smooth objects.', min: 1, max: 5, step: 1, get: () => 3, set: (l, v) => ({ detect: { ...l.detect, contrastThreshold: [0, 0.03, 0.017, 0.01, 0.005, 0.0025][v] } }) },
  {
    id: 'compare', group: 'Placing the photos', label: 'Compare photos', about: 'Every pair is surest, and slow past 100 photos.',
    choices: [{ id: 'auto', name: 'Automatic' }, { id: 'exhaustive', name: 'Every pair' }, { id: 'retrieval', name: 'Look-alikes' }, { id: 'sequential', name: 'In the order taken' }],
    get: () => 'auto', set: (l, v) => (v === 'auto' ? {} : { match: { ...l.match, strategy: v } }),
  },
  // Depth
  { id: 'maps', group: 'Measuring depth', label: 'Depth pictures', about: 'How many photos are measured for depth, the slowest step.', min: 10, max: 200, step: 2, get: (l) => l.maps, set: (l, v) => ({ maps: v }) },
  { id: 'depthSize', group: 'Measuring depth', label: 'Depth detail', unit: 'px', about: 'Size of each depth picture. Twice the size takes four times as long.', min: 240, max: 2400, step: 40, get: (l) => l.depth.maxDim, set: (l, v) => ({ depth: { ...l.depth, maxDim: v } }) },
  { id: 'neighbors', group: 'Measuring depth', label: 'Photos compared for depth', about: 'More makes depth steadier and slower.', min: 2, max: 14, step: 1, get: (l) => l.depth.maxSources, set: (l, v) => ({ depth: { ...l.depth, maxSources: v } }) },
  { id: 'agree', group: 'Measuring depth', label: 'Photos that must agree', about: 'Lower keeps more points and more noise. Higher keeps only sure ones.', min: 1, max: 5, step: 1, get: (l) => l.depth.minConsistent, set: (l, v) => ({ depth: { ...l.depth, minConsistent: v } }) },
  { id: 'match', group: 'Measuring depth', label: 'How alike they must look', unit: '%', about: 'Lower keeps plain and shiny areas. Higher drops doubtful ones.', min: 0, max: 80, step: 5, get: () => 10, set: (l, v) => ({ depth: { ...l.depth, minNcc: v / 100 } }) },
  { id: 'thin', group: 'Measuring depth', label: 'Use every nth depth pixel', about: '1 uses all. Higher needs much less memory.', min: 1, max: 4, step: 1, get: (l) => l.step, set: (l, v) => ({ step: v }) },
  // Surface
  { id: 'mesh', group: 'Building the surface', label: 'Mesh detail', about: 'Each step makes about four times the triangles.', min: 5, max: 10, step: 1, get: (l) => l.mesh, set: (l, v) => ({ mesh: v }) },
  { id: 'follow', group: 'Building the surface', label: 'Follow the points', about: 'Lower is smoother. Higher is closer to the points, noise included.', min: 0, max: 16, step: 1, get: () => 4, set: (l, v) => ({ screening: v }) },
  { id: 'crumbs', group: 'Building the surface', label: 'Drop pieces smaller than', unit: '%', about: 'Share of the whole model. 0 keeps every loose piece.', min: 0, max: 30, step: 1, get: () => 5, set: (l, v) => ({ smallest: v }) },
  { id: 'fill', group: 'Building the surface', label: 'Fill what no photo saw', about: 'Only with Cut out the object. Closes unseen parts by their outlines.', toggle: true, get: () => true, set: (l, v) => ({ fill: v }) },
  {
    id: 'texture', group: 'Building the surface', label: 'Color', about: 'Photo color takes longer and more memory.',
    choices: [{ id: 'none', name: 'On the points' }, { id: 'low', name: 'Photo, small' }, { id: 'medium', name: 'Photo, medium' }, { id: 'high', name: 'Photo, full' }],
    get: (l) => l.texture ?? 'none', set: (l, v) => ({ texture: v === 'none' ? null : v }),
  },
  { id: 'memory', group: 'This device', label: 'Memory to use', unit: 'GB', about: 'Raise it on a computer with plenty. Too high can close the tab.', min: 1, max: 24, step: 1, get: (l, device) => device?.memoryGb ?? 4, set: (l, v) => ({ memoryGb: v }) },
]
export const getLever = (id) => LEVERS.find((l) => l.id === id) ?? null

/** Throws a sentence a person can act on when a value does not fit. */
export function checkLever(id, value) {
  const lever = getLever(id)
  if (!lever) throw new Error(`There is no control called ${id}. Use one of: ${LEVERS.map((l) => l.id).join(', ')}`)
  if (value === null || value === undefined) return null
  if (lever.toggle) return !!value
  if (lever.choices) {
    if (!lever.choices.some((c) => c.id === value)) throw new Error(`${id} must be one of ${lever.choices.map((c) => c.id).join(', ')}`)
    return value
  }
  const n = Number(value)
  if (!Number.isFinite(n) || n < lever.min || n > lever.max) throw new Error(`${id} must be a number from ${lever.min} to ${lever.max}`)
  return n
}

/** The level with the person's own values in place of its numbers. */
export function tuned(level, own = {}) {
  let out = level
  for (const lever of LEVERS) if (own[lever.id] !== undefined && own[lever.id] !== null) out = { ...out, ...lever.set(out, own[lever.id]) }
  return out
}
