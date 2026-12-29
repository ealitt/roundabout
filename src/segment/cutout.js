// The object's outline in the photos a build uses. One hint is enough: a click on one photo,
// a word, or nothing at all. Points on the object carry it over to the other photos.
import { outline, boxOf, findWord, openSam, shareOf } from './segment.js'
import { exifOf } from './exif.js'
import { ScanError } from '../engine/errors.js'

const sound = (m) => m.sure > 0.5 && shareOf(m) > 0.001 && shareOf(m) < 0.92
const LOADING = 'Loading the outline tools, only this first time'
const evenly = (list, n) => (list.length <= n ? list : Array.from({ length: n }, (_, i) => list[Math.floor(((i + 0.5) * list.length) / n)]))

/**
 * `hint` { by: 'auto' | 'photo' | 'word', photo, points, not, word } ; `files` Map name → file
 * `names`: the placed photos ; `look(masks, seen)` → { prompts, report } from prepareObject
 * → { masks: name → outline }
 */
export async function cutOut({ hint, files, names, first, look, onFraction, cancelled }) {
  const guard = () => {
    if (cancelled()) throw new ScanError('cancelled')
  }
  const { gpu } = await openSam((f) => onFraction(f * 0.15, f < 1 ? LOADING : '')).catch((err) => {
    throw new ScanError('no-model', err?.message)
  })
  guard()
  // About a quarter of a second each on a graphics card, eight seconds without one.
  const most = gpu ? 32 : 10
  const masks = {}
  const shaky = [] // word outlines the model was not sure of: a start, but not to be kept
  let prompts = first.prompts ?? []
  if (hint.by === 'photo' && files.has(hint.photo)) {
    const m = await outline({ key: hint.photo, file: files.get(hint.photo), points: hint.points, not: hint.not ?? [], whole: hint.points.length === 1 })
    if (!names.includes(hint.photo)) throw new ScanError('no-pick')
    masks[hint.photo] = m
    prompts = (await look(masks, true)).prompts ?? []
  } else if (hint.by === 'word') {
    const some = evenly(names, gpu ? 6 : 4)
    const looking = (i) => `Looking for “${hint.word}”, photo ${i + 1} of ${some.length}`
    for (const [i, name] of some.entries()) {
      if (i) onFraction(0.35 + (0.15 * i) / some.length, looking(i))
      const [best] = await findWord({ file: files.get(name), word: hint.word, onFraction: (f) => onFraction(0.15 + 0.2 * f, f < 1 ? LOADING : looking(i)) }).catch((err) => {
        throw new ScanError('no-model', err?.message)
      })
      guard()
      if (best) {
        const m = await outline({ key: name, file: files.get(name), box: best.box })
        if (sound(m)) masks[name] = m
        if (sound(m) && m.sure < 0.9) shaky.push(name)
      }
    }
    if (!Object.keys(masks).length) throw new ScanError('no-word', `no photo showed “${hint.word}”`)
    prompts = (await look(masks, Object.keys(masks).length < 3)).prompts ?? []
  }
  const start = hint.by === 'auto' ? 0.15 : 0.5
  // From one side only that side's points are known, so the far photos come in a second round.
  for (const round of [0, 1]) {
    const todo = evenly(prompts.filter((p) => !masks[p.name] && files.has(p.name)), Math.max(0, most - Object.keys(masks).length))
    for (const [i, p] of todo.entries()) {
      onFraction(start + ((1 - start) * (round + i / todo.length)) / (hint.by === 'auto' ? 1 : 2), `Outlining photo ${i + 1} of ${todo.length}`)
      const m = await outline({ key: p.name, file: files.get(p.name), box: p.box, points: p.points, loose: true })
      guard()
      if (sound(m)) masks[p.name] = m
    }
    if (hint.by === 'auto' || (Object.keys(masks).length >= most && !shaky.length)) break
    if (round) break
    // By now the points say where the object is. Photos the word gave a torn outline get a new one.
    if (Object.keys(masks).length - shaky.length >= 3) for (const name of shaky) delete masks[name]
    prompts = (await look(masks, false)).prompts ?? []
  }
  return masks
}

/**
 * For an object that was turned in front of a camera that stood still: everything around the
 * object is painted over, since a background that stays put says the camera never moved.
 * → { files, masks }
 */
export async function paintOver({ hint, files, onFraction, cancelled }) {
  await openSam((f) => onFraction(f * 0.2)).catch((err) => {
    throw new ScanError('no-model', err?.message)
  })
  let guide = null
  if (hint.by === 'photo') {
    const file = files.find((f) => f.name === hint.photo) ?? files[0]
    guide = boxOf(await outline({ key: file.name, file, points: hint.points, not: hint.not ?? [], whole: hint.points.length === 1 }))
  }
  const out = []
  const masks = {}
  for (const [i, file] of files.entries()) {
    if (cancelled()) throw new ScanError('cancelled')
    let prompt = { points: [[0.5, 0.5]], whole: true }
    if (guide) prompt = { box: guide, points: hint.points, not: hint.not ?? [] }
    if (hint.by === 'word') {
      const [best] = await findWord({ file, word: hint.word })
      if (!best) continue
      prompt = { box: best.box }
    }
    const m = await outline({ key: file.name, file, ...prompt })
    if (!sound(m)) continue
    masks[file.name] = m
    out.push(await paint(file, m))
    onFraction(0.2 + (0.8 * (i + 1)) / files.length)
  }
  if (out.length < 3) throw new ScanError(hint.by === 'word' ? 'no-word' : 'no-pick', `only ${out.length} photos gave an outline`)
  return { files: out, masks }
}

async function paint(file, { w, h, data }) {
  const picture = await createImageBitmap(file, { imageOrientation: 'from-image' })
  const canvas = new OffscreenCanvas(picture.width, picture.height)
  const pen = canvas.getContext('2d')
  const small = new OffscreenCanvas(w, h)
  const px = new ImageData(w, h)
  for (let i = 0; i < w * h; i++) px.data[i * 4 + 3] = data[i] ? 255 : 0
  small.getContext('2d').putImageData(px, 0, 0)
  pen.imageSmoothingQuality = 'high'
  pen.drawImage(small, 0, 0, canvas.width, canvas.height)
  pen.globalCompositeOperation = 'source-in'
  pen.drawImage(picture, 0, 0)
  pen.globalCompositeOperation = 'destination-over'
  pen.fillStyle = '#808080'
  pen.fillRect(0, 0, canvas.width, canvas.height)
  picture.close()
  const jpeg = new Uint8Array(await (await canvas.convertToBlob({ type: 'image/jpeg', quality: 0.94 })).arrayBuffer())
  const facts = await exifOf(file)
  return new File(facts ? [jpeg.subarray(0, 2), facts, jpeg.subarray(2)] : [jpeg], file.name, { type: 'image/jpeg' })
}
