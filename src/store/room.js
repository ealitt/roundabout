// What this app keeps in the browser, how much room it takes, and how to get it back.
// Only Roundabout's own data: other pages on the same address share the browser's storage.
import * as db from './db.js'
import { SHELF } from '../segment/models.js'

const LOCK = 'roundabout-build'
const ENGINE = 'websfm' // the engine's working folder in the browser's private file system

/** Hold the engine's folder while `work` runs, so another tab doesn't clear it away. */
export const whileBuilding = (work) => (navigator.locks ? navigator.locks.request(LOCK, { mode: 'shared' }, work) : work())

/** Bytes in anything that is stored: pictures, number lists, or objects holding them. */
export function weigh(v) {
  if (v == null) return 0
  if (typeof v === 'string') return v.length
  if (typeof v !== 'object') return 8
  if (typeof Blob !== 'undefined' && v instanceof Blob) return v.size
  if (ArrayBuffer.isView(v) || v instanceof ArrayBuffer) return v.byteLength
  let sum = 0
  for (const x of v instanceof Map || v instanceof Set ? v.values() : Object.values(v)) sum += weigh(x)
  return sum
}

async function folderSize(dir) {
  let sum = 0
  for await (const entry of dir.values()) sum += entry.kind === 'directory' ? await folderSize(entry) : (await entry.getFile().catch(() => null))?.size ?? 0
  return sum
}
const engineFolder = async () => (await navigator.storage.getDirectory()).getDirectoryHandle(ENGINE)

async function shelfSize() {
  if (!(await caches.has(SHELF))) return 0
  const shelf = await caches.open(SHELF)
  let sum = 0
  for (const key of await shelf.keys()) {
    const kept = await shelf.match(key)
    sum += Number(kept?.headers.get('content-length')) || ((await kept?.blob())?.size ?? 0)
  }
  return sum
}

/** { scans: Map(id → bytes), scansBytes, tools, leftovers, total } */
export async function measure(ids) {
  const byScan = await db.sizes(weigh).catch(() => new Map())
  const mine = new Set(ids)
  const scans = new Map()
  let stray = 0
  for (const [id, bytes] of byScan) mine.has(id) ? scans.set(id, bytes) : (stray += bytes)
  const tools = await shelfSize().catch(() => 0)
  const leftovers = stray + (await engineFolder().then(folderSize).catch(() => 0))
  const scansBytes = [...scans.values()].reduce((a, b) => a + b, 0)
  return { scans, scansBytes, tools, leftovers, total: scansBytes + tools + leftovers }
}

export const clearTools = () => caches.delete(SHELF)

/** The engine's working files, left behind when a tab closes during a build. */
export async function clearWorkFiles() {
  const clear = async (lock) => {
    if (lock === null) return false // a build is running in another tab
    const root = await navigator.storage?.getDirectory?.()
    await root?.removeEntry(ENGINE, { recursive: true }).catch((err) => {
      if (err.name !== 'NotFoundError') throw err
    })
    return true
  }
  return navigator.locks ? navigator.locks.request(LOCK, { ifAvailable: true }, clear) : clear()
}

/** "318 MB", for people. */
export function roomText(bytes) {
  const mb = bytes / 1e6
  if (mb >= 1000) return `${(mb / 1000).toFixed(1)} GB`
  return mb >= 1 ? `${Math.round(mb)} MB` : bytes ? 'under 1 MB' : 'nothing'
}
