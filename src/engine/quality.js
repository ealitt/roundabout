// The five quality levels. Everything a level changes is in this table, so tuning the
// speed and detail trade-off never means hunting through the pipeline.
//
// frames       how many photos or video frames to place around the object (a spaced subset when
//              there are more). Placing is quick and needs overlap, so even Preview takes many.
// maps         how many of those get a depth map, which is the slow part
// frameSize    long side of extracted video frames, px (0 = the video's own size)
// detect       feature finding: long side in px and points per photo
// depth        depth maps: long side in px, source views per photo, sweeps, method
// AGREE        how many other photos must see the same depth. One lets blank backgrounds
//              through as specks in the air around the object.
// step         keep every n-th depth pixel when merging
// mesh         detail of the surface: one more step means cells half as wide and about four
//              times the triangles (6 is near 30,000 for a compact object, 9 near 2 million)
// cells        LiDAR depth alone: cells along each side of the volume it is merged into
// texture      photo texture card, or null for colors stored on the mesh points
const AGREE = { minConsistent: 2 }

export const QUALITY_LEVELS = [
  {
    id: 'preview',
    label: 'Preview',
    summary: 'Checks that your photos work',
    detail: 'Fast and rough. Do this first, every time.',
    frames: 90,
    maps: 32,
    frameSize: 1280,
    detect: { maxDim: 1200, maxKeypoints: 3500 },
    depth: { ...AGREE, maxDim: 400, maxSources: 4, iterations: 3, method: 'fast' },
    step: 1,
    mesh: 6,
    cells: 128,
    texture: null,
  },
  {
    id: 'low',
    label: 'Low',
    summary: 'A quick, simple model',
    detail: 'Good for checking size and shape before a print.',
    frames: 110,
    maps: 44,
    frameSize: 1600,
    detect: { maxDim: 1600, maxKeypoints: 5000 },
    depth: { ...AGREE, maxDim: 560, maxSources: 5, iterations: 3, method: 'fast' },
    step: 1,
    mesh: 7,
    cells: 144,
    texture: 'low',
  },
  {
    id: 'medium',
    label: 'Medium',
    summary: 'The everyday choice',
    detail: 'Clean shape and color for most prints and class work.',
    frames: 140,
    maps: 64,
    frameSize: 1920,
    detect: { maxDim: 2400, maxKeypoints: 8000 },
    depth: { ...AGREE, maxDim: 800, maxSources: 7, iterations: 4, method: 'auto' },
    step: 1,
    mesh: 7,
    cells: 176,
    texture: 'medium',
  },
  {
    id: 'high',
    label: 'High',
    summary: 'Fine detail',
    detail: 'Needs sharp photos and a laptop with good graphics.',
    frames: 180,
    maps: 100,
    frameSize: 3840,
    detect: { maxDim: 3200, maxKeypoints: 12000 },
    depth: { ...AGREE, maxDim: 1280, maxSources: 8, iterations: 5, method: 'auto' },
    step: 1,
    mesh: 8,
    cells: 208,
    texture: 'high',
  },
  {
    id: 'extra',
    label: 'Extra high',
    summary: 'Everything your photos hold',
    detail: 'Slow and heavy. Run it once High looks right.',
    frames: 250,
    maps: 150,
    frameSize: 0,
    detect: { maxDim: 4800, maxKeypoints: 20000 },
    depth: { ...AGREE, maxDim: 2000, maxSources: 10, iterations: 5, method: 'full' },
    step: 1,
    mesh: 9,
    cells: 256,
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
