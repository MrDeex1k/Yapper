import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// The reactions under a message.
struct MessageReactions: View {
    @EnvironmentObject private var model: CommunityModel
    let message: Message
    let readOnly: Bool
    let showPeople: () -> Void

    var body: some View {
        if !message.reactions.isEmpty {
            FlowLayout(lineSpacing: lineSpacing) {
                ForEach(message.reactions, id: \.emoji) { reaction in
                    ReactionChip(reaction: reaction, own: model.reacted(reaction), readOnly: readOnly,
                                 toggle: { model.client.toggleReaction(message: message, emoji: reaction.emoji) },
                                 showPeople: showPeople)
                        .disabled(!readOnly && model.state.connectionProblem != nil)
                }
            }
            #if os(macOS)
            .padding(.vertical, 4)
            #endif
        }
    }

    private var lineSpacing: CGFloat {
        #if os(iOS)
        0
        #else
        6
        #endif
    }
}
