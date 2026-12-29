// Scans live in this browser only (IndexedDB). Nothing is uploaded.
const NAME = 'roundabout'
let opening = null

function db() {
  opening ??= new Promise((resolve, reject) => {
    const r = indexedDB.open(NAME, 1)
    r.onupgradeneeded = () => {
      r.result.createObjectStore('scans', { keyPath: 'id' })
      r.result.createObjectStore('media')
      r.result.createObjectStore('models')
    }
    r.onsuccess = () => resolve(r.result)
    r.onerror = () => {
      opening = null
      reject(r.error)
    }
  })
  return opening
}

async function run(store, mode, act) {
  const d = await db()
  return new Promise((resolve, reject) => {
    const tx = d.transaction(store, mode)
    const r = act(tx.objectStore(store))
    tx.oncomplete = () => resolve(r?.result)
    tx.onerror = () => reject(tx.error)
    tx.onabort = () => reject(tx.error ?? new Error('The save was stopped'))
  })
}

export const allScans = () => run('scans', 'readonly', (s) => s.getAll())
export const saveScan = (scan) => run('scans', 'readwrite', (s) => s.put(scan))
export const saveMedia = (key, value) => run('media', 'readwrite', (s) => s.put(value, key))
export const readMedia = (key) => run('media', 'readonly', (s) => s.get(key))
export const saveModel = (key, value) => run('models', 'readwrite', (s) => s.put(value, key))
export const readModel = (key) => run('models', 'readonly', (s) => s.get(key))

export async function deleteScan(id) {
  const range = IDBKeyRange.bound(`${id}/`, `${id}/\uffff`)
  await run('media', 'readwrite', (s) => s.delete(range))
  await run('models', 'readwrite', (s) => s.delete(range))
  await run('scans', 'readwrite', (s) => s.delete(id))
}

export async function storage() {
  const e = await navigator.storage?.estimate?.()
  return e ? { usedBytes: e.usage ?? 0, freeBytes: Math.max(0, (e.quota ?? 0) - (e.usage ?? 0)) } : null
}
