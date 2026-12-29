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
| Photos or frames placed | 60 | 80 | 100 | 150 | 250 |
| Depth maps made from them | 32 | 44 | 64 | 100 | 150 |
| Video frame size, long side | 1280 | 1600 | 1920 | 3840 | as recorded |
| Detail search, long side px | 1200 | 1600 | 2400 | 3200 | 4800 |
| Points per photo | 3,500 | 5,000 | 8,000 | 12,000 | 20,000 |
| Depth map, long side px | 400 | 560 | 800 | 1280 | 2000 |
| Photos compared per depth map | 4 | 5 | 7 | 8 | 10 |
| Triangles, about | 30,000 | 130,000 | 130,000 | 500,000 | 2,000,000 |
| Color | on points | photo, low | photo, medium | photo, full | photo, full |

Finding where each photo was taken is quick, and it fails when neighbors share too little.
So every level places many photos and makes the slow depth maps for the ones that
together see the most sides (`spreadViews`). With 32 photos at Preview, two real sets had
only 21 and 18 placed. With 54 and 60, they had 54 and 59.

These are first values. Tune them on real laptops (section 9), and change only the table.

## 6. How a build works

```
photos ─ choose ─ features ─ matching ─ cameras ─ depth ─ points      WebSfM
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
so there is no half-finished state to restore.

## 7. For agents

`list_examples` and `create_example_scan` open the bundled photo sets (`src/examples.js`).

The same actions three ways: buttons, `window.roundabout` (`src/api/page.js`), and the
MCP server (`mcp/`), which serves `dist/` on 127.0.0.1 and drives the installed Chrome.
19 tools. `AGENTS.md` is written for the agent that uses them, and `get_guide` returns it.
Two things are refused on purpose: a print file without a real size, and deleting
without the person's yes.

## 8. Tests

| What | How | Time |
|---|---|---|
| Geometry: table, object, cuts, closing, measuring | `npm test` | seconds |
| Geometry on a saved point cloud, for tuning | `node scripts/finish-offline.mjs <cloud.json> preview out.stl` | seconds |
| The build | `npm run build` | seconds |
| A whole scan through the MCP server | `node mcp/try.mjs <photos> preview <height mm> <folder>` | minutes |
| Screens | Screenshots at 390, 820, 1280, light and dark | a minute |

### Results so far (December 29, 2026)

All on a machine with four processor cores and **no graphics card**, through the MCP
server and the real app.

| Input | Level | Time | Placed | Closed | Shape error, middle value | Shape error, 90% under |
|---|---|---|---|---|---|---|
| **Real:** stone hound, 65 phone photos | Preview | 2 min 43 s | 60 of 60 | yes | 0.4% of its height | 2.2% |
| **Real:** stone hound, 65 phone photos | Low | 8 min 50 s | 60 of 60 | yes | 0.4% of its height | 2.3% |
| **Real:** Buddha head, 67 photos | Preview | 2 min 22 s | 59 of 60 | yes | no reference | |
| **Real:** Buddha head, 67 photos | Low | 7 min 10 s | 66 of 67 | yes | no reference | |
| Computer-made rock, 48 photos | Preview | 4 min 12 s | 48 of 48 | yes | 0.22 mm | 0.9 mm |
| Computer-made rock, 24 s video | Preview | 4 min 22 s | 54 of 54 | yes | 0.22 mm | 0.6 mm |

- **The hound** was compared with the model its photographer made in PhotoScan from 121 full-size photos, without the plinth, after the best fit of position and scale. So this is an error in shape, not in size, and that model has errors of its own.
- **The rock** is 93.8 × 81.8 × 95.8 mm and 338.2 cm³. Both models came out at 345 cm³, 2% too large, given only the height.
- The real photos are the bundled examples, 1600 and 1920 px on the long side.
- WebGPU was run once on an emulated card with ten small photos, to check that the path works.

**What the real photos changed.** The first version passed on the rock and failed on real
photos: 21 and 18 of 32 placed, and models full of background. Three fixes: many more photos
placed at each level, depth kept only when two other photos agree, and a table search that
doesn't depend on luck when the table is a small part of the picture.

**Don't turn the object over partway.** A museum set of a bronze axe was turned over halfway,
with a patterned scale card beside it that stayed put. Preview happened to place it well. Low
put the two halves in the wrong places, found no table, and then ran for minutes until the
memory was gone. Now a coarse surface is made first: contradicting points give about two
million triangles where an object gives 30,000, and the app stops there and says that the
photos don't agree. Joining two sides of an object is a feature for later.

**No real video yet.** Clearly licensed ones exist, and the build machine could not
download from their sites. Best first: TIP3D version 1 on Zenodo (10.5281/zenodo.20037904,
CC BY 4.0), 360° videos of small parts with a laser scan of each, so errors can be
measured. Then uCO3D (CC BY 4.0), phone videos around everyday objects.

Checked by hand in the same browser: a file that isn't a photo, photos with nothing on
them, stopping and starting again, deleting a scan, opening offline, a GitHub Pages style
address without the headers for threads, and writing all five file types.

**The live address** (December 29, 2026): the hound example ran there at Preview in a weak
cloud browser with no graphics card, in 7 min 24 s, 60 of 60 placed, 21,060 triangles. That
browser can't draw 3D, so the app now says so in place of an empty view.

**Not tested yet:** a real video, a real graphics card, Windows, Safari, a phone, Medium
and above, and whether a slicer likes the files. Nobody but its builder has used it.

## 9. What is left, in order

Each step ends with a check that a person or a session can run.

1. **A real laptop, and a real video.** Three objects: one easy (rough stone or wood), one with thin parts, one plain. Two laptops: a Mac with Apple silicon, a Windows laptop with Intel graphics. Write down time, photos placed, and size error against calipers for each level. *Check:* a table in this file, and Medium under 10 minutes on both.
2. **Tune the five levels** from that table. *Check:* each level is visibly better than the one before, and Preview is the fastest by far.
3. **HEIC photos in Chrome.** Safari opens them, Chrome does not. Today the app explains it. A decoder in WebAssembly would remove the most likely stumble for iPhone users. Choose a maintained one, check its license, load it only when a HEIC file arrives. *Check:* a folder straight from an iPhone works in Chrome on Windows.
4. **Class trial.** Two students, no help, one object each. Note every pause. *Check:* both export a sized 3MF.
5. **Video that wasn't filmed in order.** Two passes joined in one file already work through look-alike matching. Several separate videos do not. *Check:* two videos make one model.
6. **A mask for difficult backgrounds.** For a turntable, where the background stands still, the background must be hidden from matching. WebSfM has the tools for it, but they need a model download. *Check:* a turntable video makes a whole object.
7. **Hollows that no photo saw.** Today they are filled straight down. The table seen behind the object says where there must be air, so carve with it. *Check:* the test video's volume within 2%, and no pale patches along the test rock's base.
8. **iPhone LiDAR.** A web page can't reach the sensor. Import a mesh or point cloud from a scanning app to set the size without calipers. *Check:* a scan with LiDAR lands within 2% of the measured size.

## 10. Known limits

- Shiny, clear and plain white objects fail in every photogrammetry tool. Matte spray or tape marks help.
- A turntable with a still background fails today (step 6). Walk around the object instead.
- An object turned over partway through the photos fails, with a message. Use the photos of one side.
- Thin edges can keep a few bits of background color, as on the hound's ears and mouth at Low.
- The size is only as good as the one length you measure. Longer is better.
- Phones can take the photos and open the app, but have little memory. Preview and Low only.
- On GitHub Pages the first visit reloads once, to switch threads on.
- A hollow under an overhang that no photo saw is filled down to the table (step 7).
- The lowest few millimeters can pick up the table's color, in point colors and in the photo texture. On the test rock it shows as pale patches along the base (step 7).

## 11. Decisions that belong to the owner

- The name. "Roundabout" is a working name. It lives in `src/config.js`, `index.html`, `public/manifest.webmanifest`, `package.json`, `mcp/` and a few storage keys.
- A license for his own part (`NOTICE.md`).

## Sources

PhotoCatch: photocatch.app (guide and desktop pages), its App Store page, whatmakeart.com,
bearyday.com, 9to5mac.com. WebSfM: github.com/felixdahle/websfm at the pinned commit.
Layout: the six guides listed in `.claude/skills/calm-layout/SKILL.md`.
