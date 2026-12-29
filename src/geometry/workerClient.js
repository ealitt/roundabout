// A worker that answers questions one by one: ask(job, input, transfer) → promise.
export function workerClient(create, what) {
  let worker = null
  let last = 0
  const waiting = new Map()
  return {
    ask(job, input, transfer = []) {
      if (!worker) {
        worker = create()
        worker.onmessage = ({ data }) => {
          if (data.id === undefined) return // progress, for whoever listens
          const w = waiting.get(data.id)
          waiting.delete(data.id)
          if (data.error) w?.reject(new Error(data.error))
          else w?.resolve(data.result)
        }
        worker.onerror = (e) => {
          for (const w of waiting.values()) w.reject(new Error(e.message || `${what} stopped`))
          waiting.clear()
          worker = null
        }
      }
      const id = ++last
      return new Promise((resolve, reject) => {
        waiting.set(id, { resolve, reject })
        worker.postMessage({ id, job, input }, transfer)
      })
    },
    stop() {
      worker?.terminate()
      worker = null
      for (const w of waiting.values()) w.reject(Object.assign(new Error('cancelled'), { name: 'AbortError' }))
      waiting.clear()
    },
  }
}

/** The worker's side. `jobs[job](input)` may return a promise; buffers in the result move over. */
export function answer(jobs) {
  self.onmessage = async ({ data: { id, job, input } }) => {
    try {
      const result = await jobs[job](input)
      const buffers = []
      const collect = (v) => {
        if (ArrayBuffer.isView(v)) buffers.push(v.buffer)
        else if (v && typeof v === 'object') Object.values(v).forEach(collect)
      }
      collect(result)
      self.postMessage({ id, result }, [...new Set(buffers)])
    } catch (err) {
      self.postMessage({ id, error: String(err?.message ?? err) })
    }
  }
}
