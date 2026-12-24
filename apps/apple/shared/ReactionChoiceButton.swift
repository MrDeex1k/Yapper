import SwiftUI

/// One emoji in the panel.
struct ReactionChoiceButton: View {
    @EnvironmentObject private var model: CommunityModel
    let emoji: String
    let own: Bool
    let size: CGFloat
    let choose: () -> Void

    var body: some View {
        Button(action: choose) {
            Text(emoji).yapperFont(.title2)
                .frame(width: size, height: size)
                .background(own ? accent.opacity(0.2) : .clear, in: .rect(cornerRadius: 8))
                .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(name)
        .accessibilityAddTraits(own ? [.isToggle, .isSelected] : .isToggle)
        .help(name)
    }

    private var name: String { reactionName(emoji, model.language) }
}
