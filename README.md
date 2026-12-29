# Roundabout

Photos of a small object in, a 3D model ready to print out. It runs in the browser on
Mac, Windows and Chromebook, and nothing is uploaded.

![The model screen, with a stone hound scanned from 65 phone photos. Photos: Ascott Hound by Daniel Pett, CC BY 4.0](docs/images/model.png)

1. **Add** photos or a video.
2. **Set up**: pick one of five levels, from Preview to Extra high, and press Create model.
3. **Model**: the table is gone and the base is flat. Set the size from one measurement, crop, and export 3MF, STL, OBJ, GLB or USDZ.

**Open it: https://ealitt.github.io/roundabout/**

It comes with two real photo sets to try: a stone hound and a Buddha head. Who took them, and
under which license: [CREDITS.md](public/examples/CREDITS.md).

## Run it

```sh
npm install
npm run dev
```

Use a current Chrome or Edge. Safari 26 and Firefox work where WebGPU is on; without it, builds are slower.

## Put it online

`npm run build` writes a static site to `dist/` (about 7 MB).

- **Cloudflare Pages** (best): build command `npm run build`, output `dist`. `public/_headers` turns on threads, which makes builds faster.
- **GitHub Pages**: where it runs now. `.github/workflows/pages.yml` tests, builds and publishes every push to `main`. It can't send those headers, so the app's service worker adds them and reloads itself once on the first visit.

After the first visit it also opens offline, and it can be installed as an app.

## For agents

`mcp/` is an MCP server that runs whole scans. See [AGENTS.md](AGENTS.md).

## Credit

The photogrammetry is [WebSfM](https://github.com/felixdahle/websfm) by Felix Dahle (MIT),
copied into `engine/` at a pinned commit. Its license and all third-party notices are in
[`engine/`](engine/). Interface type: Hanken Grotesk (SIL Open Font License).

## License

MIT, see [LICENSE](LICENSE). The copied engine is MIT too, by its own author. Each example set
keeps the license named in [CREDITS.md](public/examples/CREDITS.md).
