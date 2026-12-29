# Build guide

For a Claude Code session, or a person, that continues this project. It holds the
research, the plan, the reasons, and what is left. `CLAUDE.md` has the daily rules.

## 1. What this is for

It is for a digital fabrication class that scans small objects and prints them.
PhotoCatch makes that easy, but only on a Mac. The Windows tools are too technical to
teach. So: one web page, the same on Mac and Windows, that a student understands without
a lesson.

**Done means:** a student who has never scanned anything opens a link, drops in photos,
presses one button, and gets a file that prints at the right size.

**Not the goal:** mapping, drones, people, rooms, survey accuracy, cloud processing.

## 2. How PhotoCatch works, and what we take from it

Studied on December 28, 2026, from its own guide, the App Store page and four write-ups.

| PhotoCatch | What we do |
|---|---|
| Opens on three big choices: Photos, Video, Multimedia (paid) | One drop zone that takes photos, a folder or a video |
| Video: trim, a frame interval slider, "Using N images" | No slider. The quality level sets the count, and the sharpest frames are picked. Any frame can be left out by hand |
| Quality: Preview, Reduced, Medium, Full, Raw | Preview, Low, Medium, High, Extra high. "Reduced" and "Raw" confuse people |
| Advanced hides sample ordering, feature sensitivity, object masking | The first two are worked out. Only Remove the table and Flat, closed base remain |
| One button, Create Model | The same words |
| Result: turn, move, crop, export USDZ, OBJ, PLY | Size, Crop, Turn. Export 3MF, STL, OBJ, GLB, USDZ |
| Measuring is paid | Size comes first, because a print without it is wrong |
| Warns under 20 photos | The same |

What its reviews complain about, and the answer here:

- *It ran for an hour and failed with no reason.* Every stop has a cause and a next step (`src/engine/errors.js`), and Preview catches most of them early.
- *Preview took as long as High.* Preview uses fewer photos, smaller photos and a faster method.
- *No idea how long it will take.* A time appears only after this device has really run that level. Never invent one.

## 3. Why WebSfM is the base

The survey is in the feasibility write-up. In short: WebSfM (MIT, Felix Dahle) is the
only open project found that goes from photos to a textured mesh inside a browser, with
WebGPU and a WebAssembly path for machines without it. It is a full survey tool, with
hundreds of settings. We keep its engine and none of its interface.

**How the fork works.** `scripts/sync-engine.mjs` downloads one pinned commit, follows
every import from the 21 modules we use, and copies only those files to `engine/`. Its
own interface, map, assistant, German text and learned models stay behind. The whole
built app is about 7 MB.

- Never edit `engine/`. A change we need is a checked text replacement in `PATCHES`. If upstream changed that text, the sync fails and says so.
- To take a new version: change `COMMIT`, run `npm run sync-engine`, then all of section 8.
- Three packages are replaced by small stand-ins (`src/engine/stubs/`): the machine learning runtime, SQLite and the map projection list. None of our steps reach them.

## 4. The screens

Four screens, one job each. The supporting-pane layout (main area, 360 px side) from the
`calm-layout` skill, stacked under 900 px.

1. **Add.** One drop zone, then your scans, then three short tips on taking photos.
2. **Set up.** Photos on the left. On the right the ring, the five levels, Create model. Nothing else is needed.
3. **Building.** The points appear as they are found. Seven stages in plain words, one bar, Stop.
4. **Model.** The object on a cutting mat with a millimeter grid. Prepare (Size, Crop, Turn), then Export.

**The ring** is the one drawing that belongs to this app. Each tick is a photo, in the
order of your walk around the object. Gray ticks are left out. While it builds, ticks
turn green as each photo's position is found, so a gap in the ring is a gap in the walk.

**The look** is a cutting mat under studio light: cool gray, mat green for actions, amber
for measuring and cutting. Green never marks anything but an action or a success.

Rules that came up while building:

- Technical words never appear: no "sparse", "dense", "mesh density", "SfM".
- A photo that a level doesn't need is dimmed and unlabelled. A photo left out for a reason says the reason.
- Deleting asks in place, with "Keep" beside it.
- Every control works by keyboard. The arrow keys turn the model.

## 5. The five levels

The table is `src/engine/quality.js`. Depth is most of the
work, and each step asks for three to six times more of it.

