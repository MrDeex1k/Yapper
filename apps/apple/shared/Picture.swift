import ImageIO
import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// An image from a message, decoded no larger than it is shown.
struct Picture: View {
    @EnvironmentObject private var model: CommunityModel
    @Environment(\.displayScale) private var displayScale
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let file: Attachment
    /// The longest edge on screen.
    let points: CGFloat
    let failed: () -> Void
    @State private var image: CGImage?

    var body: some View {
        ZStack {
            Color.clear
            if let image { Image(decorative: image, scale: 1).resizable().scaledToFit() }
        }
        .task(id: "\(file.id) \(reduceMotion)") {
            let path = try? await model.client.image(attachment: file)
            guard !Task.isCancelled else { return }
            guard let path, let decoded = await decode(URL(filePath: path)) else { failed(); return }
            image = decoded.first
            guard decoded.animated, !reduceMotion else { return }
            for await frame in frames(URL(filePath: path)) { image = frame }
        }
    }

    private func decode(_ url: URL) async -> (first: CGImage, animated: Bool)? {
        // A larger image can take too much memory.
        let edge = min(4096, points * displayScale)
        return await Task.detached {
            guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
                  let first = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                      kCGImageSourceCreateThumbnailFromImageAlways: true,
                      // Cameras store how the image was held instead of turning it.
                      kCGImageSourceCreateThumbnailWithTransform: true,
                      kCGImageSourceShouldCacheImmediately: true,
                      kCGImageSourceThumbnailMaxPixelSize: edge,
                  ] as CFDictionary) else { return nil }
            return (first, CGImageSourceGetCount(source) > 1)
        }.value
    }

    private func frames(_ url: URL) -> AsyncStream<CGImage> {
        AsyncStream(bufferingPolicy: .bufferingNewest(1)) { stream in
            let options = [kCGImageAnimationLoopCount: Double.infinity] as CFDictionary
            let status = CGAnimateImageAtURLWithBlock(url as CFURL, options) { _, frame, stop in
                if case .terminated = stream.yield(frame) { stop.pointee = true }
            }
            if status != noErr { stream.finish() }
        }
    }
}
