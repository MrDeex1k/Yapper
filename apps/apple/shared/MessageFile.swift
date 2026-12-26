import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// A file in a sent message. An image that cannot be shown is still a file that can be saved.
struct MessageFile: View {
    @EnvironmentObject private var model: CommunityModel
    let file: Attachment
    let enlarge: () -> Void
    @State private var failed = false

    var body: some View {
        if let image = file.image, !failed {
            Button(action: enlarge) {
                Picture(file: file, points: 360) { failed = true }
                    .frame(maxWidth: .infinity, maxHeight: .infinity).background(panel)
                    .clipShape(.rect(cornerRadius: 8)).contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(model.text("enlargeImage")): \(file.name)")
            // The space is taken before the image arrives, so the messages do not move.
            .aspectRatio(min(5, max(0.2, CGFloat(image.width) / CGFloat(image.height))), contentMode: .fit)
            .frame(maxWidth: width(image))
            .padding(.vertical, 4)
        } else {
            FileRow(name: file.name) {
                if let received = model.state.received(file.id) {
                    FileProgress(label: "\(model.text("downloadFile")): \(file.name)",
                                 value: file.size > 0 ? Double(received) / Double(file.size) : 0)
                } else { FileSizeLabel(bytes: file.size) }
            } actions: { DownloadButton(file: file) }
            .frame(maxWidth: 300).fileFrame().padding(.vertical, 4)
        }
    }

    private func width(_ image: AttachmentImage) -> CGFloat {
        let width = CGFloat(image.width)
        return max(48, width * min(360 / width, 300 / CGFloat(image.height), 1))
    }
}