| | Preview | Low | Medium | High | Extra high |
|---|---|---|---|---|---|
| Photos placed (a video: a third more frames) | 90 | 110 | 140 | 180 | 250 |
| Depth maps made from them | 32 | 44 | 64 | 100 | 150 |
| Video frame size, long side | 1280 | 1600 | 1920 | 3840 | as recorded |
| Detail search, long side px | 1200 | 1600 | 2400 | 3200 | 4800 |
| Points per photo | 3,500 | 5,000 | 8,000 | 12,000 | 20,000 |
| Depth map, long side px | 400 | 560 | 800 | 1280 | 2000 |
| Photos compared per depth map | 4 | 5 | 7 | 8 | 10 |
| Triangles, about | 30,000 | 130,000 | 130,000 | 500,000 | 2,000,000 |
| LiDAR alone: cells per side of the volume | 128 | 144 | 176 | 208 | 256 |
| Color | on points | photo, low | photo, medium | photo, full | photo, full |

Finding where each photo was taken is quick, and it fails when neighbors share too little.
So every level places many photos and makes the slow depth maps for the ones that
together see the most sides (`spreadViews`). With 32 photos at Preview, two real sets had
only 21 and 18 placed. With 54 and 60, they had 54 and 59.

At 60 photos, Preview placed only 50 of a skull's and told people that their photos were bad,
when it had skipped some that would have joined them. Since matching got faster, it takes 90.

These are first values. Tune them on real laptops (section 9), and change only the table.

## 6. How a build works

```
photos ─ choose ─ features ─ matching ─ cameras ─ depth ─ points      WebSfM (cameras: our order of work)
                                                              │
        find the table ─ keep the object ─ add an underside ◄─┘       src/geometry
                              │
                              ▼
                       surface (Poisson)                               WebSfM
                              │
        cut flat at the table ─ close ─ drop crumbs                    src/geometry
                              │
                              ▼
                        photo texture                                  WebSfM
```

What our own steps do, since WebSfM has no idea of "an object on a table":

- **The outline** (`src/engine/halo.js`): depth matching glues a rim of background to an object's edge. Pixels just inside a jump in depth that have the color of what lies behind are dropped, before the points are made.
- **Where to look** (`cameras.js`): the point nearest to all viewing directions is the object. A box around it limits all later work, which also makes it faster.
- **The table** (`table.js`, `findTable`): the widest flat patch with every camera in front and almost nothing behind. It does not assume that photos are upright. The table can be under a tenth of the points, so it takes many tries, and a test holds it to the same answer every time.
- **The object** (`isolateObject`): points above the table, grouped by touching cells. The cells are small, so specks of background near an outline stay apart. The largest group near the middle wins, with close parts of real size.
- **Scraps of table** (`lowStrays`): near the contact line, photos mix object and table into thin flaps. In the lowest third, small areas that have the table's color, or too few points, are dropped. An object the color of its table loses nothing.
- **The underside** (`footprint`): no photo sees it. The lowest slice of the object, filled in, becomes a patch of points facing down.
- **Flat and closed** (`solid.js`): the surface is cut at the table and the cut is filled. Every cut in the app closes this way, so a cropped model still prints.

The result is stored in the scan's own units with the edits kept apart
(`src/geometry/model.js`). Every export starts from `finished()`: turn, crop, close,
scale to millimeters, centre, stand on zero.

**Where things live.** Scans are in IndexedDB. WebSfM's working files are in the browser's
private file system and are deleted after each build. A rebuild starts from the photos,
so there is no half-finished state to restore. A tab closed during a build leaves those
files behind; the next visit clears them, unless a build runs in another tab (`roundabout-build`
lock). `src/store/room.js` measures and clears what the app keeps: scans, outline models and
leftovers. It touches only this app's own data, since every page on the same github.io
address shares one browser storage.

### Finding where the photos were taken

WebSfM's solvers stay (relative pose, pose from points, bundle adjustment). The order of work
around them is ours (`src/engine/sparse/`), after the design notes that Spirula Studio publishes
for its own version, which in turn follow COLMAP:

