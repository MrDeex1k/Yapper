import AppKit

/// Asks for a name and a folder, and puts the file there. Does nothing if the person cancels.
@MainActor func saveWithPanel(_ file: URL) async throws {
    let panel = NSSavePanel()
    panel.nameFieldStringValue = file.lastPathComponent
    panel.canCreateDirectories = true
    // The image viewer is a sheet itself, so the panel belongs on top of it.
    var window = NSApp.mainWindow ?? NSApp.windows.first { $0.isVisible && $0.canBecomeMain && !$0.isSheet }
    while let sheet = window?.attachedSheet { window = sheet }
    let response = if let window { await panel.beginSheetModal(for: window) } else { await panel.begin() }
    guard response == .OK, let target = panel.url else { return }

    // A replaced file stays complete until the new one is ready on the same volume.
    let files = FileManager.default
    let staging = try files.url(for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: target, create: true)
    defer { try? files.removeItem(at: staging) }
    let ready = staging.appending(path: target.lastPathComponent)
    try files.moveItem(at: file, to: ready)
    if files.fileExists(atPath: target.path(percentEncoded: false)) {
        _ = try files.replaceItemAt(target, withItemAt: ready)
    } else {
        try files.moveItem(at: ready, to: target)
    }
}
