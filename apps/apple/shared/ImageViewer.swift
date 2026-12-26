import SwiftUI
#if os(iOS)
import YapperShared
#endif

struct ImageViewer: View {
    private static let maxZoom: CGFloat = 6

    @EnvironmentObject private var model: CommunityModel
    @Environment(\.dismiss) private var dismiss
    let file: Attachment
    @State private var scale: CGFloat = 1
    @State private var offset = CGSize.zero
    @GestureState private var pinch: CGFloat = 1
    @GestureState private var drag = CGSize.zero

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 4) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(file.name).yapperFont(.subheadline).lineLimit(1).truncationMode(.middle)
                    FileSizeLabel(bytes: file.size)
                }.frame(maxWidth: .infinity, alignment: .leading)
                DownloadButton(file: file)
                Button(model.text("close"), action: dismiss.callAsFunction)
                    .yapperFont(.subheadline.weight(.semibold)).buttonStyle(.plain)
                    .padding(.horizontal, 10).frame(minHeight: 44).contentShape(.rect)
                    .keyboardShortcut(.cancelAction)
            }
            .padding(.leading, 14).padding(.trailing, 4).padding(.vertical, 4)
            if let error = model.state.error {
                Text(model.text(error)).yapperFont(.caption).foregroundStyle(danger)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 14).padding(.bottom, 8)
            }
            GeometryReader { area in
                Picture(file: file, points: 4096) { dismiss() }
                    .frame(width: area.size.width, height: area.size.height)
                    .scaleEffect(shownScale).offset(clamped(moved, shownScale, area.size))
                    .contentShape(.rect)
                    .gesture(magnify(area.size).simultaneously(with: move(area.size)))
                    .onTapGesture(count: 2) { zoom(to: scale > 1 ? 1 : 2.5, area.size) }
                    .accessibilityElement().accessibilityLabel(file.name).accessibilityAddTraits(.isImage)
                    .accessibilityZoomAction { zoom(to: $0.direction == .zoomIn ? scale * 2 : scale / 2, area.size) }
            }.clipped()
        }
        .foregroundStyle(foreground).background(navigation.ignoresSafeArea())
        .modifier(SaveDownloads(active: true))
        #if os(macOS)
        .frame(minWidth: 480, idealWidth: 960, minHeight: 360, idealHeight: 680)
        #endif
    }

    private var shownScale: CGFloat { limited(scale * pinch) }
    private var moved: CGSize {
        // A pinch grows the image around the middle of the view.
        let growth = shownScale / scale
        return CGSize(width: offset.width * growth + drag.width, height: offset.height * growth + drag.height)
    }

    private func limited(_ value: CGFloat) -> CGFloat { min(Self.maxZoom, max(1, value)) }

    private func clamped(_ value: CGSize, _ scale: CGFloat, _ size: CGSize) -> CGSize {
        let x = size.width * (scale - 1) / 2, y = size.height * (scale - 1) / 2
        return CGSize(width: min(x, max(-x, value.width)), height: min(y, max(-y, value.height)))
    }

    private func magnify(_ size: CGSize) -> some Gesture {
        MagnifyGesture().updating($pinch) { value, state, _ in state = value.magnification }
            .onEnded { value in
                let next = limited(scale * value.magnification)
                offset = clamped(CGSize(width: offset.width * next / scale, height: offset.height * next / scale), next, size)
                scale = next
            }
    }

    private func move(_ size: CGSize) -> some Gesture {
        DragGesture().updating($drag) { value, state, _ in state = value.translation }
            .onEnded { value in
                offset = clamped(CGSize(width: offset.width + value.translation.width,
                                        height: offset.height + value.translation.height), scale, size)
            }
    }

    private func zoom(to value: CGFloat, _ size: CGSize) {
        let next = limited(value)
        offset = clamped(offset, next, size)
        scale = next
    }
}
