import SwiftUI
#if os(iOS)
import YapperShared

/// The query belongs only to the client session, never scene restoration or preferences.
struct MessageSearch: View {
    @EnvironmentObject private var model: CommunityModel
    @Environment(\.dismiss) private var dismiss

    @State private var typing = false

    private var search: MessageSearchState { model.state.search }
    private var query: Binding<String> {
        Binding(get: { search.query }, set: { model.client.updateSearch(query: $0, channelId: search.channelId) })
    }
    private var thisChannel: Binding<Bool> {
        Binding(get: { search.channelId != nil }, set: {
            model.client.updateSearch(query: search.query, channelId: $0 ? model.state.channel?.id : nil)
        })
    }

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                Picker(model.text("searchMessages"), selection: thisChannel) {
                    Text(model.text("searchAllChannels")).tag(false)
                    Text(model.text("searchThisChannel")).tag(true)
                }.pickerStyle(.segmented).frame(minHeight: 44).padding(.horizontal)
                List {
                    if !search.submitted { Text(model.text("searchHint")).foregroundStyle(muted) }
                    if search.loading { ProgressView(model.text("searchLoading")) }
                    ForEach(search.results.filter { result in model.state.membership?.channels.contains { $0.id == result.channelId } == true }, id: \.messageId) { result in
                        Button {
                            dismiss()
                            model.client.openMessage(channelId: result.channelId, sequence: result.sequence)
                        } label: {
                            VStack(alignment: .leading, spacing: 5) {
                                Text("#\(model.state.membership?.channels.first { $0.id == result.channelId }?.name ?? "") · \(result.nickname)")
                                    .font(.subheadline.weight(.semibold))
                                if let date = serverDate(result.createdAt) {
                                    Text(date, format: .dateTime.year().month(.abbreviated).day().hour().minute())
                                        .font(.caption).foregroundStyle(muted)
                                }
                                if !result.excerpt.isEmpty { Text(marked(result.excerpt)) }
                                if let file = result.fileName { Text(marked(file)) }
                            }.frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                                .contentShape(Rectangle())
                        }.buttonStyle(.plain).foregroundStyle(foreground)
                    }
                    if search.submitted && !search.loading && search.error == nil && search.results.isEmpty {
                        Text(model.text("searchEmpty"))
                    }
                    if let error = search.error {
                        Text(model.text(error)).foregroundStyle(danger)
                        if error != "searchHint" {
                            Button(model.text("retry")) {
                                if search.before != 0 { model.client.searchMore() } else { submit() }
                            }.frame(minHeight: 44)
                        }
                    }
                    if search.before != 0 {
                        Button(model.text(search.loadingMore ? "searchLoading" : "searchMore"), action: model.client.searchMore)
                            .frame(minHeight: 44).disabled(search.loadingMore)
                    }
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

    private func submit() { model.client.search(query: search.query, channelId: search.channelId) }

    private func marked(_ segments: [Segment]) -> AttributedString {
        segments.reduce(into: AttributedString()) { text, segment in
            var part = AttributedString(segment.text)
            if segment.match {
                part.font = .body.bold()
                part.underlineStyle = .single
            }
            text.append(part)
        }
    }
}
#endif
