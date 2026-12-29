#!/usr/bin/env node
// Compiles wasm/kernels (Rust) to src/engine/kernels/kernels.wasm. The result is committed, so
// only a change to the Rust code needs this: `rustup target add wasm32-unknown-unknown` once.
import { execFileSync } from 'node:child_process'
import { copyFileSync, statSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
execFileSync('cargo', ['build', '--release', '--target', 'wasm32-unknown-unknown'], {
  cwd: `${root}wasm/kernels`,
  stdio: 'inherit',
  env: { ...process.env, RUSTFLAGS: '-C target-feature=+simd128 -C strip=symbols' },
})
const out = `${root}src/engine/kernels/kernels.wasm`
copyFileSync(`${root}wasm/kernels/target/wasm32-unknown-unknown/release/kernels.wasm`, out)
console.log(`${out}: ${Math.round(statSync(out).size / 1024)} KB`)
