// The segmentation models: where they come from, how big they are and whose they are.
// They load only when someone asks for them, and stay on the device after that.
export const SHELF = 'models-v1' // not "roundabout-…": a new app version keeps them

export const SAM2 = {
  name: 'SAM 2.1 tiny',
  by: 'Meta',
  license: 'Apache License 2.0',
  licenseUrl: 'https://github.com/facebookresearch/sam2/blob/main/LICENSE',
  megabytes: 77,
  files: { image: 'models/sam2.1-tiny-image.onnx', mask: 'models/sam2.1-tiny-mask.onnx' },
}

// Finds a thing by its name; SAM 2 then draws the outline. Fetched from Hugging Face.
export const WORDS = {
  name: 'Grounding DINO tiny',
  by: 'IDEA Research',
  license: 'Apache License 2.0',
  licenseUrl: 'https://github.com/IDEA-Research/GroundingDINO/blob/main/LICENSE',
  megabytes: 195,
  id: 'onnx-community/grounding-dino-tiny-ONNX',
}

/** The file's bytes, from this device when it was here before. `onFraction(0..1)`. */
export async function modelFile(url, onFraction) {
  const shelf = await caches.open(SHELF).catch(() => null)
  const kept = await shelf?.match(url)
  if (kept) {
    onFraction?.(1)
    return kept.arrayBuffer()
  }
  const answer = await fetch(url)
  // A host answers a missing file with a web page, which is no model.
  if (!answer.ok || /text\/html/.test(answer.headers.get('content-type') ?? '')) throw new Error(`The model file is missing: ${url}`)
  const total = Number(answer.headers.get('content-length')) || 0
  const parts = []
  let got = 0
  const reader = answer.body.getReader()
  for (;;) {
    const { done, value } = await reader.read()
    if (done) break
    parts.push(value)
    got += value.length
    if (total) onFraction?.(Math.min(1, got / total))
  }
  const whole = new Blob(parts)
  await shelf?.put(url, new Response(whole)).catch(() => {}) // no room: it loads again next time
  onFraction?.(1)
  return whole.arrayBuffer()
}

export async function haveModel(url) {
  const shelf = await caches.open(SHELF).catch(() => null)
  return !!(await shelf?.match(url))
}
