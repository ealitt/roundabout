import { createApp } from 'vue'
import './styles/base.css'
import App from './ui/App.vue'
import { app } from './store/app.js'
import { installPageApi } from './api/page.js'

createApp(App).mount('#app')
installPageApi()

if (import.meta.env.PROD && 'serviceWorker' in navigator) startOffline()

async function startOffline() {
  try {
    await navigator.serviceWorker.register('./sw.js')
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
