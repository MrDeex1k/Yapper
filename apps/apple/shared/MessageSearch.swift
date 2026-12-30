import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// The query belongs only to the client session, never scene restoration or preferences.
struct MessageSearch: View {
    @EnvironmentObject private var model: CommunityModel
    @Environment(\.dismiss) private var dismiss
    #if os(iOS)
    @State private var typing = false
    #else
    private enum Field { case query, results }
    @FocusState private var focus: Field?
    @State private var selected: String?
    #endif

    private var search: MessageSearchState { model.state.search }
    private var query: Binding<String> {
        Binding(get: { search.query }, set: { model.client.updateSearch(query: $0, channelId: search.channelId) })
    }
    private var thisChannel: Binding<Bool> {
        Binding(get: { search.channelId != nil }, set: {
            model.client.updateSearch(query: search.query, channelId: $0 ? model.state.channel?.id : nil)
        })
    }
    /// The results with the names of their channels. A channel that was removed after the
    /// search takes its results with it.
    private var found: [(result: SearchResult, channel: String)] {
        let names = Dictionary(
            (model.state.membership?.channels ?? []).map { ($0.id, $0.name) },
            uniquingKeysWith: { first, _ in first }
        )
        return search.results.compactMap { result in names[result.channelId].map { (result, $0) } }
    }
    private var results: [SearchResult] { found.map(\.result) }

