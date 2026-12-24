import Foundation
#if os(iOS)
import YapperShared
#endif

/// A staff action that waits for its form.
struct StaffAction: Identifiable {
    let option: StaffOption
    /// The channel, participant or other object that the action changes.
    var name: String?
    var id: String { option.key + option.subject }
}

extension StaffOption {
    var isDestructive: Bool {
        ["deleteChannel", "mod:kick", "mod:ban", "mod:banIp", "mod:revoke_moderator", "revokeInvite", "removeFromVoice"].contains(key)
    }

    /// A change of order is easy to undo, so it needs no confirmation.
    var runsAtOnce: Bool { ["categoryUp", "categoryDown", "channelUp", "channelDown"].contains(key) }
}

extension StaffItem {
    /// Several actions of the whole section, for example "New channel", instead of actions on one object.
    var isCommandGroup: Bool { actions.count > 1 && actions.allSatisfy { $0.subject.isEmpty } }
}
