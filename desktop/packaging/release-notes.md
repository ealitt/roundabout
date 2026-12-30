Photos or a video of a small object in, a closed 3D model out. Everything runs on your computer.

| Your computer | Download |
|---|---|
| Mac with an M1 or newer | `Roundabout-mac-apple-silicon.dmg` |
| Mac with an Intel processor | `Roundabout-mac-intel.dmg` |
| Windows 10 or 11, 64-bit | `Roundabout-windows-setup.exe` |
| Windows, without installing | `Roundabout-windows-portable.zip` |
| Linux, 64-bit (Ubuntu 22.04 or newer) | `Roundabout-linux.tar.gz` |

The Mac apps need macOS 13. Scans from an earlier version stay where they are.

## New in 0.2

- **Extra models show up.** Very large models were built and saved, but the 3D view stayed empty. Open the scan again in this version. There is no need to build it again.
- **No more stop while coloring.** Now and then a large model ended with an error in its last step.
- **A graphics chip that drops its work** is noticed now. The step is tried again, and the processor takes over if it happens twice.
- **Cutting out the object is quicker** where SAM runs on the processor: it outlines 12 photos there in place of 32.
- **Six example scans** come with the app, with their credits.
- **An app for Apple silicon alone.** Measuring depth, the longest step, takes about a fifth less time on its graphics chip.
- **Look at your pictures large**, and go through them with the left and right keys. The tick on a picture leaves it out.
- **Settings**, behind the cog: light or dark, and the toolbar on the left or the right.
- **A log** of every step with its time and memory, to see where a build gets stuck. Turn it on in the settings.
- A new logo, icons, and buttons that react to the pointer.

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
