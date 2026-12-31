import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// Asks for a question and its answers. Leaving the form discards them.
struct PollForm: View {
    private struct Line: Identifiable {
        let id = UUID()
        var text = ""
    }

    @EnvironmentObject private var model: CommunityModel
    @Environment(\.dismiss) private var dismiss
    @State private var question = Line()
    @State private var options = (0..<minPollOptions).map { _ in Line() }
    @FocusState private var focus: UUID?
    let sent: () -> Void

    private func t(_ key: String) -> String { model.text(key) }
    private var sending: Bool { model.state.sending }
    private var texts: [String] { options.map(\.text) }
    private var problem: String? { pollProblem(question.text, texts) }
    private var archived: Bool { model.state.channel?.archived == true }
    private var maySend: Bool { !archived && problem == nil && !sending && model.state.connectionProblem == nil }

    #if os(iOS)
    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    fields
                    Primary(title: t("sendPoll"), enabled: maySend, action: send)
                }
                .padding(16).frame(maxWidth: 540).frame(maxWidth: .infinity)
            }
            .scrollDismissesKeyboard(.interactively)
            .background(appBackground)
            .navigationTitle(t("createPoll")).inlineAppleTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) {
                Button(t("cancel")) { dismiss() }.disabled(sending)
            } }
        }
        .presentationDetents([.large])
        // Only "Cancel" may discard what was written.
        .interactiveDismissDisabled()
        .onAppear { focus = question.id }
    }
    #else
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(t("createPoll")).yapperFont(.title3.weight(.semibold)).accessibilityAddTraits(.isHeader)
            ScrollView {
                VStack(alignment: .leading, spacing: 10) { fields }
                    // Leaves room for the outline of a field.
                    .padding(1)
            }
            .scrollBounceBehavior(.basedOnSize)
            HStack {
                Spacer()
                Button(t("cancel")) { dismiss() }.keyboardShortcut(.cancelAction).disabled(sending)
                Button(t("sendPoll"), action: send).keyboardShortcut(.return, modifiers: .command).disabled(!maySend)
            }
        }
        .padding(20).frame(width: 460, height: 440).background(appBackground)
        .interactiveDismissDisabled(sending)
        .onAppear { focus = question.id }
    }
    #endif

    @ViewBuilder private var fields: some View {
        field(t("pollQuestion"), $question, limit: maxPollQuestion)
        ForEach(Array(options.enumerated()), id: \.element.id) { index, option in
            HStack(spacing: 4) {
                field("\(t("pollOption")) \(index + 1)", text(of: option.id), limit: maxPollOption)
                if options.count > minPollOptions {
                    SymbolButton(symbol: "xmark", title: "\(t("removePollOption")) \(index + 1)", enabled: !sending) { remove(option.id) }
                }
            }
        }
        if options.count < maxPollOptions {
            Button(t("addPollOption"), systemImage: "plus", action: add).disabled(sending)
                #if os(iOS)
                .frame(minHeight: 44)
                #endif
        }
        if archived { failure("archivedNotice") }
        else if problem == "pollDuplicate" { failure("pollDuplicate") }
        else if let error = model.state.connectionProblem ?? model.state.error { failure(error) }
    }

    private func failure(_ key: String) -> some View {
        Text(t(key)).yapperFont(.subheadline).foregroundStyle(danger).fixedSize(horizontal: false, vertical: true)
    }

    private func field(_ label: String, _ line: Binding<Line>, limit: Int) -> some View {
        let id = line.wrappedValue.id
        let length = Int(pollLineLength(line.wrappedValue.text))
        return HStack(spacing: 8) {
            TextField(label, text: line.text, prompt: Text(label).foregroundStyle(muted))
                .textFieldStyle(.plain).submitLabel(.next)
                .focused($focus, equals: id).onSubmit { leave(id) }
                .disabled(sending)
            if length > limit {
                Text(verbatim: "\(length)/\(limit)").yapperFont(.caption).foregroundStyle(danger).monospacedDigit()
            }
        }
        .padding(.horizontal, 12)
        #if os(iOS)
        .frame(minHeight: 48)
        #else
        .frame(minHeight: 34)
        #endif
        .background(navigation, in: .rect(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).stroke(length > limit ? danger : focus == id ? accent : controlLine))
    }

    /// A removed option can still be asked for its text while its field goes away.
    private func text(of id: UUID) -> Binding<Line> {
        Binding(get: { options.first { $0.id == id } ?? Line() }, set: { line in
            if let index = options.firstIndex(where: { $0.id == id }) { options[index].text = line.text }
        })
    }

    /// Return moves on instead of sending, because a sent poll cannot be edited.
    private func leave(_ id: UUID) {
        let index = options.firstIndex { $0.id == id }
        let next = index.map { $0 + 1 } ?? 0
        if next < options.count { focus = options[next].id }
        else if let index, !options[index].text.trimmingCharacters(in: .whitespaces).isEmpty { add() }
    }

    private func add() {
        guard options.count < maxPollOptions else { return }
        let option = Line()
        options.append(option)
        // The field takes the focus only after it is on screen.
        Task { focus = option.id }
    }

    private func remove(_ id: UUID) {
        guard options.count > minPollOptions, let index = options.firstIndex(where: { $0.id == id }) else { return }
        options.remove(at: index)
        focus = options[max(0, index - 1)].id
    }

    private func send() {
        guard maySend, let channel = model.state.channel?.id else { return }
        model.client.sendPoll(form: question.id.uuidString, question: question.text, options: texts) { success in
            let succeeded = appleBool(success)
            // Both clients answer on the main thread.
            MainActor.assumeIsolated {
                guard succeeded else { return }
                dismiss()
                if model.state.channel?.id == channel { sent() }
            }
        }
    }
}
