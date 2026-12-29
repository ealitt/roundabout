// Calls the geometry worker. One job at a time is all the app needs.
let worker = null
let last = 0
const waiting = new Map()

export function geometry(job, input, transfer = []) {
  if (!worker) {
    worker = new Worker(new URL('./finish.worker.js', import.meta.url), { type: 'module' })
    worker.onmessage = ({ data }) => {
      const w = waiting.get(data.id)
      waiting.delete(data.id)
      if (data.error) w?.reject(new Error(data.error))
      else w?.resolve(data.result)
    }
    worker.onerror = (e) => {
      for (const w of waiting.values()) w.reject(new Error(e.message || 'The geometry step stopped'))
      waiting.clear()
      worker = null
    }
  }
  const id = ++last
  return new Promise((resolve, reject) => {
    waiting.set(id, { resolve, reject })
    worker.postMessage({ id, job, input }, transfer)
  })
}

export function stopGeometry() {
  worker?.terminate()
  worker = null
  for (const w of waiting.values()) w.reject(Object.assign(new Error('cancelled'), { name: 'AbortError' }))
  waiting.clear()
}
