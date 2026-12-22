import AppKit
import UserNotifications

/// Tells the person about new messages while they look at something else: a Dock count and, if they want, notifications.
///
/// macOS hides the Dock count of an app that has used the notification center without permission for badges.
/// So the app uses the center only while notifications are on, and asks for badges too.
@MainActor
final class Attention: NSObject, UNUserNotificationCenterDelegate {
    static let setting = "messageNotifications"

    /// Opens the channel of a notification that the person clicked.
    var open: ((String) -> Void)?
    private var waiting: Set<String> = []
    /// Nil while notifications are off.
    private var center: UNUserNotificationCenter? {
        guard UserDefaults.standard.bool(forKey: Self.setting) else { return nil }
        let center = UNUserNotificationCenter.current()
        center.delegate = self
        return center
    }

    override init() {
        super.init()
        // A click on a notification can start the app, so the delegate must be there from the beginning.
        _ = center
    }

    /// Returns false when macOS does not let the app notify.
    static func allow() async -> Bool {
        (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])) ?? false
    }

    func update(_ channels: Set<String>) {
        guard channels != waiting else { return }
        center?.removeDeliveredNotifications(withIdentifiers: Array(waiting.subtracting(channels)))
        waiting = channels
        NSApp.dockTile.badgeLabel = channels.isEmpty ? nil : "\(channels.count)"
    }

    /// One notification for each channel: a newer one replaces it. Message text stays inside the app.
    func notify(channel: Channel, text: String) {
        guard let center else { return }
        let content = UNMutableNotificationContent()
        content.title = "# " + channel.name
        content.body = text
        content.sound = .default
        center.add(UNNotificationRequest(identifier: channel.id, content: content, trigger: nil))
    }

    nonisolated func userNotificationCenter(_: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let channel = response.notification.request.identifier
        await MainActor.run { open?(channel) }
    }
}

/// Closing the window leaves the app and its call running, as in other chat apps. Quit ends both.
final class MacAppDelegate: NSObject, NSApplicationDelegate {
    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool { false }
}
