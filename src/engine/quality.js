// The five quality levels. Everything a level changes is in this table, so tuning the
// speed and detail trade-off never means hunting through the pipeline.
//
// frames       how many photos or video frames to use (photos: a spaced subset when there are more)
// frameSize    long side of extracted video frames, px (0 = the video's own size)
// detect       feature finding: long side in px and points per photo
// depth        depth maps: long side in px, source views per photo, sweeps, method
// step         keep every n-th depth pixel when merging
// triangles    upper limit for the mesh
// leaf         mesh detail: size of a mesh cell in point spacings (smaller = finer)
// texture      photo texture card, or null for colours stored on the mesh points
export const QUALITY_LEVELS = [
  {
    id: 'preview',
    label: 'Preview',
    summary: 'Checks that your photos work',
    detail: 'Fast and rough. Do this first, every time.',
    frames: 32,
    frameSize: 1280,
    detect: { maxDim: 1200, maxKeypoints: 3500 },
    depth: { maxDim: 400, maxSources: 4, iterations: 3, method: 'fast' },
    step: 1,
    triangles: 60_000,
    leaf: 6,
    texture: null,
  },
  {
    id: 'low',
    label: 'Low',
    summary: 'A quick, simple model',
    detail: 'Good for checking size and shape before a print.',
    frames: 48,
    frameSize: 1600,
    detect: { maxDim: 1600, maxKeypoints: 5000 },
    depth: { maxDim: 640, maxSources: 6, iterations: 3, method: 'fast' },
    step: 1,
    triangles: 150_000,
    leaf: 5,
    texture: 'low',
  },
  {
    id: 'medium',
    label: 'Medium',
    summary: 'The everyday choice',
    detail: 'Clean shape and colour for most prints and class work.',
    frames: 72,
    frameSize: 1920,
    detect: { maxDim: 2400, maxKeypoints: 8000 },
    depth: { maxDim: 960, maxSources: 8, iterations: 4, method: 'auto' },
    step: 1,
    triangles: 300_000,
    leaf: 4,
    texture: 'medium',
  },
  {
    id: 'high',
    label: 'High',
    summary: 'Fine detail',
    detail: 'Needs sharp photos and a laptop with good graphics.',
    frames: 110,
    frameSize: 3840,
    detect: { maxDim: 3200, maxKeypoints: 12000 },
    depth: { maxDim: 1600, maxSources: 10, iterations: 5, method: 'auto' },
    step: 1,
    triangles: 800_000,
    leaf: 3.5,
    texture: 'high',
  },
  {
    id: 'extra',
    label: 'Extra high',
    summary: 'Everything your photos hold',
    detail: 'Slow and heavy. Run it once High looks right.',
    frames: 160,
    frameSize: 0,
    detect: { maxDim: 4800, maxKeypoints: 20000 },
    depth: { maxDim: 2400, maxSources: 10, iterations: 5, method: 'full' },
    step: 1,
    triangles: 2_000_000,
    leaf: 3,
    texture: 'high',
  },
]

export const DEFAULT_QUALITY = 'preview'
export const getQuality = (id) => QUALITY_LEVELS.find((q) => q.id === id) ?? null

/** Photos below this rarely close the shape; PhotoCatch warns at the same number. */
export const FEW_PHOTOS = 20

/** `count` items spread evenly over `list`, keeping its order. */
export function spread(list, count) {
  if (list.length <= count) return [...list]
  const step = list.length / count
  return Array.from({ length: count }, (_, i) => list[Math.min(list.length - 1, Math.floor((i + 0.5) * step))])
}
