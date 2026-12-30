// How the app looks on this device: colors, the side the toolbar stands on, and the log.
import { reactive, watch } from 'vue'

const KEY = 'roundabout.look'
const read = () => {
  try {
    return JSON.parse(localStorage.getItem(KEY)) ?? {}
  } catch {
    return {}
  }
}
const before = read()
const one = (v, all) => (all.includes(v) ? v : all[0])
export const look = reactive({
  theme: one(before.theme, ['system', 'light', 'dark']),
  side: one(before.side, ['right', 'left']),
  log: before.log === true,
})

const system = matchMedia('(prefers-color-scheme: dark)')
const systemDark = reactive({ on: system.matches })
system.addEventListener('change', () => (systemDark.on = system.matches))
export const isDark = () => (look.theme === 'system' ? systemDark.on : look.theme === 'dark')

watch(
  () => ({ ...look }),
  (now) => {
    const root = document.documentElement
    if (now.theme === 'system') delete root.dataset.theme
    else root.dataset.theme = now.theme
    root.dataset.side = now.side
    try {
      localStorage.setItem(KEY, JSON.stringify(now))
    } catch {
      /* private window: it holds until the page closes */
    }
  },
  { immediate: true },
)
