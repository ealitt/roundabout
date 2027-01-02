# Using Roundabout for the desktop as an agent

Roundabout turns photos or a video of **one object** into a 3D model on this computer. The MCP
server works on the same list of scans as the window, so the person sees what you make there.

Connect it:

```json
{ "mcpServers": { "roundabout": { "command": "/full/path/to/roundabout-cli", "args": ["mcp"] } } }
```

## The order that works

1. `check_computer`. Without a graphics card Preview still takes about half a minute, and Medium and up take many minutes. Say so.
2. `check_media` with the photo folder or the video. Under 20 sharp photos means holes.
3. `start_build` at `preview`. Always first, even when the person asks for high.
4. `wait_for_build`, again and again, until `state` is `ready` or `problem`. A problem comes with `advice`.
5. `view_scan`, and look at the picture. Good numbers can still miss a side.
6. Build higher only if `placed_share` is at least 0.9 **and** the picture is whole. Otherwise the fix is better photos, not a higher level.
7. Ask the person for one measured length, then `edit_scan` with `length`. **Never guess a size.** Photos carry no scale.
8. `clean_scan` when the person wants fewer triangles, a tidier surface or even squares. See below.
9. `export_scan`: `.3mf` for printing, `.obj` or `.glb` for color. For points in place of a surface, `export_points`.

To try it out, `list_examples` gives five sets of photos and a video that come with the app. When a
build fails or looks wrong, `read_log` has every step, its time and what the graphics card said; `of:
"window"` reads what the person's own window did.

Tell the person: pictures placed, closed or not, size, triangles, time.

## Quality

| Level | Pictures, at most | Triangles, about | Use it to |
|---|---|---|---|
| preview | 90 | 60,000 | Check that the photos work |
| low | 110 | 60,000, with photo color | Judge size and shape |
| medium | 140 | 250,000 | Print and hand in |
| high | 200 | 1,000,000 | Keep fine detail |
| extra | 320 | 4,000,000 | Get everything the photos hold |

`list_controls` has every advanced control with its range and its value at each level; pass
changes as `controls`. The source of truth is `crates/engine/src/quality.rs`.

For more points, pass `controls: {"again": 2}`: each second look measures every picture once more, with
what the others found as a guide. Every level has one, Extra has two. On a graphics card one adds
about a fifth to "Measuring depth"; on the processor alone nearer half to the whole build.

`controls: {"flash": true}` (command line: `--flash`) places all photos at once, the way of FlashSfM, in place of
one after the other. A graphics card does the comparing, and a Mac's chip the other heavy steps too. Use it for many photos, or when "Placing the photos" takes long. The scan is built from
somewhat fewer shared details, so leave it off for the finest result. If it places fewer than six of ten photos,
the usual way takes over. The report's `placed_by` says which one it was. Its authors say that it can
lose photos with repeating patterns or little overlap, so compare `placed` there.

## Points, and Gaussian splats

Both are apart from the way from photos to a model. Neither changes a scan.

- `export_points` writes a finished scan as a cloud of points, turned, cropped and at its size. `from: "surface"`
  spreads them evenly over the model; `"measured"` gives what the photos measured, with its gaps.
- `splats_to_points` reads a file of Gaussian splats (`.ply`, `.sog`, `.splat`, `.ksplat`, `.spz`) and writes points on the
  surface they show. It leaves out fog, insides, loose specks and the far background. `background: true` keeps the
  surroundings, `surface: false` keeps everything. Splats carry no scale, so neither does the cloud.

Both write `.ply`, `.xyz`, `.pcd`, `.las` or `.glb`. Every point has one plain color. `color: "#d08040"` gives all of them one,
`"none"` leaves color out, which makes a PLY file a tenth smaller. `count` is about how many points: 50,000 to 200,000 draw quickly
anywhere, 1,000,000 keeps fine detail. Ask what program the person will open it in before you pick a kind.

Command line: `points ID FILE` and `splats FILE FILE`.

## Cleaning up

`clean_scan` works on a finished scan, in seconds to a minute or two.

| `how` | What it does | Use it for |
|---|---|---|
| `tidy` | Drops loose pieces and spikes, closes holes, evens out noise, and leaves out triangles the shape doesn't need | Printing |
| `light` | The same, with about 10,000 triangles | Web pages, games, AR |
| `quads` | The same, as about 20,000 even four-sided faces. Only OBJ and PLY keep them four-sided | Blender, sculpting, CAD |

Single values go on top: `pieces` (percent of the largest), `spikes`, `holes`, `smooth` (0 to 10),
`faces` (`keep`, `fewer`, `triangles`, `quads`) and `count`. Color moves over. When triangles go, the
finer shape goes into a normal map that OBJ and GLB carry. It always starts from the model as
built, so trying again loses nothing, and `undo: true` brings that model back. Report `did`, which says
how far the surface moved, and look with `view_scan`.

On the command line: `roundabout-cli clean ID --how light --count 20000 --out model.glb`.

## Videos

Frames are looked at evenly, and the sharpest of each moment stays. Blurry, burnt-out and
standing-still moments go. `trim` limits it to part of the clip (`"3-42.5"`, in seconds).
`fps` sets how many frames a second are looked at; leave it out unless the clip is very short.

## Cutting out the object

| `cut_out` | Use it when |
|---|---|
| left out | Something small stands on a table or the ground. The surface is found and removed without it |
| `"auto"` | Other things end up in the model, and the object is in the middle of the photos |
| `{ "picture": path, "on": [[0.5, 0.4]] }` | The surest way. Points are [across, down] from 0 to 1; `off` marks what is not the object |
| `{ "words": "clay pot" }` | You know what it is, and SAM 3 is set up |

Add `turntable: true` when the camera stood still and the object was turned. If a cut-out
fails, the model is built without it and `advice` says why.

**SAM 3 has Meta's own license.** Only the person can accept it, in the app (Cut out the
object, Words) or with `roundabout-cli models get sam3` in a terminal. Never accept it for
them, and never create the note that says they did. `"auto"` and points use SAM 2 (Apache
2.0) and need nothing.

## When it goes wrong

| `code` | What to tell the person |
|---|---|
| `too-few` | Add photos until each part shows in at least three |
| `no-features`, `no-matches`, `no-cameras` | More overlap, even light, a patterned cloth or newspaper under the object |
| `no-depth` | Shiny, see-through or plain objects. Dust with powder, or use more light |
| `photos-disagree` | The object moved between photos. Build each position on its own |
| `no-ffmpeg` | Videos and HEIC photos need FFmpeg next to the app |

## Rules

- `delete_scan` and `delete_all_scans` delete for good. Only when the person asked for exactly that.
- `export_scan`, `export_points` and `splats_to_points` won't write over a file unless `replace` is true. Ask first.
- One build runs at a time.

## Working on the code

`crates/solvers` holds parts taken from other projects, `crates/engine` everything from files
to a finished model, `crates/app` the window, the command line and this server. Three rules
keep it simple: every control lives in the one table in `quality.rs`; every step has an
answer from the processor when a graphics card fails; nothing is downloaded without a click.

```sh
cargo test --profile quick                 # add ROUNDABOUT_ONNX=/path/to/libonnxruntime.so for the outline tests
cargo run --release --bin roundabout       # the window
cargo run --release --bin roundabout-cli -- help
```
