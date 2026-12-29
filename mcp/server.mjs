#!/usr/bin/env node
// MCP server for Roundabout: photos or a video in, a print-ready model out.
import { mkdir, mkdtemp, readFile, readdir, stat, writeFile } from 'node:fs/promises'
import { homedir, tmpdir } from 'node:os'
import { basename, dirname, extname, isAbsolute, join, resolve } from 'node:path'
import { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js'
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js'
import { zipSync } from 'fflate'
import { z } from 'zod'
import { addMedia, app, call, close, picture } from './app.mjs'

const PHOTO = /\.(jpe?g|png|webp|avif)$/i
const VIDEO = /\.(mp4|mov|m4v|webm)$/i
const QUALITY = z.enum(['preview', 'low', 'medium', 'high', 'extra'])
const natural = new Intl.Collator('en', { numeric: true })

const server = new McpServer(
  { name: 'roundabout', version: '0.1.0' },
  {
    instructions: `Roundabout turns photos, a video or an iPhone LiDAR scan of one object into a 3D model on this computer. Order: create_scan, plan_scan, run_scan at preview, get_status until ready, get_report, look at view_model. Go higher only when at least 90% of the photos were placed. Before a print file, ask the person for one measured length and call set_size; never guess it. A LiDAR scan already has its real size (sizedBy: lidar). Report the numbers get_report gives, not an impression.`,
  },
)

const json = (value) => ({ content: [{ type: 'text', text: JSON.stringify(value, null, 1) }] })
const tool = (name, description, inputSchema, annotations, run) =>
  server.registerTool(name, { description, inputSchema, annotations }, async (input) => {
    try {
      const r = await run(input)
      return r?.content ? r : json(r)
    } catch (err) {
      return { isError: true, content: [{ type: 'text', text: String(err?.message ?? err) }] }
    }
  })
const READ = { readOnlyHint: true, openWorldHint: false }
const WRITE = { readOnlyHint: false, destructiveHint: false, openWorldHint: false }

const full = (p) => (p.startsWith('~') ? join(homedir(), p.slice(1)) : isAbsolute(p) ? p : resolve(p))
/** A LiDAR recording: a zip file, or a folder as 3d Scanner App or Stray Scanner wrote it. */
async function recording(paths) {
  if (paths.length !== 1) return null
  const p = full(paths[0])
  if (/\.zip$/i.test(p)) return p
  const names = await readdir(p, { recursive: true }).catch(() => [])
  if (!names.some((f) => /(^|[\\/])(odometry\.csv|depth_\d+\.png)$/i.test(f))) return null
  const files = {}
  for (const f of names) if (/\.(json|csv|png|jpe?g|mp4|mov)$/i.test(f)) files[f.replaceAll('\\', '/')] = [await readFile(join(p, f)), { level: 0 }]
  const out = join(await mkdtemp(join(tmpdir(), 'roundabout-')), 'scan.zip')
  await writeFile(out, zipSync(files))
  return out
}
async function gather(paths) {
  const out = []
  for (const p of paths.map(full)) {
    const s = await stat(p).catch(() => null)
    if (!s) throw new Error(`Not found: ${p}`)
    if (s.isDirectory()) out.push(...(await readdir(p)).filter((f) => PHOTO.test(f) || VIDEO.test(f)).map((f) => join(p, f)))
    else out.push(p)
  }
  const videos = out.filter((f) => VIDEO.test(f))
  const photos = out.filter((f) => PHOTO.test(f)).sort(natural.compare)
  if (!videos.length && !photos.length) {
    const heic = out.some((f) => /\.hei[cf]$/i.test(f))
    throw new Error(heic ? 'HEIC photos need converting to JPEG first. On a Mac: sips -s format jpeg *.heic --out jpeg/' : 'No photos (JPEG, PNG, WebP) or video (MP4, MOV, WebM) there.')
  }
  if (videos.length && photos.length) throw new Error('Give either photos or one video, not both.')
  if (videos.length > 1) throw new Error('Give one video. For several passes, join them first.')
  return { files: videos.length ? videos : photos, isVideo: !!videos.length }
}
const pause = (ms) => new Promise((r) => setTimeout(r, ms))
async function settle(seconds, busy = ['reading', 'building']) {
  const end = Date.now() + seconds * 1000
  let s = await call('status')
  while (busy.includes(s.state) && Date.now() < end) {
    await pause(500)
    s = await call('status')
  }
  return s
}

tool('get_guide', 'How to use these tools well: the order, the five qualities, what good numbers look like. Read once before a first scan.', {}, READ, async () => ({
  content: [{ type: 'text', text: await readFile(new URL('../AGENTS.md', import.meta.url), 'utf8') }],
}))
tool('check_device', 'Which graphics card the browser can use. gpu null or gpu.software true means every quality is slow here: stay at preview or low.', {}, READ, () => call('device'))
tool('list_scans', 'Scans saved on this computer, newest first, with the models each one has.', {}, READ, () => call('listScans'))
tool(
  'create_scan',
  'Start a scan from photos, one video, or an iPhone LiDAR recording of a single object. Pass files, a folder, or the zip file a scanning app shared (3d Scanner App "All Data", or a Stray Scanner recording). Reads every file once, so it can take a minute.',
  { paths: z.array(z.string()).min(1).describe('Photo files, one folder of photos, one video file, or one LiDAR recording (folder or .zip)') },
  WRITE,
  async ({ paths }) => {
    const scan = await recording(paths)
    const { files, isVideo } = scan ? { files: [scan] } : await gather(paths)
    await addMedia(files, scan ? 'Choose a LiDAR scan' : isVideo ? 'Choose a video' : 'Choose photos')
    await pause(300)
    const s = await settle(240, ['reading'])
    if (s.problem) throw new Error(`${s.problem.title}. ${s.problem.whatToDo}`)
    const { items, ...plan } = await call('plan')
    if (plan.from) return { scan: s.scan, plan, note: 'A LiDAR scan. run_scan with from "lidar" takes seconds and gives the real size. from "photos" gives finer detail and takes as long as a photo scan.' }
    return { scan: s.scan, files: files.length, plan, note: plan.enough ? 'Run a preview next.' : 'Under 20 usable photos: expect holes. Ask for more photos if you can.' }
  },
)
tool('list_examples', 'Real scans that come with the app (photo sets, a video, an iPhone LiDAR recording), for trying it out or checking a change. Each has a credit that must stay with anything made from it.', {}, READ, () => call('listExamples'))
tool('create_example_scan', 'Start a scan from a bundled example instead of the person\'s own files. Ids come from list_examples.', { example: z.string() }, WRITE, async ({ example }) => {
  await call('addExample', example)
  const s = await settle(240, ['reading'])
  if (s.problem) throw new Error(`${s.problem.title}. ${s.problem.whatToDo}`)
  const { items, ...plan } = await call('plan')
  return { scan: s.scan, plan, note: 'Run a preview next. Pass the credit from list_examples along with any file you export.' }
})
tool('open_scan', 'Make a saved scan the current one. The other tools act on the current scan.', { scan: z.string() }, WRITE, ({ scan }) => call('openScan', scan))
tool(
  'plan_scan',
  'Which photos or frames a build at this quality would use, and which are left out as blurry. Costs nothing.',
  { quality: QUALITY.optional(), showItems: z.boolean().optional().describe('List every photo, not only the counts') },
  READ,
  async ({ quality, showItems }) => {
    const { items, ...plan } = await call('plan', quality)
    return showItems ? { ...plan, items } : plan
  },
)
tool('use_photo', 'Leave one photo or frame out, or bring it back. Keys come from plan_scan with showItems.', { key: z.string(), use: z.boolean() }, WRITE, async ({ key, use }) => {
  const { items, ...plan } = await call('setUse', key, use)
  return plan
})
tool('view_photo', 'Look at one photo or video frame of the current scan, for example to find a point on the object for run_scan\'s cutout. Keys come from plan_scan with showItems.', { key: z.string() }, READ, async ({ key }) => ({
  content: [{ type: 'image', data: await call('photo', key), mimeType: 'image/jpeg' }],
}))
tool('list_controls', 'The full set of controls behind the quality levels (photos to place, depth detail, mesh detail, memory and so on), with what each one buys and its value now. Only for when a level does not give what is needed.', {}, READ, () => call('controls'))
tool(
  'run_scan',
  'Start building the current scan and return at once. Use preview first. Then poll get_status.',
  {
    quality: QUALITY.default('preview'),
    from: z.enum(['lidar', 'photos']).optional().describe('Only for LiDAR recordings. lidar: depth alone, ready in seconds, details of about 1 cm. photos: fine detail, with the size and the gaps from LiDAR'),
    removeTable: z.boolean().optional().describe('Keep only the object in the middle (default true)'),
    flatBase: z.boolean().optional().describe('Close the underside flat, for printing (default true)'),
    cutout: z
      .union([
        z.enum(['off', 'auto']),
        z.object({ word: z.string().min(1).describe('What the object is, in one or two plain English words') }),
        z.object({ photo: z.string().describe('Key of a photo from plan_scan'), points: z.array(z.tuple([z.number(), z.number()])).min(1).describe('Points on the object, [across, down], each 0 to 1'), not: z.array(z.tuple([z.number(), z.number()])).optional().describe('Points that are not the object') }),
      ])
      .optional()
      .describe('Cut the object out of the photos with SAM 2, for cluttered backgrounds, plain objects and parts no photo saw. auto needs no hint. The scan remembers the choice.'),
    objectTurned: z.boolean().optional().describe('True when the camera stood still and the object was turned, as on a turntable (default false)'),
    controls: z.record(z.string(), z.union([z.number(), z.string(), z.boolean(), z.null()])).optional().describe('Own values for single controls, by id from list_controls. null gives one back to the level.'),
  },
  WRITE,
  (input) => call('build', input),
)
tool(
  'get_status',
  'Progress of the current build. state: reading, building, ready, problem or idle. Set waitSeconds to wait here instead of calling again and again.',
  { waitSeconds: z.number().min(0).max(50).default(0) },
  READ,
  ({ waitSeconds }) => settle(waitSeconds),
)
tool('cancel_build', 'Stop the running build. The photos stay.', {}, WRITE, () => call('cancel'))
tool('get_report', 'Measured facts about the current model: photos placed, triangles, whether it is closed, size, and what to do next.', {}, READ, () => call('report'))
tool('view_model', 'A picture of the model as the app shows it. Look at it before you call a scan good.', {}, READ, async () => ({
  content: [{ type: 'image', data: (await picture()).toString('base64'), mimeType: 'image/png' }],
}))
tool(
  'set_size',
  'Give the model its real size from one length the person measured. Photos alone never give a size.',
  { side: z.enum(['width', 'depth', 'height', 'longest']).default('longest'), mm: z.number().positive() },
  WRITE,
  (input) => call('setSize', input),
)
const span = z.tuple([z.number().min(0).max(1), z.number().min(0).max(1)]).optional()
tool(
  'crop_model',
  'Keep part of the model, as shares of each side: height [0.05, 1] cuts the lowest 5%. Cuts are closed flat. Call with nothing to remove the crop.',
  { width: span, depth: span, height: span },
  WRITE,
  (box) => call('crop', Object.values(box).some(Boolean) ? box : null),
)
tool('turn_model', 'Turn the model a quarter turn about x (tip forward), y (tip sideways) or z (spin). Clears the crop.', { axis: z.enum(['x', 'y', 'z']) }, WRITE, ({ axis }) => call('turn', axis))
tool(
  'export_model',
  'Write the model to a file. 3mf is best for printing; stl for any slicer; obj, glb and usdz keep the color. Print formats need set_size first.',
  {
    format: z.enum(['3mf', 'stl', 'obj', 'glb', 'usdz']),
    path: z.string().optional().describe('File or folder to write to. Default: the Downloads folder'),
    overwrite: z.boolean().default(false),
  },
  { ...WRITE, destructiveHint: true },
  async ({ format, path, overwrite }) => {
    const { base64, byteLength, ...info } = await call('exportFile', format)
    let target = full(path ?? join(homedir(), 'Downloads'))
    if (!extname(target) || (await stat(target).catch(() => null))?.isDirectory()) target = join(target, basename(info.name))
    await mkdir(dirname(target), { recursive: true })
    await writeFile(target, Buffer.from(base64, 'base64'), { flag: overwrite ? 'w' : 'wx' }).catch((err) => {
      throw err.code === 'EEXIST' ? new Error(`${target} already exists. Pass another path, or overwrite: true.`) : err
    })
    return { file: target, bytes: byteLength, units: info.units, triangles: info.triangles, closed: info.closed }
  },
)
tool(
  'delete_scan',
  'Delete a scan with its photos and models from this computer. Cannot be undone, so ask the person first.',
  { scan: z.string(), confirmed: z.literal(true).describe('true only after the person said yes to deleting this scan') },
  { readOnlyHint: false, destructiveHint: true, openWorldHint: false },
  ({ scan }) => call('deleteScan', scan),
)
tool('get_storage', 'How much room the app takes on this computer, in megabytes: each scan, the outline tools it loaded, and files left by stopped builds. Look here when a build says storage was full.', {}, READ, () => call('storage'))
tool(
  'clear_data',
  'Clear what the app keeps on this computer. scans = every scan with its photos and models; tools = the outline models, which load again when needed; leftovers = files from stopped builds; everything = all of it. Exported files stay. Cannot be undone, so ask the person first. For one scan use delete_scan.',
  { what: z.enum(['scans', 'tools', 'leftovers', 'everything']), confirmed: z.literal(true).describe('true only after the person said yes to clearing exactly this') },
  { readOnlyHint: false, destructiveHint: true, openWorldHint: false },
  ({ what }) => call('clearData', what),
)

for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => close().finally(() => process.exit(0)))
process.stdin.on('close', () => close().finally(() => process.exit(0)))
await server.connect(new StdioServerTransport())
if (process.env.ROUNDABOUT_WARM === '1') app().catch((err) => console.error(err.message))
