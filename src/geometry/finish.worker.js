import { closeObject, prepareObject } from './finish.js'

const jobs = { prepareObject, closeObject }
self.onmessage = ({ data: { id, job, input } }) => {
  try {
    const result = jobs[job](input)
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