- **Which photos to compare** (`shortlist.js`, past 100 photos): two rounds on each photo's largest features, then the best 32 partners of each photo. Up to 100 photos, WebSfM's quick test of every pair does the same job faster.
- **Which photo next** (`spread.js`): the one whose known points cover most of its picture, ranked again after every photo. A pose from points in one corner is weak, however many there are.
- **Which point a feature is** (`grow.js`): the photos that know the feature vote. A tie waits.
- **When a pose counts**: at least 15 points fit, and a quarter of those that the pose could see at all. Three tries per photo, and three more once the model has settled.
- **Points from all photos that see them** (`points.js`): every pair of views proposes, most agreement wins, wrong matches fall out.
- **Solving**: the six closest photos after each one, everything when the model has grown by half. Photos that a solve leaves nearly without points go back in the pool.
- **A photo that shares nothing with the model yet** can still be placed by two neighbors, or by one and three known points.

Measured on nine photo sets at Preview, on four cores with no graphics card. The old order of
work is WebSfM's own:

| Photos given | Placed before | Placed now | Time for this step, all nine sets |
|---|---|---|---|
| All, up to 80 | 621 of 632 | 622 of 632 | 85 s before, 95 s now |
| 30 | 167 of 270 | 176 of 270 | 55 s before, 48 s now |
| 20 | 73 of 180 | 86 of 180 | 53 s before, 48 s now |

So the gain is in thin sets, and a full set takes about a second longer. Two sets did not gain:
a skull stays at 4 of 30 and 0 of 20, and the axe went from 4 to 3 of 20. On most sets the photos land within
1% of where the full set puts them. The axe, filmed in two passes that share little, is the weak
one: the two versions disagree there. Runs at twice the picture size agree with 40 and 44 of the
new positions, and with 33 and 34 of the old. There is no surveyed truth for any of these sets.

The hound's model did not gain. In three pairs of builds (60, 50 and 40 photos) its middle error
was 0.46, 0.47 and 0.47% of its height, against 0.43, 0.44 and 0.47% before, in the same time. The
difference sits at its feet, where the plinth is taken away. *Next:* find out why.

With 116 photos, the shortlist compares 989 of 6,670 pairs. Matching then took 30 s, against 42 s
with WebSfM's similar-photo search and 28 s for its test of every pair, so it pays off only with
more photos than that.

No code came from Spirula Studio, since its license (GPLv3) would bind this project.

**A graphics card that goes quiet.** A card can stop answering without an error, and the build
then waits forever. Every wait on it is timed (`src/engine/watch.js`). After a minute of
silence the card is left alone until the page is reloaded, and the processor carries on. The
outline tools do the same. Every step shows a count that moves, so slow and stuck look different.

### Where the speed comes from

Four fifths of a build was depth, and without a graphics card that ran on one core at a time.
What changed, measured on four cores with no graphics card:

| Step | Before | Now | How |
|---|---|---|---|
| Depth | 155 s | 18 s | Own Rust kernel (`wasm/kernels/src/depth.rs`): each window is prepared once, four pixels at a time with SIMD. One map per core, all cores |
| Matching | 11 s | about 3 s | Own kernel (`matching.rs`): whole numbers in place of floats. The matches are identical |
| A video's first look | 83 s | 31 s | Three readers at once |
| Whole Preview of the hound | 163 s | 49 s | |

On a graphics card, depth already ran there. Its shader now prepares each window once and
skips pixels that never see the object (about 1.6 times faster on an emulated card). Keypoints
run there too (`src/engine/sift/`), but only where a first photo shows that the card is faster
than all cores together and finds at least 85% of the same points. Every kernel and shader has
the old code to fall back to. **None of the graphics card work has run on a real card yet.**

A faster kernel has to give the same model. On the hound, the middle shape error was 0.43% of
its height before and after. `tests/unit/kernels.test.js` checks the kernels against a
scene with known depth and against the plain rule, and `tests/browser/depth.html` and
`sift.html` compare them with the engine's on any computer.

### What was never seen

A closed surface over a side that no photo saw is a balloon, and a large opening fills the
empty space with millions of triangles. A first, coarse surface shows both. Then only the
surface near the points is kept, small holes are closed, and what remains open becomes a wall
of even thickness (`thicken` in `solid.js`), with a sentence in the report about it. The report's `unseenShare` says how much of the
coarse surface had no point near it.

### Cutting out the object

`src/segment/`. Off by default, because it adds a download and some seconds.

