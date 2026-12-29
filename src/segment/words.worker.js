// Finds a thing in a photo by its name (Grounding DINO tiny, through Transformers.js).
import { AutoModelForZeroShotObjectDetection, AutoProcessor, env, RawImage } from '@huggingface/transformers'
import { steadyFetch } from './steady.js'

let ready = null
async function open({ model, gpu, base }) {
  ready ??= (async () => {
    env.backends.onnx.wasm.wasmPaths = `${base}ort/`
    env.cacheKey = 'models-v1'
    // The settings files are small; the model itself is one file of about 190 MB.
    env.fetch = (url, init) => (/\.onnx(_data)?(\?|$)/.test(String(url)) && !new Headers(init?.headers).has('range') ? steadyFetch(url, { onFraction: (f) => self.postMessage({ progress: f }) }) : fetch(url, init))
    const sizes = new Map()
    const progress_callback = (p) => {
      if (p.status !== 'progress' || !p.total) return
      sizes.set(p.file, [p.loaded, p.total])
      const [got, all] = [...sizes.values()].reduce((s, [a, b]) => [s[0] + a, s[1] + b], [0, 0])
      self.postMessage({ progress: got / all })
    }
    const processor = await AutoProcessor.from_pretrained(model)
    const load = (device, dtype) => AutoModelForZeroShotObjectDetection.from_pretrained(model, { device, dtype, progress_callback })
    const net = gpu ? await load('webgpu', 'q4f16').catch(() => load('wasm', 'uint8')) : await load('wasm', 'uint8')
    return { processor, net }
  })()
  return ready.catch((err) => {
    ready = null
    throw err
  })
}

self.onmessage = async ({ data }) => {
  const { id, file, word } = data
  try {
    const { processor, net } = await open(data)
    const image = await RawImage.fromBlob(file)
    // The model reads lower-case phrases that end with a full stop.
    const text = `${word.toLowerCase().trim().replace(/[.\s]+$/, '')}.`
    const inputs = await processor(image, text)
    const out = await net(inputs)
    const [r] = processor.post_process_grounded_object_detection(out, inputs.input_ids, { box_threshold: 0.25, text_threshold: 0.2, target_sizes: [[1, 1]] })
    const found = r.boxes.map((box, i) => ({ box: box.map((v) => Math.min(1, Math.max(0, v))), score: r.scores[i] })).sort((a, b) => b.score - a.score)
    self.postMessage({ id, found })
  } catch (err) {
    self.postMessage({ id, error: String(err?.message ?? err) })
  }
}
