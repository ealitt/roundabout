# Roundabout for the desktop

Photos or a video of a small object in, a closed 3D model out. For Mac, Windows and Linux,
written in Rust. Everything runs on your computer, on its graphics card where there is one.

![The model screen on the desktop, with a stone hound scanned from 67 phone photos. Photos: Ascott Hound by Daniel Pett, CC BY 4.0](../docs/images/desktop.png)

## Get it

Open the newest finished run of
[Desktop app](https://github.com/ealitt/roundabout/actions/workflows/desktop.yml), signed in to
GitHub, and download the one for your computer under Artifacts. Versions meant for everyone are
under [Releases](https://github.com/ealitt/roundabout/releases).

The Mac app runs on both Apple silicon and Intel, from macOS 13. FFmpeg and SAM 2 come with it.

The apps aren't signed with a paid developer account, so the first start takes one more step:

- **Mac:** open it once, then **System Settings > Privacy & Security > Open Anyway**.
- **Windows:** **More info > Run anyway**.
- **Linux:** unpack it and run `roundabout`. Needs a current desktop and Vulkan drivers for speed.

## Use it

1. **Add** 30 to 80 photos, or one slow video all the way around the object. Blurry, burnt-out and
   standing-still frames are left out, and you can trim the clip.
2. **Set up**: build Preview first, then a higher level. Turn on **Cut out the object** if the
   background gets in the way: by itself, by clicking on it, or in words.
3. **Model**: set the size from one measurement, turn it upright, export 3MF, STL, OBJ, GLB or PLY.

**Basic** shows that and nothing more. **Advanced** adds crop, scene options, the graphics card and
every control behind the quality levels.

Outlining by itself and by clicking uses SAM 2. Words need SAM 3, which has
[Meta's own license](assets/SAM_LICENSE.txt): the app shows it, and downloads the model (about
0.9 GB) only after you accept it.

iPhone LiDAR files are read by the [web app](../README.md), not by this one yet.

## How it is fast

- Depth is measured on any graphics card through Vulkan, Metal or DirectX 12, in small pieces so the
  screen stays smooth. Without a card, every step runs on all processor cores.
- A quick look finds which pictures belong together, and only those are compared in full.
- The surface builder works in blocks, only near the surface, on all cores.
- SAM runs on Core ML on Apple silicon, and on the processor elsewhere. With a DirectML or CUDA build of
  ONNX Runtime next to the app, it uses that where it is faster.

## Build it

```sh
cargo run --release --bin roundabout        # the window
cargo run --release --bin roundabout-cli -- help
cargo test --profile quick                  # everything, window included
```

For videos, have `ffmpeg` on the path. For outlines, run `python packaging/collect.py out` after
`npm run get-models` in the parent folder, and point `ROUNDABOUT_ONNX` at the library in `out`.

`roundabout-cli mcp` serves agents. See [AGENTS.md](AGENTS.md). Licenses: [NOTICE.md](NOTICE.md).
