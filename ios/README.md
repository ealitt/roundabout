# The companion iPhone app

Safari gives web pages no way to read LiDAR. This small app closes that gap: it shows the same
Roundabout page, and hands it what the LiDAR sees while you walk around the object. The page
does everything else, so an update of the site updates the app too.

It needs an iPhone Pro (12 Pro or later) or an iPad Pro (2020 or later) with iOS 17 or later.

## Put it on your phone

You need a Mac with Xcode 16 or later. A free Apple account works; the app then runs for seven
days before you install it again. A paid developer account lasts a year and can share the app
with a class through TestFlight.

1. Open `ios/Roundabout.xcodeproj` in Xcode.
2. Select the Roundabout target, then Signing & Capabilities, and pick your team. If Xcode says
   the bundle identifier is taken, change it to one of your own.
3. Connect the phone, choose it at the top, and press Run.
4. In the app, tap Scan with LiDAR.

For a copy of the site at another address, change `pageAddress` in `Roundabout/PageView.swift`
and `WKAppBoundDomains` in `Info.plist` together.

## What passes between the app and the page

The page looks for `window.webkit.messageHandlers.lidar`. It sends `"start"` and `"stop"`. The
app then calls `window.roundaboutLidar.frame(frame)` and waits for it to finish before it reads
the next frame:

| Key | Meaning |
| --- | --- |
| `id` | A name for the frame |
| `width`, `height` | Size of the depth picture |
| `depth` | Whole millimeters, 2 bytes each, low byte first, as base64. 0 = not measured |
| `confidence` | One byte per pixel, 0 to 2, as base64. May be missing |
| `photo` | JPEG as base64 |
| `photoSize` | Width and height that `lens` belongs to |
| `lens` | Focal lengths and center: fx, fy, cx, cy |
| `pose` | ARKit camera to world, 16 numbers, row by row, in meters |
| `tracking` | `normal` or `limited`. Limited frames are drawn but not used |

Any other app that shows the page can offer the same handler.
