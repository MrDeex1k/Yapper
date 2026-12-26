import SwiftUI

/// Adds copied files and images with Command-V. A text field ignores them, so the key is handled before it.
struct PasteFiles: NSViewRepresentable {
    let enabled: Bool
    let add: ([ChosenFile]) -> Void

    final class Listener: NSView {
        var enabled = false
        var add: (([ChosenFile]) -> Void)?
        private var monitor: Any?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            stop()
            guard window != nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
                guard let self, enabled, !event.isARepeat, event.charactersIgnoringModifiers?.lowercased() == "v",
                      event.modifierFlags.intersection([.command, .option, .control, .shift]) == .command,
                      event.window === window, window?.attachedSheet == nil else { return event }
                let files = copiedFiles(.general)
                if files.isEmpty { return event }
                add?(files)
                return nil
            }
        }

        func stop() {
            if let monitor { NSEvent.removeMonitor(monitor); self.monitor = nil }
        }
    }

    func makeNSView(context: Context) -> Listener { Listener() }
    func updateNSView(_ view: Listener, context: Context) { view.enabled = enabled; view.add = add }
    static func dismantleNSView(_ view: Listener, coordinator: ()) { view.stop() }
}

/// Files that the Finder or another app offers by their address.
func filesOnDisk(_ pasteboard: NSPasteboard) -> [ChosenFile] {
    let urls = pasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
    return urls.map(ChosenFile.init(url:))
}

/// Copied text wins over its picture, which some apps add to it.
private func copiedFiles(_ pasteboard: NSPasteboard) -> [ChosenFile] {
    let files = filesOnDisk(pasteboard)
    if !files.isEmpty { return files }
    guard pasteboard.string(forType: .string) == nil else { return [] }
    for (type, ending) in [("com.compuserve.gif", "gif"), ("public.png", "png"), ("public.jpeg", "jpg")] {
        if let data = pasteboard.data(forType: .init(type)) { return [ChosenFile(name: "image." + ending, data: data)] }
    }
    // Some apps offer only TIFF, which other clients cannot show.
    guard let tiff = pasteboard.data(forType: .tiff),
          let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) else { return [] }
    return [ChosenFile(name: "image.png", data: png)]
}
