import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// The staff actions on one channel or on one person in a call.
struct StaffTargetSheet: View {
    enum Target {
        case channel(Channel)
        case voice(VoiceStaffTarget)
    }

    @EnvironmentObject var model: CommunityModel
    @Environment(\.dismiss) private var dismiss
    let target: Target
    @State private var page: StaffPage?
    @State private var stale = true
    @State private var pending: StaffAction?
    @State private var problem: String?

    private func t(_ key: String) -> String { model.text(key) }

    var body: some View {
        SettingsForm(title: title, cancel: t("close"), onCancel: { dismiss() }) {
            if let problem = problem ?? page?.error { Text(t(problem)).foregroundStyle(danger) }
            if let items {
                if items.isEmpty && problem == nil && page?.error == nil { Text(t("noResults")).foregroundStyle(muted) }
                StaffItems(items: items, title: title, expanded: true, pending: $pending, onResult: finish)
            } else {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity)
            }
        }
        .staffActionSheet($pending, onResult: finish)
        .onAppear(perform: load)
        .onChange(of: model.state.busy, load)
    }

    private var current: Channel? {
        guard case .channel(let channel) = target else { return nil }
        return model.state.membership?.channels.first { $0.id == channel.id }
    }

    private var title: String {
        switch target {
        case .channel(let channel): current?.name ?? channel.name
        case .voice(let person): person.name
        }
    }

    /// The channel comes from the current state, so its actions follow each change.
    private var items: [StaffItem]? {
        guard case .channel = target else { return page?.items }
        return current.map {
            [StaffItem(title: $0.name, detail: "", actions: model.client.channelStaffActions(channel: $0, locale: model.language))]
        } ?? []
    }

    private func finish(_ result: StaffResult) {
        problem = result.error
        stale = result.error != "voiceTargetGone"
        if !stale { page = StaffPage(items: [], error: nil) }
        load()
    }

    private func load() {
        guard case .voice(let person) = target, stale, !model.state.busy else { return }
        stale = false
        model.client.voiceStaffActions(identity: person.identity, channel: person.channel, locale: model.language) { page = $0 }
    }
}