- **The outlines** come from SAM 2.1 tiny (Meta, Apache 2.0, 77 MB at half precision) on ONNX Runtime Web, on the graphics card where there is one.
- **Nobody clicks on every photo.** After the cameras are placed, points already found on the object are drawn into up to 32 photos (10 without a graphics card), and those are the clicks (`prompts.js`). They are taken from deep inside the shape: near the edge, SAM outlines the background.
- **The box is only a hint.** Held to a box that misses a part no photo measured, SAM returns a torn outline. `cut` in `sam.worker.js` therefore asks with a roomier box and with none, keeps the smooth and sure answer, and feeds it back once.
- **A click** outlines one photo, and that photo's points carry it to the others. **A word** is found in a few photos by Grounding DINO tiny (Apache 2.0, about 195 MB, straight from Hugging Face), then goes on like a click.
- **A turntable** (Advanced, "The object turned, not the camera"): the background is painted gray before anything else looks at the photos.

**What outlines do for the surface** (`src/geometry/carve.js`). A surface fitted to points has nothing
to go by where no photo found any. But every photo also shows where the object is *not*:
outside its outline, and in front of whatever it saw. A grid of cells keeps what no photo rules
out, and its outside gives points for the larger missing parts. Small gaps are left to the
surface fit, which closes them more smoothly. One wrong outline can't cut anything away: a few
must agree. Without outlines nothing is filled. That was tried with lines of sight and a
shrink-wrap, and it doubled the hound's error (0.46% to 0.90%). With outlines the error went down.

### When a step fails

A build used to stop at the first failed step, even with every camera in place. Now
(`EASES` in `pipeline.js`) it goes on from the cameras with less: every second pixel, every
third, depth pictures of 800 px, and last 480 px on the processor alone with points that two
photos agree on. The surface steps down in the same way. The report says when that happened
and why (`builtWithLessDetail`), and a build that still fails shows the engine's own reason.

The clay pot at High failed this way on the owner's computer, after every camera was in place.
The same failure came back here in a private window: depth pictures wait in the browser's
storage, 1.5 GB of them for 80 photos at High, and the browser refused the 53rd. The build now
looks at the room first and picks a size that fits, and goes on with smaller ones if the
browser still refuses.

Safari and Firefox don't tell a page how much memory there is, and the engine then plans with
2 GB. A desktop browser now gets 4 GB, and **Memory to use** under Advanced sets it by hand.

### What others do (looked up December 29, 2026)

| Tool | How it gets a surface | What we took |
|---|---|---|
| Spirula Studio (GPLv3) | Gaussian splats, with automatic masks, then a mesh | Masks before the surface, and the order of work for placing photos. No code: its license would bind this project |
| KIRI Engine (service) | Photogrammetry with object masking, and a neural surface for shiny things, in the cloud | Masking |
| Metashape | Masks as limits in space ("strict volumetric masks") | The carving above |
| OpenMVS (AGPL) | Tetrahedra cut by what each photo saw | Lines of sight. No code, same reason |
| PoissonRecon (MIT) | The surface fit the engine already has | Kept, now fed with points where it used to guess |

Splats and neural surfaces need a strong graphics card for many minutes per object. That is
the opposite of a quick preview on a class laptop, so they are not in.

**SAM 3** finds things by word in one model. It is about 770 MB per computer and comes under
Meta's own SAM License, which binds whoever uses it. It is not included: that is the owner's choice.

### LiDAR

What an iPhone allows (researched December 29, 2026):

- **Safari has no way to LiDAR for web pages.** It has no WebXR on iPhone up to iOS 27, and every iPhone browser uses Safari's engine. WebKit has said it supports the idea of WebXR, with no date. Chrome on Android offers depth to web pages, so a live scan without an app could come there first.
- Services that bridge the gap through an App Clip give positions, not depth.
- So there are two ways in, and both end in the same code (`src/lidar/`):
  1. **A recording** from a free app: 3d Scanner App ("All Data") or Stray Scanner. `recording.js` reads depth, confidence, camera positions and photos, and ignores the place.
  2. **Live**, in the companion app in `ios/`. It shows this page and passes frames to `live.js`. The page merges them, draws the shape on the camera picture, and builds it at Finish.

Depth pictures are merged into a volume of distances (`fuse.rs`): noise averages out, and what
one picture got wrong is carved away by the others. The table, the object and the closing are
the same steps as for photos. With `from: photos`, `alignCameras` lines the camera positions
found from the photos up with the phone's own. That gives the size, and up, and lets LiDAR
points fill the gaps (`fill.js`).

