import SwiftUI
#if os(iOS)
import YapperShared
#endif

struct StaffSettings: View {
    @EnvironmentObject var model: CommunityModel
    @Environment(\.dismiss) private var dismiss
    var channel: Channel? = nil
    var voiceTarget: VoiceStaffTarget? = nil
    @State private var section: String?
    @State private var cursor = ""
    @State private var page: StaffPage?
    @State private var pending: StaffOption?
    @State private var inputs: [String] = []
    @State private var invitation: String?
    @State private var invitationAfterDismissal: String?
    @State private var error: String?
    @State private var search = ""
    @State private var role = ""

    init(channel: Channel? = nil, voiceTarget: VoiceStaffTarget? = nil) {
        self.channel = channel
        self.voiceTarget = voiceTarget
    }

    private func t(_ key: String) -> String { model.text(key) }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    if let channel {
                        if let current = model.state.membership?.channels.first(where: { $0.id == channel.id }) {
                            staffRow(StaffItem(title: current.name, detail: "", actions: model.client.channelStaffActions(channel: current, locale: model.language)))
                        }
                    } else if let voiceTarget {
                        if let page {
                            if let problem = page.error { Text(t(problem)).foregroundStyle(danger) }
                            if page.items.isEmpty && page.error == nil { Text(t("noResults")).foregroundStyle(muted) }
                            ForEach(Array(page.items.enumerated()), id: \.offset) { staffRow($0.element) }
                        } else {
                            ProgressView().task(id: model.state.busy) {
                                guard !model.state.busy else { return }
                                model.client.voiceStaffActions(identity: voiceTarget.identity, channel: voiceTarget.channel, locale: model.language) { page = $0 }
                            }
                        }
                    } else if let section {
                        sectionContent(section)
                    } else {
                        sections
                    }
                }.padding(16).frame(maxWidth: .infinity, alignment: .leading)
            }.background(appBackground)
                .navigationTitle(channel?.name ?? voiceTarget?.name ?? t(section ?? "preferences"))
                .inlineAppleTitle()
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button(t("dismiss")) { dismiss() } } }
        }
        .sheet(isPresented: Binding(get: { pending != nil }, set: { if !$0 { pending = nil } }),
               onDismiss: showInvitation) {
            if let pending {
                NavigationStack {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 12) {
                            ForEach(pending.fields.indices, id: \.self) { index in
                                let field = pending.fields[index]
                                if field.kind != "hidden" {
                                    Field(label: t(field.label), value: $inputs[index], protected: field.kind == "password",
                                          keyboard: field.kind == "number" ? .numberPad : field.kind == "decimal" ? .decimalPad : .default)
                                }
                            }
                            if pending.key == "deleteChannel" || pending.key == "archiveChannel" {
                                Text(model.state.membership?.channels.first { $0.id == pending.subject }?.name ?? "")
                                Text(t(pending.key == "deleteChannel" ? "deleteChannelWarning" : "archiveChannelWarning"))
                            }
                            if pending.key == "mod:mute" || pending.key == "mod:unmute" {
                                Text(t("forcedMuteScope"))
                            }
                            if pending.key == "resetPassword" { Text(t("passwordResetNotice")) }
                            if let error { Text(t(error)).foregroundStyle(danger) }
                            if pending.key == "moveCategory" {
                                Button(t("uncategorized")) { submit(pending, values: [""]) }.frame(minHeight: 44)
                                ForEach(model.state.membership?.categories ?? [], id: \.id) { category in
                                    Button(category.name) { submit(pending, values: [category.id]) }.frame(minHeight: 44)
                                }
                            } else {
                                Primary(title: t("save"), enabled: !model.state.busy) { submit(pending, values: inputs) }
                            }
                        }.padding(16).frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .background(appBackground)
                    .navigationTitle(pending.label).inlineAppleTitle()
                    .toolbar { ToolbarItem(placement: .cancellationAction) {
                        Button(t("cancel")) { self.pending = nil }.disabled(model.state.busy)
                    } }
                }
                .presentationDetents([.medium, .large])
                .interactiveDismissDisabled(model.state.busy)
            }
        }
        .alert(t("invitationCode"), isPresented: Binding(get: { invitation != nil }, set: { if !$0 { invitation = nil } })) {
            Button(t("copy")) { if let invitation {
                    #if os(macOS)
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(invitation, forType: .string)
                    #else
                    UIPasteboard.general.string = invitation
                    #endif
                }
                invitation = nil }
            Button(t("dismiss"), role: .cancel) { invitation = nil }
        } message: { Text(invitation ?? "") }
    }

    private var sections: some View {
        let names = staffSectionsForRole(model.state.membership?.participant.role ?? "")
        return ForEach(names, id: \.self) { name in
            let title = t(name)
            Button {
                section = name
                page = nil
                error = nil
            } label: {
                HStack {
                    Text(title)
                    Spacer()
                    Image(systemName: "chevron.right").yapperFont(.caption).foregroundStyle(muted)
                }.frame(minHeight: 44)
            }
            Rectangle().fill(divider).frame(height: 1)
        }
    }

    @ViewBuilder private func sectionContent(_ section: String) -> some View {
        Button(t("back")) { self.section = nil; cursor = ""; page = nil; search = ""; role = "" }
        if section == "membersAndRoles" {
            TextField(t("searchRoles"), text: $search)
                .onSubmit { cursor = ""; page = nil; if !model.state.busy { load(section) } }
            Picker(t("allRoles"), selection: $role) {
                Text(t("allRoles")).tag("")
                Text(t("participant")).tag("participant")
                Text(t("moderator")).tag("moderator")
            }
            .onChange(of: role) { cursor = ""; page = nil }
        }
        if let page {
            if let problem = page.error { Text(t(problem)).foregroundStyle(danger) }
            if page.items.isEmpty && page.error == nil { Text(t("noResults")).foregroundStyle(muted) }
            ForEach(Array(page.items.enumerated()), id: \.offset) { entry in
                staffRow(entry.element)
            }
        } else {
            ProgressView()
                .task { if !model.state.busy { load(section) } }
                .onChange(of: model.state.busy) { if !model.state.busy && page == nil { load(section) } }
        }
    }

    @ViewBuilder private func staffRow(_ item: StaffItem) -> some View {
        Rectangle().fill(divider).frame(height: 1)
        Text(item.title).yapperFont(.headline)
        if !item.detail.isEmpty { Text(item.detail).yapperFont(.caption).foregroundStyle(muted) }
        ForEach(Array(item.actions.enumerated()), id: \.offset) { entry in
            Button { choose(entry.element) } label: {
                Text(entry.element.label).frame(minHeight: 44, alignment: .leading)
            }.disabled(model.state.busy)
        }
    }

    private func load(_ section: String) {
        let requestedCursor = cursor
        let requestedSearch = search
        let requestedRole = role
        model.client.filteredStaffPage(section: section, cursor: requestedCursor, search: requestedSearch, role: requestedRole, locale: model.language) { incoming in
            if self.section == section && self.cursor == requestedCursor && search == requestedSearch && role == requestedRole { page = incoming }
        }
    }

    private func choose(_ action: StaffOption) {
        if action.key == "more" {
            cursor = action.subject
            page = nil
        } else {
            inputs = action.fields.map(\.value)
            error = nil
            pending = action
        }
    }

    private func submit(_ option: StaffOption, values: [String]) {
        model.client.applyStaff(option: option, values: values) { result in
            if result.error == "voiceTargetGone" {
                page = StaffPage(items: [], error: "voiceTargetGone")
            } else if let problem = result.error {
                // The form stays open with the entered values, so the user can correct them.
                error = problem
                return
            } else { page = nil }
            invitationAfterDismissal = result.value
            pending = nil
        }
    }

    private func showInvitation() {
        error = nil
        invitation = invitationAfterDismissal
        invitationAfterDismissal = nil
    }
}

