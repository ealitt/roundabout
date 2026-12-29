// Which feature in one photo is which in the others, as flat lists: quick to walk, small to keep.
import { asPairList } from '../../../engine/src/core/sfm/matchCodec.js'

/**
 * `photo[k]`, `feature[k]`: the k-th partner; `weak[k]`: from a pair too thin to make points.
 * `forEachFeature(i, (kp, from, to))` walks one photo's features with their partners.
 */
export function linkPhotos({ pairs, weak = [], ids, count }) {
  const all = [...pairs.map((e) => [e, 0]), ...weak.map((e) => [e, 1])].map(([e, w]) => ({ a: ids.img(e.idA), b: ids.img(e.idB), list: asPairList(e.matches), w })).filter((e) => e.a >= 0 && e.b >= 0 && e.a !== e.b)
  const size = new Int32Array(count + 1) // features per photo: the highest one used, plus one
  for (const { a, b, list } of all)
    for (let i = 0; i < list.length; i++) {
      if (list.a(i) >= size[a]) size[a] = list.a(i) + 1
      if (list.b(i) >= size[b]) size[b] = list.b(i) + 1
    }
  const first = new Int32Array(count + 1)
  for (let i = 0; i < count; i++) first[i + 1] = first[i] + size[i]
  const start = new Int32Array(first[count] + 1)
  for (const { a, b, list } of all)
    for (let i = 0; i < list.length; i++) {
      start[first[a] + list.a(i) + 1]++
      start[first[b] + list.b(i) + 1]++
    }
  for (let i = 1; i < start.length; i++) start[i] += start[i - 1]
  const at = start.slice()
  const total = start[start.length - 1]
  const photo = new Int32Array(total)
  const feature = new Int32Array(total)
  const thin = new Uint8Array(total)
  const near = Array.from({ length: count }, () => new Set())
  for (const { a, b, list, w } of all) {
    near[a].add(b)
    near[b].add(a)
    for (let i = 0; i < list.length; i++) {
      const fa = list.a(i)
      const fb = list.b(i)
      let k = at[first[a] + fa]++
      photo[k] = b
      feature[k] = fb
      thin[k] = w
      k = at[first[b] + fb]++
      photo[k] = a
      feature[k] = fa
      thin[k] = w
    }
  }
  return {
    photo,
    feature,
    weak: thin,
    neighbors: (i) => near[i],
    forEachFeature(i, visit) {
      for (let kp = 0; kp < size[i]; kp++) {
        const s = first[i] + kp
        if (start[s] < start[s + 1]) visit(kp, start[s], start[s + 1])
      }
    },
  }
}
