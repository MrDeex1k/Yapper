import Carbon.HIToolbox
import Foundation

/// A key to hold while another app is active. macOS needs no permission for these.
enum GlobalKey: String, CaseIterable, Identifiable {
    case off, controlShiftSpace, commandShiftSpace, f13, f18, f19

    static let setting = "globalPushToTalkKey"

    var id: Self { self }

    /// The key name without words that need a translation, or `nil` for "off".
    func label(space: String) -> String? {
        switch self {
        case .off: nil
        case .controlShiftSpace: "⌃⇧" + space
        case .commandShiftSpace: "⇧⌘" + space
        case .f13: "F13"
        case .f18: "F18"
        case .f19: "F19"
        }
    }

    fileprivate var code: (key: Int, modifiers: Int)? {
        switch self {
        case .off: nil
        case .controlShiftSpace: (kVK_Space, controlKey | shiftKey)
        case .commandShiftSpace: (kVK_Space, cmdKey | shiftKey)
        case .f13: (kVK_F13, 0)
        case .f18: (kVK_F18, 0)
        case .f19: (kVK_F19, 0)
        }
    }
}

/// Listens for one key in every app. It takes the key from other apps, so it listens only during a call.
@MainActor
final class GlobalPushToTalk: ObservableObject {
    /// macOS or another app keeps the chosen key.
    @Published private(set) var unavailable = false
    private var setHeld: ((Bool) -> Void)?
    private var held = false
    private var hotKey: EventHotKeyRef?
    private var handler: EventHandlerRef?

    /// Replaces the earlier key. `.off` stops listening.
    func listen(for key: GlobalKey, setHeld: @escaping (Bool) -> Void) {
        stop()
        self.setHeld = setHeld
        guard let code = key.code else { return }
        installHandler()
        let id = EventHotKeyID(signature: OSType(0x5950_5054), id: 1) // "YPPT"
        let status = RegisterEventHotKey(UInt32(code.key), UInt32(code.modifiers), id,
                                         GetEventDispatcherTarget(), 0, &hotKey)
        unavailable = status != noErr
    }

    private func stop() {
        if let hotKey { UnregisterEventHotKey(hotKey) }
        hotKey = nil
        unavailable = false
        change(held: false)
    }

    private func change(held: Bool) {
        guard held != self.held else { return }
        self.held = held
        setHeld?(held)
    }

    /// The handler stays installed. The app keeps this object until it ends.
    private func installHandler() {
        guard handler == nil else { return }
        let types = [kEventHotKeyPressed, kEventHotKeyReleased].map {
            EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32($0))
        }
        InstallEventHandler(GetEventDispatcherTarget(), { _, event, context in
            guard let event, let context else { return OSStatus(eventNotHandledErr) }
            let pressed = GetEventKind(event) == UInt32(kEventHotKeyPressed)
            let listener = Unmanaged<GlobalPushToTalk>.fromOpaque(context).takeUnretainedValue()
            // Carbon calls handlers on the main thread.
            MainActor.assumeIsolated { listener.change(held: pressed) }
            return noErr
        }, types.count, types, Unmanaged.passUnretained(self).toOpaque(), &handler)
    }
}