    #if os(iOS)
    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                scope.frame(minHeight: 44).padding(.horizontal)
                List {
                    if !search.submitted { Text(model.text("searchHint")).foregroundStyle(muted) }
                    if search.loading { ProgressView(model.text("searchLoading")) }
                    ForEach(found, id: \.result.messageId) { result, channel in
                        Button { open(result) } label: { row(result, in: channel) }
                            .buttonStyle(.plain).foregroundStyle(foreground)
                    }
                    if nothingFound { Text(model.text("searchEmpty")) }
                    if let error = search.error {
                        Text(model.text(error)).foregroundStyle(danger)
                        if error != "searchHint" {
                            Button(model.text("retry"), action: retry).frame(minHeight: 44)
                        }
                    }
                    if search.error == nil && search.before != 0 { more.frame(minHeight: 44) }
                }
                .scrollContentBackground(.hidden)
                if !search.submitted {
                    Button(action: submit) {
                        Text(model.text("searchMessages")).fontWeight(.semibold).frame(maxWidth: .infinity, minHeight: 32)
                    }.buttonStyle(.borderedProminent).tint(foreground).foregroundStyle(appBackground).padding()
                }
            }
            .background(appBackground)
            .navigationTitle(model.text("searchMessages"))
            .navigationBarTitleDisplayMode(.inline)
            .searchable(text: query, isPresented: $typing, placement: .navigationBarDrawer(displayMode: .always), prompt: model.text("searchMessages"))
            .autocorrectionDisabled()
            .textInputAutocapitalization(.never)
            .onSubmit(of: .search, submit)
            .toolbar { ToolbarItem(placement: .cancellationAction) {
                Button(model.text("close"), action: { dismiss() }).frame(minHeight: 44)
            } }
        }
        .presentationDetents([.large])
        .onAppear { typing = !search.submitted }
    }
    #else
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass").foregroundStyle(muted).accessibilityHidden(true)
                TextField(model.text("searchMessages"), text: query, prompt: Text(model.text("searchMessages")).foregroundStyle(muted))
                    .textFieldStyle(.plain).yapperFont(.title3)
                    .autocorrectionDisabled()
                    .focused($focus, equals: .query)
                    .onSubmit(submit)
                    .onKeyPress(.downArrow) {
                        guard let first = results.first else { return .ignored }
                        if !results.contains(where: { $0.messageId == selected }) { selected = first.messageId }
                        focus = .results
                        return .handled
                    }
            }
            .padding(.horizontal, 12).padding(.vertical, 10)
            .background(panel, in: .rect(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(focus == .query ? accent : controlLine))
            scope.labelsHidden().fixedSize()
            Group {
                if results.isEmpty && (search.before == 0 || search.error != nil) { status } else { list }
            }.frame(maxWidth: .infinity, maxHeight: .infinity)
            HStack(spacing: 12) {
                if let error = search.error {
                    if !results.isEmpty { problem(error) }
                } else if search.before != 0 { more }
                Spacer()
                Button(model.text("close")) { dismiss() }.keyboardShortcut(.cancelAction)
            }
        }
        .padding(16)
        .frame(minWidth: 520, idealWidth: 600, minHeight: 380, idealHeight: 480)
        .background(appBackground)
        .onAppear { focus = .query }
    }

    @ViewBuilder private var status: some View {
        if search.loading { ProgressView(model.text("searchLoading")).controlSize(.small) }
        else if let error = search.error { problem(error) }
        else { Text(model.text(nothingFound ? "searchEmpty" : "searchHint")).foregroundStyle(muted) }
    }

    private var list: some View {
        List(selection: $selected) {
            ForEach(found, id: \.result.messageId) { result, channel in
                Button { open(result) } label: { row(result, in: channel, selected: result.messageId == selected).padding(.vertical, 4) }
                    .buttonStyle(.plain)
            }
        }
        .listStyle(.inset).scrollContentBackground(.hidden)
        .focused($focus, equals: .results)
        .contextMenu(forSelectionType: String.self) { _ in } primaryAction: { chosen in
            if let result = results.first(where: { chosen.contains($0.messageId) }) { open(result) }
        }
    }

    private func problem(_ error: String) -> some View {
        HStack(spacing: 12) {
            Text(model.text(error)).foregroundStyle(danger)
            if error != "searchHint" { Button(model.text("retry"), action: retry) }
        }
    }
    #endif

    private var scope: some View {
        Picker(model.text("searchMessages"), selection: thisChannel) {
            Text(model.text("searchAllChannels")).tag(false)
            Text(model.text("searchThisChannel")).tag(true)
        }.pickerStyle(.segmented)
    }

    private var more: some View {
        Button(model.text(search.loadingMore ? "searchLoading" : "searchMore"), action: model.client.searchMore)
            .disabled(search.loadingMore)
    }

    private var nothingFound: Bool {
        search.submitted && !search.loading && search.error == nil && results.isEmpty && search.before == 0
    }

    private func row(_ result: SearchResult, in channel: String, selected: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text("#\(channel) · \(result.nickname)").yapperFont(.subheadline.weight(.semibold))
            if let date = serverDate(result.createdAt) {
                Text(date.formatted(
                    .dateTime.year().month(.abbreviated).day().hour().minute()
                        .locale(Locale(identifier: model.language))))
                    .yapperFont(.caption).foregroundStyle(selected ? foreground : muted)
            }
            if !result.excerpt.isEmpty { Text(marked(result.excerpt)) }
            if let file = result.fileName { Text(marked(file)) }
        }
        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
        .contentShape(Rectangle())
    }

    private func open(_ result: SearchResult) {
        dismiss()
        model.client.openMessage(channelId: result.channelId, sequence: result.sequence)
    }

    private func submit() {
        #if os(iOS)
        typing = false
        #endif
        model.client.search(query: search.query, channelId: search.channelId)
    }

    private func retry() {
        if search.before != 0 { model.client.searchMore() } else { submit() }
    }

    /// Bold comes from the text itself, so the match keeps the size that the person chose.
    private func marked(_ segments: [Segment]) -> AttributedString {
        segments.reduce(into: AttributedString()) { text, segment in
            var part = AttributedString(segment.text)
            if segment.match {
                part.inlinePresentationIntent = .stronglyEmphasized
                part.underlineStyle = .single
            }
            text.append(part)
        }
    }
}
