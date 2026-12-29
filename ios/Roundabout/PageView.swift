import ARKit
import SwiftUI
import WebKit

/// Where the page lives. Change this and WKAppBoundDomains in Info.plist together.
let pageAddress = URL(string: "https://ealitt.github.io/roundabout/")!

struct PageView: UIViewRepresentable {
    func makeCoordinator() -> Page { Page() }
    func makeUIView(context: Context) -> WKWebView { context.coordinator.view }
    func updateUIView(_ view: WKWebView, context: Context) {}
}

/// The web view, and the wire between the page and the LiDAR.
@MainActor
final class Page: NSObject, WKScriptMessageHandler, WKNavigationDelegate, WKUIDelegate, WKDownloadDelegate {
    let view: WKWebView
    private let camera = LidarCamera()
    private var saved: [WKDownload: URL] = [:]

    override init() {
        let settings = WKWebViewConfiguration()
        // Only the app's own site runs in here. That is also what lets it work offline.
        settings.limitsNavigationsToAppBoundDomains = true
        settings.allowsInlineMediaPlayback = true
        view = WKWebView(frame: .zero, configuration: settings)
        super.init()
        if ARWorldTrackingConfiguration.supportsFrameSemantics(.sceneDepth) {
            // The page shows its scan button when it finds this handler.
            settings.userContentController.add(self, name: "lidar")
            view.configuration.userContentController.add(self, name: "lidar")
        }
        view.navigationDelegate = self
        view.uiDelegate = self
        view.scrollView.contentInsetAdjustmentBehavior = .always
        camera.onFrame = { [weak self] frame in await self?.send(frame) }
        view.load(URLRequest(url: pageAddress))
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.frameInfo.isMainFrame, message.frameInfo.securityOrigin.host == pageAddress.host else { return }
        switch message.body as? String {
        case "start": camera.start()
        case "stop": camera.stop()
        default: break
        }
    }

    /// Returns once the page has worked through the frame, so frames never pile up.
    private func send(_ frame: [String: Any]) async {
        _ = try? await view.callAsyncJavaScript("await window.roundaboutLidar?.frame(frame)", arguments: ["frame": frame], in: nil, contentWorld: .page)
    }

    // Links to other sites open in Safari.
    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        if action.shouldPerformDownload { return .download }
        guard let url = action.request.url, let host = url.host, host != pageAddress.host, action.navigationType == .linkActivated else { return .allow }
        await UIApplication.shared.open(url)
        return .cancel
    }

    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for action: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        if let url = action.request.url { UIApplication.shared.open(url) }
        return nil
    }

    // An exported model: save it, then offer it to AirDrop, Files or a slicer.
    func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
        download.delegate = self
    }

    func download(_ download: WKDownload, decideDestinationUsing response: URLResponse, suggestedFilename: String) async -> URL? {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let file = folder.appendingPathComponent(suggestedFilename)
        saved[download] = file
        return file
    }

    func downloadDidFinish(_ download: WKDownload) {
        guard let file = saved.removeValue(forKey: download) else { return }
        let share = UIActivityViewController(activityItems: [file], applicationActivities: nil)
        share.popoverPresentationController?.sourceView = view
        share.popoverPresentationController?.sourceRect = CGRect(x: view.bounds.midX, y: view.bounds.midY, width: 1, height: 1)
        view.window?.rootViewController?.present(share, animated: true)
    }
}
