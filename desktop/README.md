# Roundabout for the desktop

Photos or a video of a small object in, a closed 3D model out. For Mac, Windows and Linux,
written in Rust. Everything runs on your computer, on its graphics card where there is one.

![The model screen on the desktop, with a stone hound scanned from 63 of its 65 phone photos and the log open. Photos: Ascott Hound by Daniel Pett, CC BY 4.0](../docs/images/desktop.png)

## Get it

**[Download the newest version](https://github.com/ealitt/roundabout/releases/latest)** for Mac, Windows or
Linux. No account is needed. That page also says which file is yours, what is new and what isn't tested
yet. FFmpeg, SAM 2 and six example scans come with it.

The app isn't signed with a paid developer account, so your computer warns you the first time:

- **Mac:** drag Roundabout onto Applications, open it there and close the warning. Then open **System Settings > Privacy & Security**,
  scroll down and press **Open Anyway**.
- **Windows:** on the blue screen, press **More info**, then **Run anyway**.
- **Linux:** unpack it and run `roundabout/roundabout`. Vulkan drivers make it faster.

If cutting out the object doesn't work on Windows, install Microsoft's
[Visual C++ Redistributable](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist) first.

## Use it

1. **Add** 30 to 80 photos, or one slow video all the way around the object. Blurry, burnt-out and
   standing-still frames are left out, and you can trim the clip.
2. **Set up**: build Preview first, then a higher level. Turn on **Cut out the object** if the
   background gets in the way: by itself, by clicking on it, or in words.
3. **Model**: set the size from one measurement, turn it upright, clean it up, export 3MF, STL, OBJ, GLB or PLY.

**Clean up** has three buttons. **Tidy up** takes away loose bits, spikes and noise, and triangles that the shape
doesn't need. **Make it light** goes down to about 10,000 triangles for web pages and games. **Even squares** builds
the surface from four-sided faces, for Blender and other editors. Color moves over, fine shape is kept as a normal
map in OBJ and GLB, and the model as built can always be brought back.

Click a picture to see it large, and use the left and right keys to go through the set. The tick on
each one leaves it out.

**Basic** shows that and nothing more. **Advanced** adds crop, scene options, your own clean-up, the graphics card and
every control behind the quality levels.

Outlining by itself and by clicking uses SAM 2. Words need SAM 3, which has
[Meta's own license](assets/SAM_LICENSE.txt): the app shows it, and downloads the model (about
0.9 GB) only after you accept it.

The cog opens the **settings**: light or dark, the toolbar on the left or the right, what to work on, and
**Show the log**, which lists every step with its time and memory. Copy it from there when something goes
wrong. It is also kept as `log.txt` in the folder of your scans.

iPhone LiDAR files are read by the [web app](../README.md), not by this one yet.

## How it finds many points

Every picture's depth is measured twice. The second look knows what the other pictures found: depth that they
confirm counts for more, and flat planes between confirmed spots give plain areas something to start from. At
Low that finds 18 to 40% more points on the example sets. At Medium it adds about 8 seconds on an Apple silicon Mac. **Second looks** in the advanced controls sets how often.

Spirula Studio and LichtFeld Studio match every pixel with a trained network, RoMa, instead. Its full version
rests on models under Meta's own license and wants a large graphics card. Its small open version was tried here
and found fewer points than this does.

## Clouds of points, and Gaussian splats

These stay out of the way: **Settings > Point clouds** opens them, and so does **Point cloud** in the advanced view of a model.

- **A scan as points.** Evenly spread over the finished surface, or as the photos measured them. They come turned,
  cropped and at the size you set.
- **Gaussian splats to points.** Reads `.ply` (the compressed kind too), `.sog`, `.splat`, `.ksplat` and `.spz`. It finds the surface
  that the splats show and lays the points flat on it. Fog, insides, loose specks and the far background go, unless you
  ask for them. A scene of 786,000 splats became a million points in 15 seconds on four processor cores.

Both save PLY, XYZ, PCD, LAS or GLB, with up to 20 million points. Each point has one plain color, all points share one that
you pick, or there is none. For visuals that have to draw fast, 50,000 to 200,000 points and one color go a long way.

On the command line these are `roundabout-cli points` and `roundabout-cli splats`.

Two limits: a file of splats doesn't say where the camera stood, so which side of a thin sheet is the front is a
good guess; and splats have no scale, so the cloud has none either. Colors leave out shine that moves with the view.

## Placing all photos at once

**Advanced > Place all photos at once (FlashSfM)** finds where the camera stood for all photos together, in place
of adding one photo after the other. It is off unless you turn it on. On the command line it is `--flash`.

The method is [FlashSfM](https://github.com/harryzhangzhx/FlashSfM) by Hao Xuan Zhang and Zhengbo Zou. Their
program needs Linux and an NVIDIA card, so its steps were written again in Rust for this app, and run on
any computer. Where there is a graphics card, it compares the photos. On a Mac its graphics chip also finds, through
Metal, how two photos stand to each other, and fits 120 photos or more. Smaller fits stay on the processor, which is
quicker at them. On the example sets both ways put the cameras in the same places, typically within half a degree.

Comparing and placing the photos, on four processor cores:

| Set | All at once | Usual way | Photos placed |
|---|---|---|---|
| Hound, 65 photos | 5 s | 15 s | 65 and 65 |
| Clay pot, 81 photos | 9 s | 18 s | 81 and 81 |
| Head, 67 photos | 2 s | 5 s | 66 and 67 |
| Skull, 72 photos | 2 s | 4 s | 68 and 69 |
| Drone video, 79 frames | 2 s | 3 s | 79 and 78 |
| Drone video, 198 frames | 11 s | 62 s | 198 and 198 |

On an M1 Mac, with the graphics chip doing the heavy steps, the same two steps took 3 seconds for the hound, 5 to 7
for the pot and 7 for the 198 frames. On that Mac's processor alone they took 7, 11 to 12 and 11 to 13. The other steps
of a build take as long as before, so the whole hound at Medium went from 79 seconds or more to 60. Finished models came out the same to the eye. The hound and the pot had about a
third fewer shared points between the photos.

Its authors say that it can lose photos where few overlap or parts look alike. When fewer than six of ten
photos find their place, the usual way takes over by itself.

## How it is fast

- Depth is measured on any graphics card through Vulkan, Metal or DirectX 12, in small pieces so the
  screen stays smooth. Without a card, every step runs on all processor cores.
- The app for Apple silicon is built for its processor, and its graphics chip works with half-size numbers
  where they do. **Time the desktop app** under Actions measures each step on a real one.
- A quick look finds which pictures belong together, and only those are compared in full.
- The surface builder works in blocks, only near the surface, on all cores.
- SAM starts on the processor. On Apple silicon, Core ML gets ready meanwhile and takes over where it is
  faster; `roundabout-cli models time` tells. With a DirectML or CUDA build of
  ONNX Runtime next to the app, it uses that where it is faster.

## Build it

```sh
cargo run --release --bin roundabout        # the window
cargo run --release --bin roundabout-cli -- help
cargo test --profile quick                  # everything, window included
```

For videos, have `ffmpeg` on the path. For outlines, run `python packaging/collect.py out` after
`npm run get-models` in the parent folder, and point `ROUNDABOUT_ONNX` at the library in `out`.

To hand out a new version, change it in `Cargo.toml` and in `packaging/release-notes.md`, wait for the
**Desktop app** run to pass, and then run **Release the desktop app** under Actions.

`roundabout-cli mcp` serves agents. See [AGENTS.md](AGENTS.md). Licenses: [NOTICE.md](NOTICE.md).
