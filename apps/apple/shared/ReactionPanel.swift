import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// Offers the emoji and lists who reacted.
struct ReactionPanel: View {
    @EnvironmentObject private var model: CommunityModel
    @Environment(\.dismiss) private var dismiss
    let message: Message
    let readOnly: Bool
    @State private var expanded = false
    @State private var contentHeight: CGFloat = 0

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 8) {
                if !readOnly {
                    heading("addReaction")
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: choiceSize), spacing: 0)], alignment: .leading, spacing: 0) {
                        ForEach(reactionChoices.prefix(expanded ? reactionChoices.count : quickReactions), id: \.emoji) { choice in
                            ReactionChoiceButton(emoji: choice.emoji, own: own.contains(choice.emoji), size: choiceSize) {
                                dismiss()
                                model.client.toggleReaction(message: message, emoji: choice.emoji)
                            }
                        }
                        if !expanded {
                            Button(model.text("moreReactions"), systemImage: "ellipsis") { expanded = true }
                                .labelStyle(.iconOnly).yapperFont(.title3).foregroundStyle(muted)
                                .frame(width: choiceSize, height: choiceSize).contentShape(.rect)
                                .buttonStyle(.plain).help(model.text("moreReactions"))
                        }
                    }
                    .disabled(model.state.connectionProblem != nil)
                }
                if !message.reactions.isEmpty {
                    heading("whoReacted")
                    ForEach(message.reactions, id: \.emoji) { reaction in
                        HStack(alignment: .firstTextBaseline, spacing: 10) {
                            Text(reaction.emoji).yapperFont(.title3).accessibilityLabel(reactionName(reaction.emoji, model.language))
                            Text(reaction.who(limit: .max)).yapperFont(.body)
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
            }
            .padding(14).frame(maxWidth: .infinity, alignment: .leading)
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
        }
        .scrollBounceBehavior(.basedOnSize)
        #if os(macOS)
        .frame(width: 294, height: min(contentHeight, 420))
        #else
        .frame(idealWidth: 380, idealHeight: min(contentHeight, 480))
        .padding(.top, 10)
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .presentationBackground(appBackground)
        #endif
    }

    private var own: Set<String> { Set(message.reactions.filter(model.reacted).map(\.emoji)) }

    private var choiceSize: CGFloat {
        #if os(iOS)
        46
        #else
        38
        #endif
    }

    private func heading(_ key: String) -> some View {
        Text(model.text(key)).yapperFont(.caption.weight(.medium)).foregroundStyle(muted).accessibilityAddTraits(.isHeader)
    }
}