struct VoiceStaffTarget: Identifiable {
    let identity, channel, name: String
    var id: String { identity }
}

struct VoiceStaffButton: View {
    @EnvironmentObject var model: CommunityModel
    let target: VoiceStaffTarget
    let onOpen: (VoiceStaffTarget) -> Void

    var body: some View {
        if ["owner", "moderator"].contains(model.state.membership?.participant.role ?? "") {
            Button { onOpen(target) } label: { Image(systemName: "ellipsis").frame(minWidth: 34, minHeight: 34) }
                .buttonStyle(.plain)
                .accessibilityLabel(t("participantActions") + " · " + target.name)
        }
    }

    private func t(_ key: String) -> String { model.text(key) }
}

struct ChannelStaffButton: View {
    @EnvironmentObject var model: CommunityModel
    let channel: Channel
    @State private var showing = false

    var body: some View {
        if ["owner", "moderator"].contains(model.state.membership?.participant.role ?? "") {
            Button { showing = true } label: { Image(systemName: "ellipsis").frame(minWidth: 34, minHeight: 34) }
                .buttonStyle(.plain)
                .accessibilityLabel(model.text("channelActions") + " · " + channel.name)
                .sheet(isPresented: $showing) { StaffSettings(channel: channel) }
        }
    }
}
