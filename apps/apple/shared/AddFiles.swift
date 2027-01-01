import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// Opens the system's own windows for files and photos, so the app needs no access to the rest.
/// A poll is the other thing that a message can carry, so its form opens from the same place.
struct AddFilesButton: View {
    @EnvironmentObject private var model: CommunityModel
    let enabled: Bool
    let createPoll: () -> Void
    @State private var choosingFiles = false
    #if os(iOS)
    @State private var choosingPhotos = false
    @State private var photos: [PhotosPickerItem] = []
    #endif
    private func t(_ key: String) -> String { model.text(key) }

    var body: some View {
        control.fileImporter(isPresented: $choosingFiles, allowedContentTypes: [.data], allowsMultipleSelection: true) { result in
            if case .success(let urls) = result { model.add(urls.map(ChosenFile.init(url:))) }
        }
    }

    #if os(iOS)
    private var control: some View {
        Menu {
            Button(t("addPhotos"), systemImage: "photo") { choosingPhotos = true }
            Button(t("addFiles"), systemImage: "doc") { choosingFiles = true }
            // Only the system's own button may read what another app copied.
            PasteButton(supportedContentTypes: [.image]) { model.add($0) }
            Button(t("createPoll"), systemImage: "chart.bar.xaxis", action: createPoll)
        } label: {
            Image(systemName: "paperclip").font(.system(size: 17, weight: .medium)).frame(width: 44, height: 44).contentShape(.rect)
        }
        .foregroundStyle(muted.opacity(enabled ? 1 : 0.4)).disabled(!enabled)
        .accessibilityLabel(t("addFiles"))
        // The compatible encoding turns the camera's own format into one that every client can show.
        .photosPicker(isPresented: $choosingPhotos, selection: $photos, preferredItemEncoding: .compatible)
        .onChange(of: photos) {
            guard !photos.isEmpty else { return }
            model.add(photos.map(ChosenFile.init(photo:)))
            photos = []
        }
    }
    #else
    private var control: some View {
        HStack(spacing: 4) {
            SymbolButton(symbol: "paperclip", title: t("addFiles"), enabled: enabled) { choosingFiles = true }
                .background(PasteFiles(enabled: enabled, add: model.add))
            SymbolButton(symbol: "chart.bar.xaxis", title: t("createPoll"), enabled: enabled, action: createPoll)
        }
    }
    #endif
}

/// Takes files from other apps anywhere in the conversation.
struct DropFiles: ViewModifier {
    @EnvironmentObject private var model: CommunityModel
    let enabled: Bool
    @State private var targeted = false

    func body(content: Content) -> some View {
        content
            .onDrop(of: enabled ? [.fileURL, .item] : [], isTargeted: $targeted) { providers in
                #if os(macOS)
                // The providers describe only the content of a file, without its name.
                let files = filesOnDisk(NSPasteboard(name: .drag))
                if !files.isEmpty { model.add(files); return true }
                #endif
                model.add(providers)
                return true
            }
            .overlay {
                if targeted {
                    Text(model.text("dropFiles")).yapperFont(.headline)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .background(appBackground.opacity(0.92), in: .rect(cornerRadius: 8))
                        .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(accent, lineWidth: 2) }
                        .padding(8).allowsHitTesting(false)
                }
            }
    }
}
