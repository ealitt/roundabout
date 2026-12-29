// The graphics card this browser gives us. Kept apart from the engine, so the set-up
// screen can ask before the engine is loaded.
let asked = null
export function graphicsCard() {
  asked ??= (async () => {
    try {
      const adapter = await navigator.gpu?.requestAdapter({ powerPreference: 'high-performance' })
      if (!adapter) return null
      const i = adapter.info ?? {}
      const name = [i.vendor, i.architecture, i.device, i.description].filter(Boolean).join(' ')
      return { name: name || 'graphics card', software: !!(adapter.isFallbackAdapter || i.isFallbackAdapter) || /swiftshader|llvmpipe|basic render/i.test(name) }
    } catch {
      return null
    }
  })()
  return asked
}
