import SwiftUI
#if os(iOS)
import YapperShared
#endif

struct DownloadButton: View {
    @EnvironmentObject private var model: CommunityModel
    let file: Attachment

    var body: some View {
        if model.state.received(file.id) != nil {
            SymbolButton(symbol: "xmark", title: "\(model.text("cancelDownload")): \(file.name)") {
                model.client.cancelDownload(id: file.id)
            }
        } else {
            SymbolButton(symbol: "arrow.down.to.line", title: "\(model.text("downloadFile")): \(file.name)") {
                model.client.download(attachment: file) { path in
                    guard let path else { return }
                    // Both clients answer on the main thread.
                    MainActor.assumeIsolated { model.downloaded.append(URL(filePath: path)) }
                }
            }
        }
    }
}

/// Asks where to put each downloaded file. Only the front view can ask, so the others wait.
struct SaveDownloads: ViewModifier {
    @EnvironmentObject private var model: CommunityModel
    let active: Bool

    #if os(macOS)
    func body(content: Content) -> some View {
        content.onChange(of: active ? model.downloaded.first : nil, initial: true) { _, file in
            guard let file else { return }
            Task {
                do { try await saveWithPanel(file) } catch { model.client.reportError(key: "fileNotSaved") }
                if model.downloaded.first == file { finish() }
            }
        }
    }
    #else
    func body(content: Content) -> some View {
        content.fileMover(isPresented: Binding(get: { active && !model.downloaded.isEmpty }, set: { _ in }),
                          file: model.downloaded.first) { result in
            if case .failure = result { model.client.reportError(key: "fileNotSaved") }
            finish()
        } onCancellation: { finish() }
    }
    #endif

    private func finish() {
        guard !model.downloaded.isEmpty else { return }
        model.client.removeDownload(path: model.downloaded.removeFirst().path(percentEncoded: false))
    }
}
