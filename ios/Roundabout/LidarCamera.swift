import ARKit
import CoreImage

/// Reads depth, picture and position from the LiDAR iPhone and passes them on one at a time.
/// Nothing is stored here and nothing leaves the phone.
final class LidarCamera: NSObject, ARSessionDelegate {
    /// Gets one frame in the form the page expects (ios/README.md). The next is read when it returns.
    var onFrame: (([String: Any]) async -> Void)?

    private let session = ARSession()
    private let queue = DispatchQueue(label: "roundabout.lidar")
    private let pictures = CIContext()
    private var busy = false
    private var count = 0
    /// Long side of the pictures: enough for color and for a photo build later.
    private let pictureSide: CGFloat = 1440

    override init() {
        super.init()
        session.delegate = self
        session.delegateQueue = queue
    }

    func start() {
        let settings = ARWorldTrackingConfiguration()
        settings.frameSemantics = .sceneDepth
        settings.worldAlignment = .gravity
        queue.async { self.busy = false }
        session.run(settings, options: [.resetTracking, .removeExistingAnchors])
    }

    func stop() { session.pause() }

    func session(_ session: ARSession, didUpdate frame: ARFrame) {
        guard !busy, let depth = frame.sceneDepth, let message = message(frame, depth) else { return }
        busy = true
        Task {
            await onFrame?(message)
            queue.async { self.busy = false }
        }
    }

    private func message(_ frame: ARFrame, _ depth: ARDepthData) -> [String: Any]? {
        guard let photo = jpeg(frame.capturedImage) else { return nil }
        let width = CVPixelBufferGetWidth(depth.depthMap)
        let height = CVPixelBufferGetHeight(depth.depthMap)
        let lens = frame.camera.intrinsics
        let m = frame.camera.transform.columns
        let size = frame.camera.imageResolution
        var limited = false
        if case .normal = frame.camera.trackingState {} else { limited = true }
        count += 1
        var out: [String: Any] = [
            "id": String(format: "%05d", count),
            "width": width,
            "height": height,
            "depth": millimeters(depth.depthMap).base64EncodedString(),
            "photo": photo.base64EncodedString(),
            "photoSize": [Double(size.width), Double(size.height)],
            "lens": [lens.columns.0.x, lens.columns.1.y, lens.columns.2.x, lens.columns.2.y].map(Double.init),
            // Camera to world, row by row.
            "pose": [
                m.0.x, m.1.x, m.2.x, m.3.x,
                m.0.y, m.1.y, m.2.y, m.3.y,
                m.0.z, m.1.z, m.2.z, m.3.z,
                m.0.w, m.1.w, m.2.w, m.3.w,
            ].map(Double.init),
            "tracking": limited ? "limited" : "normal",
        ]
        if let sure = depth.confidenceMap { out["confidence"] = bytes(sure).base64EncodedString() }
        return out
    }

    /// The sensor's meters as whole millimeters, two bytes each, 0 where nothing was measured.
    private func millimeters(_ map: CVPixelBuffer) -> Data {
        CVPixelBufferLockBaseAddress(map, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(map, .readOnly) }
        let (width, height, stride) = (CVPixelBufferGetWidth(map), CVPixelBufferGetHeight(map), CVPixelBufferGetBytesPerRow(map))
        guard let base = CVPixelBufferGetBaseAddress(map) else { return Data() }
        var out = [UInt16](repeating: 0, count: width * height)
        for y in 0..<height {
            let row = (base + y * stride).assumingMemoryBound(to: Float32.self)
            for x in 0..<width where row[x].isFinite && row[x] > 0 {
                out[y * width + x] = UInt16(min(row[x] * 1000, 65_535))
            }
        }
        return out.withUnsafeBytes { Data($0) }
    }

    private func bytes(_ map: CVPixelBuffer) -> Data {
        CVPixelBufferLockBaseAddress(map, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(map, .readOnly) }
        let (width, height, stride) = (CVPixelBufferGetWidth(map), CVPixelBufferGetHeight(map), CVPixelBufferGetBytesPerRow(map))
        guard let base = CVPixelBufferGetBaseAddress(map) else { return Data() }
        var out = Data(capacity: width * height)
        for y in 0..<height { out.append((base + y * stride).assumingMemoryBound(to: UInt8.self), count: width) }
        return out
    }

    private func jpeg(_ buffer: CVPixelBuffer) -> Data? {
        let full = CIImage(cvPixelBuffer: buffer)
        let k = min(1, pictureSide / max(full.extent.width, full.extent.height))
        let small = full.transformed(by: CGAffineTransform(scaleX: k, y: k))
        guard let color = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        let quality = CIImageRepresentationOption(rawValue: kCGImageDestinationLossyCompressionQuality as String)
        return pictures.jpegRepresentation(of: small, colorSpace: color, options: [quality: 0.8])
    }
}
