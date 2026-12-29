// Runs the built app in the Chrome that is already on this computer and calls its page API.
// The app is served from here on 127.0.0.1, with the headers that let the engine use threads.
import { createReadStream, existsSync, statSync } from 'node:fs'
import { createServer } from 'node:http'
import { homedir } from 'node:os'
import { extname, join, normalize, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { chromium } from 'playwright-core'

const DIST = resolve(process.env.ROUNDABOUT_DIST ?? fileURLToPath(new URL('../dist', import.meta.url)))
const PROFILE = process.env.ROUNDABOUT_PROFILE ?? join(homedir(), '.roundabout', 'browser')
// A fixed port, because saved scans belong to an address.
const PORT = Number(process.env.ROUNDABOUT_PORT ?? 47831)
const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript',
  '.css': 'text/css',
  '.wasm': 'application/wasm',
  '.mjs': 'text/javascript',
  '.json': 'application/json',
  '.svg': 'image/svg+xml',
  '.woff2': 'font/woff2',
  '.jpg': 'image/jpeg',
  '.mp4': 'video/mp4',
  '.zip': 'application/zip',
  '.webmanifest': 'application/manifest+json',
}

function serve() {
  if (!existsSync(join(DIST, 'index.html'))) throw new Error(`The app isn't built yet. Run "npm install" and "npm run build" in the project folder, then try again. (Looked in ${DIST})`)
  const server = createServer((req, res) => {
    const path = decodeURIComponent(new URL(req.url, 'http://localhost').pathname)
    const file = join(DIST, normalize(path === '/' ? '/index.html' : path))
    if (!file.startsWith(DIST) || !existsSync(file) || !statSync(file).isFile()) {
      res.writeHead(404).end()
      return
    }
    res.writeHead(200, {
      'Content-Type': TYPES[extname(file)] ?? 'application/octet-stream',
      'Cross-Origin-Opener-Policy': 'same-origin',
      'Cross-Origin-Embedder-Policy': 'require-corp',
      'Cache-Control': 'no-cache',
    })
    createReadStream(file).pipe(res)
  })
  return new Promise((ok, no) => {
    server.once('error', (e) => no(e.code === 'EADDRINUSE' ? new Error(`Port ${PORT} is in use. Close the other Roundabout server, or set ROUNDABOUT_PORT.`) : e))
    server.listen(PORT, '127.0.0.1', () => ok(server))
  })
}

async function launch() {
  const options = {
    headless: process.env.ROUNDABOUT_SHOW !== '1',
    viewport: { width: 1280, height: 860 },
    // The offline copy would keep showing the last build after an update.
    serviceWorkers: 'block',
    args: ['--enable-unsafe-webgpu', ...(process.env.ROUNDABOUT_CHROME_ARGS?.split(' ') ?? [])],
  }
  if (process.env.CHROME_PATH) return chromium.launchPersistentContext(PROFILE, { ...options, executablePath: process.env.CHROME_PATH })
  let last
  for (const channel of ['chrome', 'msedge', 'chromium']) {
    try {
      return await chromium.launchPersistentContext(PROFILE, { ...options, channel })
    } catch (err) {
      last = err
      if (/ProcessSingleton|already in use/i.test(err.message)) throw new Error('Roundabout is already open in another agent session. Close that one first.')
    }
  }
  throw new Error(`Chrome or Edge could not be started. Install Chrome, or set CHROME_PATH. (${String(last?.message).split('\n')[0]})`)
}

let running = null
export function app() {
  running ??= (async () => {
    const server = await serve()
    try {
      const context = await launch()
      const page = context.pages()[0] ?? (await context.newPage())
      await page.goto(`http://127.0.0.1:${PORT}/`)
      await page.waitForFunction(() => !!window.roundabout, null, { timeout: 30_000 })
      return { server, context, page }
    } catch (err) {
      server.close()
      throw err
    }
  })()
  running.catch(() => (running = null))
  return running
}

/** Call window.roundabout.<name>(...args). Errors keep the app's own words. */
export async function call(name, ...args) {
  const { page } = await app()
  const r = await page.evaluate(
    async ({ name, args }) => {
      try {
        return { ok: await window.roundabout[name](...args) }
      } catch (err) {
        return { error: String(err?.message ?? err) }
      }
    },
    { name, args },
  )
  if (r.error) throw new Error(r.error)
  return r.ok
}

export async function addMedia(paths, label) {
  const { page } = await app()
  // Start on the first screen, so the files make a new scan.
  if (await page.locator('button:has-text("All scans")').count()) await page.click('button:has-text("All scans")')
  await page.setInputFiles(`input[aria-label="${label}"]`, paths, { timeout: 120_000 })
}

export async function picture() {
  const { page } = await app()
  const stage = page.locator('.stage').first()
  return (await stage.count()) ? stage.screenshot() : page.screenshot()
}

export async function close() {
  if (!running) return
  const { context, server } = await running.catch(() => ({}))
  running = null
  await context?.close().catch(() => {})
  server?.close()
}