LiDAR sees about 1 cm. Things smaller than a shoebox need the photos.

## 7. For agents

`list_examples` and `create_example_scan` open the bundled scans (`src/examples.js`).

The same actions three ways: buttons, `window.roundabout` (`src/api/page.js`), and the
MCP server (`mcp/`), which serves `dist/` on 127.0.0.1 and drives the installed Chrome.
23 tools. `AGENTS.md` is written for the agent that uses them, and `get_guide` returns it.
Two things are refused on purpose: a print file without a real size, and deleting
without the person's yes.

## 8. Tests

| What | How | Time |
|---|---|---|
| Geometry: table, object, cuts, closing, measuring | `npm test` | seconds |
| Geometry on a saved point cloud, for tuning | `node scripts/finish-offline.mjs <cloud.json> preview out.stl` | seconds |
| The build | `npm run build` | seconds |
| A whole scan through the MCP server | `node mcp/try.mjs <photos> preview <height mm> <folder>` | minutes |
| Kernels and shaders on a real computer | `npm run dev`, then open `/tests/browser/depth.html` and `sift.html` | a minute |
| The iPhone app compiles | GitHub Actions, on a change in `ios/` | minutes |
| Screens | Screenshots at 390, 820, 1280, light and dark | a minute |

### Results so far (December 29, 2026)

All on a machine with four processor cores and **no graphics card**, through the MCP
server and the real app.

| Input | Level | Time | Placed | Closed | Shape error, middle value | Shape error, 90% under |
|---|---|---|---|---|---|---|
| **Real:** stone hound, 65 phone photos | Preview | 49 s | 60 of 60 | yes | 0.43% of its height | 2.2% |
| **Real:** stone hound, outlines on | Preview | 2 to 3 min | 60 of 60 | yes | 0.41% of its height | 2.0% |
| **Real:** stone hound, 65 phone photos | Low | 2 min 0 s | 60 of 60 | yes | 0.41% of its height | 2.3% |
| **Real:** Buddha head, 67 photos | Preview | 41 s | 67 of 67 | yes | no reference | |
| **Real:** clay pot, 80 phone photos | Preview | 1 min 10 s | 80 of 80 | yes | no reference | |
| **Real:** clay pot, 80 phone photos | Medium | 8 min 36 s | 80 of 80 | yes | no reference | |
| **Real:** skull, 72 photos | Preview | 43 s | 67 of 72 | yes, but its top is guessed | no reference | |
| **Real:** skull, outlines on | Preview | 2 min 27 s | 67 of 72 | yes, whole top | no reference | |
| **Real:** skull, 72 photos | Low | 2 min 14 s | 70 of 72 | yes, but its top is guessed | no reference | |
| **Real:** small drone, a video | Preview | 59 s | 95 of 95 | yes, thin arms come out rough | no reference | |
| **Real:** chair, LiDAR alone | Preview | 4 s | no photos needed | yes | no reference | |
| **Real:** chair, LiDAR alone | Medium | 15 s | no photos needed | yes | no reference | |
| **Real:** chair, its 24 photos sized by LiDAR | Preview | 55 s | 24 of 24 | yes, rough where few photos looked | no reference | |
| Computer-made rock, 48 photos | Preview | 1 min 34 s | 48 of 48 | yes | not measured again, 0.22 mm before | |

- **The hound** was compared with the model its photographer made in PhotoScan from 121 full-size photos, without the plinth, after the best fit of position and scale. So this is an error in shape, not in size, and that model has errors of its own.
- **The rock** is 93.8 × 81.8 × 95.8 mm and 338.2 cm³. Both models came out at 345 cm³, 2% too large, given only the height.
- The real inputs are the bundled examples. The photos are 1600 and 1920 px on the long side.
- Earlier on the same day, before the speed work, the hound took 2 min 43 s at Preview and 8 min 50 s at Low.
- **With outlines** the hound is also more complete: 90% of the reference lies within 0.8% of the model, where it was 1.3% without them. The time is without a graphics card, at 8 seconds an outline.
- **The skull** shows what photos from the side alone do: none look down on it, and the crown is plain white. The face is sharp, and the crown is a guess with a bump on it.
- Repeated runs differ by about a tenth of a percent in shape, and by 10 to 20 s when the computer does other work.
- WebGPU was run once on an emulated card with ten small photos, to check that the path works.

