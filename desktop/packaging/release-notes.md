Photos or a video of a small object in, a closed 3D model out. Everything runs on your computer.

| Your computer | Download |
|---|---|
| Mac with an M1 or newer | `Roundabout-mac-apple-silicon.dmg` |
| Mac with an Intel processor | `Roundabout-mac-intel.dmg` |
| Windows 10 or 11, 64-bit | `Roundabout-windows-setup.exe` |
| Windows, without installing | `Roundabout-windows-portable.zip` |
| Linux, 64-bit (Ubuntu 22.04 or newer) | `Roundabout-linux.tar.gz` |

The Mac apps need macOS 13. Scans from an earlier version stay where they are.

## New in 0.3

- **More points.** Every picture's depth is measured a second time, now knowing what the other pictures found. On the example sets that gives 18 to 40% more points, and fewer stray ones on most of them. It adds about 8 seconds at Medium on an Apple silicon Mac, and more without a graphics card. **Second looks** in the advanced controls sets how often, and 0 goes back to one look.
- **Place all photos at once**, a new switch in the advanced controls. It follows [FlashSfM](https://github.com/harryzhangzhx/FlashSfM), written again for this app so that it needs no NVIDIA card. On a Mac its heaviest steps run on the graphics chip through Metal: on an M1, comparing and placing the 65 photos of the hound took 3 seconds, and 198 frames of a video 7. The whole hound at Medium took 60 seconds, where the usual way takes 79 or more. It is off unless you turn it on.
- **Clean up** a finished model, with one button each:
  - **Tidy up** takes away loose bits, spikes and noise, closes holes, and leaves out triangles that the shape doesn't need.
  - **Make it light** goes down to about 10,000 triangles, for web pages and games.
  - **Even squares** builds the surface from four-sided faces, for Blender and other editors.
- Color moves over, and OBJ and GLB keep the fine shape as a normal map. The model as built is kept, so **Undo the clean-up** brings it back.
- **Show the faces** draws the edges of the triangles or squares on the model.
- **Clouds of points**, apart from the rest, under **Settings > Point clouds** and in the advanced view of a model:
  - Save a scan as points, evenly over its surface or as the photos measured it.
  - Turn a file of **Gaussian splats** (`.ply`, `.sog`, `.splat`, `.ksplat`, `.spz`) into points on the surface it shows, without fog, insides and background.
  - Each point gets one plain color, all points share one, or there is none. Files are PLY, XYZ, PCD, LAS or GLB.
- Agents and the command line can do all of this too.

## The first start

The app isn't signed with a paid developer account, so your computer warns you once.

- **Mac:** open the dmg and drag Roundabout onto Applications. Open it there and close the warning. Then open **System Settings > Privacy & Security**, scroll down and press **Open Anyway**.
- **Windows:** open the installer. On the blue screen, press **More info**, then **Run anyway**. It installs for you alone and asks for no administrator.
- **Linux:** run `tar xzf Roundabout-linux.tar.gz`, then `roundabout/roundabout`. There is no warning.

## Not tested yet

- **A real graphics card on Windows.** The tests ran on a Windows computer without one. If a build stops or looks wrong, open the settings and set **Work on** to **Processor only**.
- **The real SAM 3 model.** Finding the object from words was only tried with a small stand-in. By itself and by clicking use SAM 2, which was tested.

If cutting out the object doesn't work on Windows, install Microsoft's [Visual C++ Redistributable](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist) first.

SAM runs on the processor on Windows and Linux. SAM 3 is not part of the download: it has [Meta's own license](https://github.com/ealitt/roundabout/blob/main/desktop/assets/SAM_LICENSE.txt), which the app shows before it downloads anything.

The full guide: [desktop/README.md](https://github.com/ealitt/roundabout/blob/main/desktop/README.md). For agents, `roundabout-cli mcp` is an MCP server: [desktop/AGENTS.md](https://github.com/ealitt/roundabout/blob/main/desktop/AGENTS.md). Roundabout is under the MIT license; the parts that come with it are listed in the `licenses` folder, and the photos in `examples/CREDITS.md`.
