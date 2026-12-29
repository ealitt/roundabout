// Runs the server the way an agent would: node try.mjs <photos folder or video> [quality] [mm height]
import { Client } from '@modelcontextprotocol/sdk/client/index.js'
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js'
import { writeFileSync } from 'node:fs'
const [path, quality = 'preview', mm, out = '.'] = process.argv.slice(2)
const client = new Client({ name: 'try', version: '1' })
await client.connect(new StdioClientTransport({ command: process.execPath, args: [new URL('./server.mjs', import.meta.url).pathname], env: process.env, stderr: 'inherit' }))
const call = async (name, args = {}) => {
  const r = await client.callTool({ name, arguments: args }, undefined, { timeout: 300_000 })
  const c = r.content[0]
  console.log(`${name}${r.isError ? ' FAILED' : ''}:`, c.type === 'image' ? 'picture' : c.text.replace(/\s+/g, ' ').slice(0, 900))
  return c
}
console.log((await client.listTools()).tools.map((t) => t.name).join(' '))
await call('check_device')
await call('create_scan', { paths: [path] })
await call('run_scan', { quality })
for (;;) {
  const s = JSON.parse((await call('get_status', { waitSeconds: 25 })).text)
  if (s.state !== 'building') break
}
await call('get_report')
writeFileSync(`${out}/view-${quality}.png`, Buffer.from((await call('view_model')).data ?? '', 'base64'))
if (mm) {
  await call('set_size', { side: 'height', mm: Number(mm) })
  for (const format of ['3mf', 'stl', 'obj', 'glb', 'usdz']) await call('export_model', { format, path: `${out}/export-${quality}.${format === 'obj' ? 'zip' : format}`, overwrite: true })
}
await client.close()
