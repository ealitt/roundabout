# Roundabout

A browser app that turns photos of a small object into a printable 3D model. For a
digital fabrication class: students on Mac and Windows, no install, no jargon.

Read `docs/BUILD_GUIDE.md` before a change that is more than a fix. To *use* the app as
an agent, read `AGENTS.md`.

## Commands

- `npm run dev` runs the app on http://localhost:5173
- `npm test` runs the unit tests (seconds)
- `npm run build` writes `dist/`; `npm run preview` serves it with the right headers
- `npm run sync-engine` rebuilds `engine/` from the pinned WebSfM commit
- `npm run build-kernels` compiles `wasm/kernels` (Rust) to `src/engine/kernels/kernels.wasm`, which is committed. Needed only after a change to the Rust code
- `node mcp/try.mjs <photos or video> preview 95.8 /tmp` runs a whole scan through the MCP server

## Where things are

- `wasm/kernels/`: the inner loops in Rust with SIMD: depth (`depth.rs`), matching (`matching.rs`), merging LiDAR depth (`fuse.rs`)
- `src/engine/kernels/`, `src/engine/sift/`: their JavaScript side, and keypoints on the graphics card. The engine calls them through `PATCHES`
- `src/lidar/`: opening recordings, merging depth, lining LiDAR up with photos, live scans
- `ios/`: the companion iPhone app. GitHub compiles it on each change; signing it takes an Apple account
- `tests/browser/`: pages that compare our kernels and shaders with the engine's on a real computer

## Rules

- **`engine/` is WebSfM, copied. Never edit it.** Changes go in `PATCHES` in `scripts/sync-engine.mjs`. Its license and notices stay with it.
- Only `src/engine/pipeline.js`, `media.js` and `pick.js` may import from `engine/`.
- The interface, the page API and the MCP server all act through `src/store/app.js`. Add an action there first, then expose it.
- `src/geometry/` is pure: no Vue, no DOM, no engine. Each function there has a test.
- A quality level is a row in `src/engine/quality.js` and nothing else.
- Layout: use the `calm-layout` skill. Space comes from `--s1` to `--s8`.
- Words on screen: plain, short, no photogrammetry terms. An error says what happened and what to do. New ones go in `src/engine/errors.js`.
- One filled button per screen. New settings go under Advanced, or better, become a good default.
- No upload, no analytics, no outside requests. The Content-Security-Policy in `index.html` enforces it.
- A faster kernel must give the same answer as the slow one. Compare them in `tests/unit/kernels.test.js` or `tests/browser/`.
- Never read or keep where a scan was made. LiDAR recordings can hold it.
- Every new ability gets an MCP tool and a line in `AGENTS.md`.

## Before you say it works

Run `npm test`, `npm run build`, one full preview with `mcp/try.mjs`, and look at
screenshots at 390, 820 and 1280 px wide in light and dark.
