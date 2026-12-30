Photos or a video of a small object in, a closed 3D model out. Everything runs on your computer.

| Your computer | Download |
|---|---|
| Mac, Apple silicon or Intel, from macOS 13 | `Roundabout-mac.zip` |
| Windows 10 or 11, 64-bit | `Roundabout-windows.zip` |
| Linux, 64-bit (Ubuntu 22.04 or newer) | `Roundabout-linux.tar.gz` |

## The first start

The app isn't signed with a paid developer account, so your computer warns you once.

- **Mac:** unzip it and open Roundabout. Close the warning, then open **System Settings > Privacy & Security**, scroll down and press **Open Anyway**.
- **Windows:** right-click the zip, choose **Extract All**, and open `roundabout.exe` in the new folder. On the blue screen, press **More info**, then **Run anyway**.
- **Linux:** run `tar xzf Roundabout-linux.tar.gz`, then `roundabout/roundabout`. There is no warning.

## Not tested yet

This is a first version. These parts have not been tried:

- **A real graphics card on Windows.** The tests ran on a Windows computer without one. If a build stops or looks wrong, open **Advanced** and set **Work on** to **Processor only**.
- **The real SAM 3 model.** Finding the object from words was only tried with a small stand-in. By itself and by clicking use SAM 2, which was tested.

If cutting out the object doesn't work on Windows, install Microsoft's [Visual C++ Redistributable](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist) first.

SAM runs on the processor on Windows and Linux in this version. SAM 3 is not part of the download: it has [Meta's own license](https://github.com/ealitt/roundabout/blob/main/desktop/assets/SAM_LICENSE.txt), which the app shows before it downloads anything.

The full guide: [desktop/README.md](https://github.com/ealitt/roundabout/blob/main/desktop/README.md). For agents, `roundabout-cli mcp` is an MCP server: [desktop/AGENTS.md](https://github.com/ealitt/roundabout/blob/main/desktop/AGENTS.md). Roundabout is under the MIT license; the parts that come with it are listed in the `licenses` folder.
