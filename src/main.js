import { createApp } from 'vue'
import './styles/base.css'
import App from './ui/App.vue'
import './store/look.js'
import { app } from './store/app.js'
import { keepLog } from './store/log.js'
import { APP } from './config.js'
import { installPageApi } from './api/page.js'
import { installLive } from './lidar/live.js'

keepLog(APP.version)
installLive()
createApp(App).mount('#app')
installPageApi()

if (import.meta.env.PROD && 'serviceWorker' in navigator) startOffline()

async function startOffline() {
  try {
    const worker = await navigator.serviceWorker.register('./sw.js')
    takeUpdates(worker)
    if (crossOriginIsolated || sessionStorage.getItem('roundabout.reloaded')) return
    // The host sent no headers for threads; the service worker adds them from the next load on.
    await navigator.serviceWorker.ready
    if (app.screen !== 'add' || app.reading) return
    sessionStorage.setItem('roundabout.reloaded', '1')
    location.reload()
  } catch {
    /* the app works without it */
  }
}

// A new version is fetched in the background. It starts at once if nothing is going on here,
// and otherwise the next time the app is opened.
function takeUpdates(worker) {
  const idle = () => app.screen === 'add' && !app.reading
  const offer = () => worker.waiting && navigator.serviceWorker.controller && idle() && worker.waiting.postMessage('update')
  let old = !!navigator.serviceWorker.controller
  navigator.serviceWorker.addEventListener('controllerchange', () => {
    if (old && idle()) location.reload()
    old = true
  })
  worker.addEventListener('updatefound', () => {
    const next = worker.installing
    next?.addEventListener('statechange', () => next.state === 'installed' && offer())
  })
  offer()
}
