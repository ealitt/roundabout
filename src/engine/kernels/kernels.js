// Loads kernels.wasm, once per worker, and lends out its memory.
let ready = null

/** For tests: the compiled module's bytes, where there is no web server to fetch them from. */
export function loadKernels(bytes) {
  ready = WebAssembly.instantiate(bytes, {}).then(({ instance }) => instance.exports)
  return ready
}

/** The kernels, or null where they can't load: the engine then uses its own. */
export const kernels = () =>
  (ready ??= fetch(new URL('./kernels.wasm', import.meta.url))
    .then((r) => r.arrayBuffer())
    .then((b) => WebAssembly.instantiate(b, {}))
    .then(({ instance }) => instance.exports)
    .catch((e) => {
      console.warn('The fast kernels did not load, the engine uses its own:', e)
      return null
    }))

/** Runs `fn(take)`, where take(bytes) lends memory until it returns. */
export function withMemory(X, fn) {
  const held = []
  try {
    return fn((bytes) => {
      const p = X.alloc(bytes)
      held.push([p, bytes])
      return p
    })
  } finally {
    for (const [p, bytes] of held) X.dealloc(p, bytes)
  }
}
