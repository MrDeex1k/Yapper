import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// One section of the community settings.
struct StaffSection: View {
    @EnvironmentObject var model: CommunityModel
    let section: String
    @State private var page: StaffPage?
    /// The page on screen stays visible until its replacement arrives.
    @State private var stale = true
    @State private var cursor = ""
    @State private var search = ""
    @State private var submittedSearch = ""
    @State private var role = ""
    @State private var pending: StaffAction?
    @State private var problem: String?

    private func t(_ key: String) -> String { model.text(key) }

    var body: some View {
        Form {
            Group {
                if section == "membersAndRoles" {
                    Section {
                        SettingsField(label: t("searchRoles"), value: $search).onSubmit(restart)
                        Picker(t("role"), selection: $role) {
                            Text(t("allRoles")).tag("")
                            Text(t("participant")).tag("participant")
                            Text(t("moderator")).tag("moderator")
                        }.onChange(of: role, restart)
                    }
                }
                if let problem = problem ?? page?.error { Text(t(problem)).foregroundStyle(danger) }
                if let page {
                    if page.items.isEmpty && page.error == nil { Text(t("noResults")).foregroundStyle(muted) }
                    StaffItems(items: page.items, title: t(section), pending: $pending, onMore: showMore, onResult: finish)
                } else {
                    ProgressView().controlSize(.small).frame(maxWidth: .infinity)
                }
            }
            #if os(iOS)
            .listRowBackground(selectedSurface)
            #endif
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .background(panel)
        .staffActionSheet($pending, onResult: finish)
        .onAppear(perform: load)
        .onChange(of: model.state.busy, load)
        .onChange(of: model.language) { stale = true; load() }
        .onChange(of: model.state.membership?.channels, channelsChanged)
        .onChange(of: model.state.membership?.categories, channelsChanged)
    }

    /// A server event can bring the new list after the request that caused it has ended.
    private func channelsChanged() {
        guard section == "manageChannels" else { return }
        stale = true
        load()
    }

    private func restart() {
        submittedSearch = search
        cursor = ""
        stale = true
        load()
    }

    private func showMore(_ next: String) {
        cursor = next
        stale = true
        load()
    }

    private func finish(_ result: StaffResult) {
        problem = result.error
        stale = true
        load()
    }

    /// The client does one request at a time, so a stale page waits for the running one.
    private func load() {
        guard stale, !model.state.busy else { return }
        stale = false
        let (cursor, search, role) = (cursor, submittedSearch, role)
        model.client.filteredStaffPage(section: section, cursor: cursor, search: search, role: role, locale: model.language) { incoming in
            if self.cursor == cursor && self.submittedSearch == search && self.role == role { page = incoming }
        }
    }
}