**What the real photos changed.** The first version passed on the rock and failed on real
photos: 21 and 18 of 32 placed, and models full of background. Three fixes: many more photos
placed at each level, depth kept only when two other photos agree, and a table search that
doesn't depend on luck when the table is a small part of the picture.

**Don't turn the object over partway.** A museum set of a bronze axe was turned over halfway,
with a patterned scale card beside it that stayed put. The halves end up in the wrong places.
Joining two sides of an object is a feature for later.

Checked by hand in the same browser: a file that isn't a photo, photos with nothing on
them, stopping and starting again, deleting a scan, opening offline, a GitHub Pages style
address without the headers for threads, and writing all five file types.

**The live address** (December 29, 2026): the hound example ran there at Preview in a weak
cloud browser with no graphics card, in 7 min 24 s, 60 of 60 placed, 21,060 triangles. That
browser can't draw 3D, so the app now says so in place of an empty view.

**Not tested yet:** a real graphics card, Windows, Safari, a phone, the companion app on an
iPhone (it compiles, and its page was tested by playing back a real LiDAR scan), Stray Scanner
files from a real phone (only files made to its description), High and above, and whether a
slicer likes the files. Nobody but its builder has used it.

## 9. What is left, in order

Each step ends with a check that a person or a session can run.

1. **A real laptop.** Three objects: one easy (rough stone or wood), one with thin parts, one plain. Two laptops: a Mac with Apple silicon, a Windows laptop with Intel graphics. Write down time, photos placed, and size error against calipers for each level. *Check:* a table in this file, and Medium under 10 minutes on both.
2. **Tune the five levels** from that table. *Check:* each level is visibly better than the one before, and Preview is the fastest by far.
3. **HEIC photos in Chrome.** Safari opens them, Chrome does not. Today the app explains it. A decoder in WebAssembly would remove the most likely stumble for iPhone users. Choose a maintained one, check its license, load it only when a HEIC file arrives. *Check:* a folder straight from an iPhone works in Chrome on Windows.
4. **Class trial.** Two students, no help, one object each. Note every pause. *Check:* both export a sized 3MF.
5. **Video that wasn't filmed in order.** Two passes joined in one file already work through look-alike matching. Several separate videos do not. *Check:* two videos make one model.
6. **Outlines on a real graphics card.** Turn on Find it for me on both laptops. *Check:* the outline step under 30 s, and a turntable video makes a whole object.
7. **Hollows that no photo saw.** Today they are filled straight down. The table seen behind the object says where there must be air, so carve with it. `carve.js` does this when outlines are on. *Check:* the test video's volume within 2%, and no pale patches along the test rock's base.
8. **The companion app on an iPhone.** Install it from `ios/`, scan one large and one small object, and compare with a tape measure. *Check:* both within 2%, and the picture keeps up while walking.

## 10. Known limits

- Shiny, clear and plain white objects fail in every photogrammetry tool. Matte spray or tape marks help.
- A turntable with a still background fails unless you say so under Advanced. Walking around the object is still better.
- An object turned over partway through the photos fails. Use the photos of one side.
- Thin edges can keep a few bits of background color, as on the clay pot's rim at Preview.
- The size is only as good as the one length you measure. Longer is better.
- Phones can take the photos and open the app, but have little memory. Preview and Low only.
- On GitHub Pages the first visit reloads once, to switch threads on.
- A hollow under an overhang that no photo saw is filled down to the table (step 7).
- The lowest few millimeters can pick up the table's color, in point colors and in the photo texture. On the test rock it shows as pale patches along the base (step 7).

## 11. Decisions that belong to the owner

- SAM 3: 770 MB and Meta's own license, for one model that takes words. See section 6.
- The name. "Roundabout" is a working name. It lives in `src/config.js`, `index.html`, `public/manifest.webmanifest`, `package.json`, `mcp/` and a few storage keys.

## Sources

PhotoCatch: photocatch.app (guide and desktop pages), its App Store page, whatmakeart.com,
bearyday.com, 9to5mac.com. WebSfM: github.com/felixdahle/websfm at the pinned commit.
Layout: the six guides listed in `.claude/skills/calm-layout/SKILL.md`.
