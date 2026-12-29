// The companion app: Roundabout's own page, plus the one thing Safari keeps from web pages,
// the LiDAR. Everything else (merging, drawing, building, export) happens in the page.
import SwiftUI

@main
struct RoundaboutApp: App {
    var body: some Scene {
        WindowGroup {
            PageView()
                .ignoresSafeArea()
                .statusBarHidden()
        }
    }
}
