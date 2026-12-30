// What the app did, line by line, for finding out why something went wrong: the app's own
// steps here, and the engine's lines as they come in during a build.
import { shallowRef, triggerRef, watch } from 'vue'
import { app } from './app.js'

const MOST = 5000
export const lines = shallowRef([]) // { time, text, loud }
const clock = () => new Date().toLocaleTimeString('en', { hour12: false })

export function note(text, loud = false, time = clock()) {
  lines.value.push({ time, text, loud })
  if (lines.value.length > MOST) lines.value.splice(0, 500)
  triggerRef(lines)
}
export const clearLog = () => (lines.value = [])
export const logText = () => lines.value.map((l) => `${l.time}  ${l.text}`).join('\n')

let taken = null // the last engine line that was copied over
async function takeEngine() {
  const { engineLines } = await import('../engine/pipeline.js')
  const all = engineLines()
  const from = taken ? all.lastIndexOf(taken) + 1 : 0
  for (const e of all.slice(from)) note(`  ${e.source ? `${e.source}: ` : ''}${e.message}`, e.level === 'error' || e.level === 'warn', e.time?.slice(0, 8))
  taken = all.at(-1) ?? taken
}

/** Starts writing. Called once, when the app starts. */
export function keepLog(version) {
  note(`Roundabout ${version} on ${navigator.userAgent}`)
  note(`${navigator.hardwareConcurrency ?? '?'} cores, WebGPU ${navigator.gpu ? 'offered' : 'not offered'}, threads ${globalThis.crossOriginIsolated ? 'on' : 'off'}`)
  let timer = null
  let begun = 0
  watch(
    () => app.screen,
    (now, old) => {
      if (now === 'building') {
        begun = Date.now()
        const s = app.scan
        note(`Build ${s.name}: ${s.items.length || s.video?.samples.length} ${s.kind === 'video' ? 'frames' : 'photos'}, ${s.quality} quality, ${JSON.stringify(s.options)}`)
        timer = setInterval(() => takeEngine().catch(() => {}), 500)
      }
      if (old === 'building') {
        clearInterval(timer)
        takeEngine().catch(() => {}).then(() => note(`${now === 'result' ? 'Model ready' : 'Build ended without a model'} after ${((Date.now() - begun) / 1000).toFixed(1)} s`, now !== 'result'))
      }
    },
  )
  watch(
    () => app.progress?.stage,
    (now) => now && note(`${now}: started`),
  )
  watch(
    () => app.reading?.label,
    (now) => now && note(now),
  )
  watch(
    () => app.problem,
    (p) => p && note(`${p.title}. ${p.body}${p.detail ? ` (${p.detail})` : ''}`, true),
  )
  addEventListener('error', (e) => note(`Error: ${e.message} at ${e.filename?.split('/').pop()}:${e.lineno}`, true))
  addEventListener('unhandledrejection', (e) => note(`Error: ${e.reason?.stack ?? e.reason}`, true))
}
