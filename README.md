# Roundabout

Photos, a video or an iPhone LiDAR scan in, a 3D model ready to print out. It runs in the browser on
Mac, Windows and Chromebook, and nothing is uploaded.

![The model screen, with a stone hound scanned from 65 phone photos. Photos: Ascott Hound by Daniel Pett, CC BY 4.0](docs/images/model.png)

1. **Add** photos, a video or a LiDAR scan.
2. **Set up**: pick one of five levels, from Preview to Extra high, and press Create model.
3. **Model**: the table is gone and the base is flat. Set the size from one measurement, crop, and export 3MF, STL, OBJ, GLB or USDZ.

The cog has light and dark, the toolbar on the left or the right, and a log of every step for when
something goes wrong. Click a photo to see it large, and use the arrow keys to go through the set.

**Open it: https://ealitt.github.io/roundabout/**

It comes with real scans to try: four photo sets, a phone video of a drone and an iPhone LiDAR
scan of a chair. Who made them, and under which license: [CREDITS.md](public/examples/CREDITS.md).

## On the desktop

[`desktop/`](desktop/README.md) is the same idea as an app for Mac, Windows and Linux, written in
Rust from the ground up. It is faster, takes larger sets, filters video frames, and can find the
object from words with SAM 3, under Meta's own license. The web app doesn't use SAM 3.

**Download it: https://github.com/ealitt/roundabout/releases/latest**

## Cut out the object

A busy background, a plain object, or a top no photo saw? Under **Cut out the object**, choose
Find it for me, point at it in one photo, or name it ("clay pot"). SAM 2 outlines it in the
browser, the background goes, and the outlines fill what the photos couldn't measure.

**Advanced > Show all controls** opens 16 controls behind the quality levels, from points per
photo to mesh detail and memory. Each one says what it buys, and goes back with one press.

## Run it

```sh
npm install
npm run get-models   # once, for cutting out the object: needs Python with onnx (pip install onnx)
npm run dev
```

Use a current Chrome or Edge. Safari 26 and Firefox work where WebGPU is on; without it, builds are slower.

## iPhone LiDAR

Safari doesn't let web pages use LiDAR, so there are two ways:

- **Today, with nothing to build:** scan with 3d Scanner App or Stray Scanner (both free), and add the file here. The model comes out at its real size in seconds, or LiDAR gives the size to a finer model from the photos.
- **Live:** the small app in [`ios/`](ios/README.md) shows this page with the LiDAR connected. You see the shape grow on the camera picture. It takes a Mac with Xcode to put it on your phone.

## Put it online

`npm run build` writes a static site to `dist/` (about 7 MB, plus 105 MB for SAM 2 and its runtime, loaded only when used).

- **Cloudflare Pages** (best): build command `npm run build`, output `dist`. `public/_headers` turns on threads, which makes builds faster.
- **GitHub Pages**: where it runs now. `.github/workflows/pages.yml` tests, builds and publishes every push to `main`. It can't send those headers, so the app's service worker adds them and reloads itself once on the first visit.

After the first visit it also opens offline, and it can be installed as an app.

Scans stay in the browser until you delete them. **Storage**, beside Your scans, shows what takes room and clears one scan or everything.

## For agents

`mcp/` is an MCP server that runs whole scans in the web app. See [AGENTS.md](AGENTS.md). The desktop app has its own, faster one: [desktop/AGENTS.md](desktop/AGENTS.md).

## Credit

The photogrammetry is [WebSfM](https://github.com/felixdahle/websfm) by Felix Dahle (MIT),
copied into `engine/` at a pinned commit. Its license and all third-party notices are in
[`engine/`](engine/). Interface type: Hanken Grotesk (SIL Open Font License).

## License

MIT, see [LICENSE](LICENSE). The copied engine is MIT too, by its own author. Each example set
keeps the license named in [CREDITS.md](public/examples/CREDITS.md).
