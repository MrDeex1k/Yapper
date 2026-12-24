import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// The rows of a staff page, for use in a form.
struct StaffItems: View {
    @EnvironmentObject var model: CommunityModel
    let items: [StaffItem]
    /// The visible title of the page, which a group of actions does not repeat.
    let title: String
    /// Shows each action as a row of its own, for a sheet about one object.
    var expanded = false
    @Binding var pending: StaffAction?
    var onMore: (String) -> Void = { _ in }
    let onResult: (StaffResult) -> Void

    private var groups: [StaffItem] { items.filter { expanded || $0.isCommandGroup } }
    private var rows: [StaffItem] { items.filter { !expanded && !$0.isCommandGroup } }

    var body: some View {
        ForEach(Array(groups.enumerated()), id: \.offset) { group in
            Section {
                ForEach(group.element.actions, id: \.key) { option in
                    SettingsLinkRow(title: option.label, destructive: option.isDestructive) {
                        choose(option, name: expanded ? group.element.title : nil)
                    }.disabled(model.state.busy)
                }
            } header: {
                if group.element.title != title { Text(group.element.title) }
            }
        }
        if !rows.isEmpty {
            Section {
                ForEach(Array(rows.enumerated()), id: \.offset) { row in
                    if let more = row.element.actions.first, more.key == "more" {
                        SettingsLinkRow(title: more.label) { onMore(more.subject) }.disabled(model.state.busy)
                    } else {
                        StaffItemRow(item: row.element) { choose($0, name: row.element.title) }
                    }
                }
            }
        }
    }

    private func choose(_ option: StaffOption, name: String?) {
        if option.runsAtOnce {
            model.client.applyStaff(option: option, values: [], completion: onResult)
        } else {
            pending = StaffAction(option: option, name: name)
        }
    }
}

private struct StaffItemRow: View {
    @EnvironmentObject var model: CommunityModel
    let item: StaffItem
    let choose: (StaffOption) -> Void

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text(item.title)
                if !item.detail.isEmpty {
                    Text(detail).yapperFont(.caption).foregroundStyle(muted).textSelection(.enabled)
                }
            }
            Spacer(minLength: 0)
            if item.actions.count == 1, let option = item.actions.first {
                Button(option.label) { choose(option) }.buttonStyle(.bordered).disabled(model.state.busy)
            } else if !item.actions.isEmpty {
                Menu {
                    ForEach(item.actions.filter { !$0.isDestructive }, id: \.key, content: button)
                    Divider()
                    ForEach(item.actions.filter(\.isDestructive), id: \.key, content: button)
                } label: {
                    Image(systemName: "ellipsis")
                        #if os(iOS)
                        .frame(width: 44, height: 44).contentShape(Rectangle())
                        #endif
                }
                #if os(macOS)
                .menuStyle(.button).buttonStyle(.bordered).menuIndicator(.hidden).fixedSize()
                #endif
                .disabled(model.state.busy)
                .accessibilityLabel(model.text("actions") + " · " + item.title)
            }
        }
    }

    private func button(_ option: StaffOption) -> some View {
        Button(option.label, role: option.isDestructive ? .destructive : nil) { choose(option) }
    }

    /// Invitations and the moderation log give a timestamp here.
    private var detail: String {
        serverDate(item.detail)?.formatted(.dateTime.day().month().year().hour().minute().locale(Locale(identifier: model.language)))
            ?? item.detail
    }
}
