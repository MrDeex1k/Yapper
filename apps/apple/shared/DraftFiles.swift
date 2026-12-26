import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// Files of the message being written.
struct DraftFiles: View {
    @EnvironmentObject private var model: CommunityModel
    private func t(_ key: String) -> String { model.text(key) }

    var body: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 8) {
                ForEach(model.state.files, id: \.key) { file in
                    FileRow(name: file.name) { status(file) } actions: {
                        if file.canRetry {
                            SymbolButton(symbol: "arrow.clockwise", title: "\(t("retryUpload")): \(file.name)") {
                                model.client.retryFile(key: file.key)
                            }
                        }
                        SymbolButton(symbol: "xmark", title: "\(t("removeFile")): \(file.name)") {
                            model.client.removeFile(key: file.key)
                        }
                    }
                    .frame(width: 260).frame(maxHeight: .infinity).fileFrame()
                }
            }
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, 14).padding(.top, 8)
        }
        .scrollIndicators(.never)
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityElement(children: .contain).accessibilityLabel(t("addedFiles"))
    }

    @ViewBuilder private func status(_ file: DraftFile) -> some View {
        if let error = file.error {
            Text(t(error)).yapperFont(.caption).foregroundStyle(danger).fixedSize(horizontal: false, vertical: true)
                .onAppear { AccessibilityNotification.Announcement("\(file.name): \(t(error))").post() }
        } else if file.id != nil { FileSizeLabel(bytes: file.size) }
        else { FileProgress(label: "\(t("uploading")): \(file.name)", value: Double(file.progress)) }
    }
}
