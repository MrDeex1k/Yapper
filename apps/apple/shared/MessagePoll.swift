import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// The answers to the question in the text of a message.
struct MessagePoll: View {
    @EnvironmentObject private var model: CommunityModel
    let message: Message
    let poll: Poll
    /// An archived channel only shows its polls.
    let archived: Bool
    @State private var showingVotes = false

    private var readOnly: Bool { archived || poll.closedAt != nil }

    var body: some View {
        let people = Int(poll.people)
        let votes = poll.votes
        VStack(alignment: .leading, spacing: 6) {
            if poll.closedAt != nil || !archived {
                Text(model.text(poll.closedAt == nil ? "pollHint" : "pollClosed")).yapperFont(.caption).foregroundStyle(muted)
            }
            ForEach(Array(poll.options.enumerated()), id: \.offset) { index, option in
                let names = option.voters.isEmpty ? "" : option.who(limit: shownVoters)
                let isOwn = own(option)
                if readOnly {
                    result(option, own: isOwn, names: names, people: people).accessibilityElement(children: .ignore)
                        .accessibilityLabel(label(option, names: names)).accessibilityAddTraits(isOwn ? .isSelected : [])
                } else {
                    Button { model.client.toggleVote(message: message, option: Int32(index)) } label: {
                        result(option, own: isOwn, names: names, people: people)
                    }
                        .buttonStyle(.plain).disabled(model.state.connectionProblem != nil)
                        .sensoryFeedback(.selection, trigger: isOwn)
                        .accessibilityLabel(label(option, names: names))
                        .accessibilityAddTraits(isOwn ? [.isToggle, .isSelected] : .isToggle)
                }
            }
            HStack {
                Text(verbatim: "\(model.text("pollVotes")): \(votes) · \(model.text("pollVoters")): \(people)")
                    .yapperFont(.caption).foregroundStyle(muted)
                Spacer()
                if votes > 0 {
                    Button(model.text("showVotes")) { showingVotes = true }
                        .yapperFont(.caption.weight(.semibold))
                        #if os(iOS)
                        .frame(minHeight: 44)
                        #endif
                }
            }
            .popover(isPresented: $showingVotes) { PollVotes(poll: poll) }
        }
        .frame(maxWidth: 480, alignment: .leading).padding(.vertical, 4)
        .onChange(of: votes) { if votes == 0 { showingVotes = false } }
        #if os(iOS)
        .onChange(of: showingVotes) { model.messageOverlayOpen = showingVotes }
        .onDisappear { if showingVotes { model.messageOverlayOpen = false } }
        #endif
    }

    private func own(_ option: PollOption) -> Bool {
        model.state.membership.map { option.includes(participantId: $0.participant.id) } ?? false
    }

    private func label(_ option: PollOption, names: String) -> String {
        let votes = "\(option.text), \(model.text("pollVotes")): \(option.voters.count)"
        return names.isEmpty ? votes : "\(votes), \(names)"
    }

    private func result(_ option: PollOption, own: Bool, names: String, people: Int) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: readOnly ? "checkmark" : own ? "checkmark.square.fill" : "square")
                .foregroundStyle(own ? accent : muted).opacity(readOnly && !own ? 0 : 1)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Text(option.text).frame(maxWidth: .infinity, alignment: .leading)
                    Text(option.voters.count, format: .number).foregroundStyle(muted).monospacedDigit()
                }
                .yapperFont(.body)
                share(option, people: people)
                if !names.isEmpty {
                    Text(names).yapperFont(.caption).foregroundStyle(muted)
                }
            }
        }
        .multilineTextAlignment(.leading)
        .padding(.horizontal, 12).padding(.vertical, 10).frame(minHeight: 44)
        .background(panel, in: .rect(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(own ? accent : divider))
        .contentShape(.rect)
    }

    private func share(_ option: PollOption, people: Int) -> some View {
        Capsule().fill(selectedSurface).frame(height: 4)
            .overlay(alignment: .leading) {
                GeometryReader { track in
                    let ratio = min(1, CGFloat(option.voters.count) / CGFloat(max(1, people)))
                    Capsule().fill(accent).frame(width: track.size.width * ratio)
                }
            }
    }
}

/// Names everyone who voted.
private struct PollVotes: View {
    @EnvironmentObject private var model: CommunityModel
    let poll: Poll
    @State private var contentHeight: CGFloat = 0

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Text(model.text("pollVotes")).yapperFont(.caption.weight(.medium)).foregroundStyle(muted)
                    .accessibilityAddTraits(.isHeader)
                ForEach(Array(poll.options.enumerated()), id: \.offset) { _, option in
                    if !option.voters.isEmpty {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(option.text).yapperFont(.body.weight(.semibold))
                            Text(option.who(limit: .max)).yapperFont(.body)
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
        .frame(width: 294, height: contentHeight > 0 ? min(contentHeight, 420) : nil)
        #else
        .frame(idealWidth: 380, idealHeight: contentHeight > 0 ? min(contentHeight, 480) : nil)
        .padding(.top, 10)
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .presentationBackground(appBackground)
        #endif
    }
}
