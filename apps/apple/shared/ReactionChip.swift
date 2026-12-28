import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// An emoji with the number of people who chose it. Pressing it adds or withdraws the person's own reaction.
struct ReactionChip: View {
    /// A tooltip and a screen reader give the first names. The panel lists everyone.
    private static let namesInLabel: Int32 = 12

    @EnvironmentObject private var model: CommunityModel
    let reaction: Reaction
    let own: Bool
    let readOnly: Bool
    let toggle: () -> Void
    let showPeople: () -> Void

    var body: some View {
        Button(action: readOnly ? showPeople : toggle) {
            HStack(spacing: 6) {
                Text(reaction.emoji)
                Text(reaction.participants.count, format: .number).foregroundStyle(own ? .primary : muted).monospacedDigit()
            }
            .yapperFont(.subheadline.weight(.medium)).lineLimit(1)
            .padding(.horizontal, 10).frame(minHeight: height)
            .background(own ? accent.opacity(0.2) : panel, in: .capsule)
            .overlay(Capsule().strokeBorder(own ? accent : controlLine))
            #if os(iOS)
            // The chip looks smaller than the area that a finger needs.
            .padding(.vertical, 6)
            #endif
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .sensoryFeedback(.selection, trigger: own)
        .accessibilityLabel("\(reactionName(reaction.emoji, model.language)): \(names)")
        .accessibilityAddTraits(readOnly ? [] : own ? [.isToggle, .isSelected] : .isToggle)
        .help(names)
        .contextMenu { Button(model.text("whoReacted"), systemImage: "person.2", action: showPeople) }
    }

    private var names: String { reaction.who(limit: Self.namesInLabel) }

    private var height: CGFloat {
        #if os(iOS)
        32
        #else
        26
        #endif
    }
}
