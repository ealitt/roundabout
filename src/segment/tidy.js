/** Drops specks beside the outline and closes pinholes in it: anything under 1% of the object. */
export function tidy(data, w, h) {
  const out = Uint8Array.from(data)
  let size = 0
  for (const v of out) size += v
  for (const kind of [1, 0]) {
    const seen = new Uint8Array(w * h)
    const todo = []
    for (let start = 0; start < out.length; start++) {
      if (seen[start] || out[start] !== kind) continue
      const patch = [start]
      seen[start] = 1
      todo.push(start)
      while (todo.length) {
        const i = todo.pop()
        const x = i % w
        for (const j of [x ? i - 1 : -1, x < w - 1 ? i + 1 : -1, i - w, i + w])
          if (j >= 0 && j < out.length && !seen[j] && out[j] === kind) {
            seen[j] = 1
            patch.push(j)
            todo.push(j)
          }
      }
      if (patch.length < size * 0.01) for (const i of patch) out[i] = 1 - kind
    }
  }
  return out
}
