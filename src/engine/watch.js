// A graphics card that stops answering says nothing: no error, no lost device, only a wait
// that never ends. Every wait on the card is timed here. After a long silence the card is
// left alone for the rest of the visit, in every worker, and the processor carries on.
export const SILENCE = 60_000
const TICK = 5000
const NEWS = 'roundabout-card'

let silent = false
const tell = new Set()
const channel = typeof BroadcastChannel === 'undefined' ? null : new BroadcastChannel(NEWS)
channel?.unref?.()
if (channel) channel.onmessage = ({ data }) => data === 'silent' && giveUp(false)

function giveUp(spread = true) {
  if (silent) return
  silent = true
  if (spread) channel?.postMessage('silent')
  for (const f of tell) f()
}

/** Has the graphics card gone quiet during this visit? */
export const cardIsSilent = () => silent
/** Calls back once if it does. → a function that stops listening */
export function onSilent(f) {
  if (silent) f()
  else tell.add(f)
  return () => tell.delete(f)
}

/**
 * `promise`, or an error after `ms` without an answer. Counted in short ticks: a laptop
 * that slept for an hour has not kept anyone waiting for an hour.
 */
export function heed(promise, { ms = SILENCE, tick = Math.min(TICK, ms), quiet = giveUp } = {}) {
  let left = ms
  let timer
  const patience = new Promise((_, no) => {
    timer = setInterval(() => {
      left -= tick
      if (left > 0) return
      quiet()
      no(new Error('The graphics card stopped answering'))
    }, tick)
  })
  return Promise.race([promise, patience]).finally(() => clearInterval(timer))
}

/** Times every wait on `device`, and lets go of it when any worker reports silence. */
export function watchDevice(device) {
  const waits = (thing, ...names) => {
    for (const name of names) {
      const run = thing[name]?.bind(thing)
      if (run) thing[name] = (...args) => heed(run(...args))
    }
  }
  waits(device.queue, 'onSubmittedWorkDone')
  waits(device, 'createComputePipelineAsync', 'popErrorScope')
  const make = device.createBuffer.bind(device)
  device.createBuffer = (d) => {
    const buffer = make(d)
    if (d.usage & 1) waits(buffer, 'mapAsync') // MAP_READ
    return buffer
  }
  onSilent(() => device.destroy())
  return device
}
