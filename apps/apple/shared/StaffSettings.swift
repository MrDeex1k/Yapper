import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// Settings of the whole community, for its owner and moderators.
struct StaffSettings: View {
    @EnvironmentObject var model: CommunityModel
    @Environment(\.dismiss) private var dismiss
    #if os(macOS)
    @State private var selected: String?
    #endif

    private func t(_ key: String) -> String { model.text(key) }
    private var sections: [String] { staffSectionsForRole(model.state.membership?.participant.role ?? "") }

    var body: some View {
        #if os(macOS)
        let section = selected ?? sections.first ?? ""
        HStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 3) {
                Text(t("preferences")).yapperFont(.headline).padding(.horizontal, 10).padding(.bottom, 10)
                    .accessibilityAddTraits(.isHeader)
                ForEach(sections, id: \.self) { name in
                    let active = name == section
                    Button { selected = name } label: {
                        Label { Text(t(name)).multilineTextAlignment(.leading) } icon: {
                            Image(systemName: symbol(name)).foregroundStyle(muted).frame(width: 18)
                        }
                        .padding(.horizontal, 10).frame(maxWidth: .infinity, minHeight: 32, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .background(active ? selectedSurface : .clear, in: .rect(cornerRadius: 7))
                    .accessibilityAddTraits(active ? .isSelected : [])
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 10).padding(.top, 20)
            .frame(width: 230).frame(maxHeight: .infinity)
            .background(appBackground)
            Rectangle().fill(divider).frame(width: 1)
            VStack(alignment: .leading, spacing: 0) {
                HStack {
                    Text(t(section)).yapperFont(.headline).accessibilityAddTraits(.isHeader)
                    Spacer()
                    Button(t("close")) { dismiss() }.keyboardShortcut(.cancelAction)
                }.padding(.horizontal, 20).padding(.top, 16)
                StaffSection(section: section).id(section)
            }
        }
        .yapperFont(.body)
        .tint(foreground)
        .frame(width: 720, height: 500)
        .background(panel)
        #else
        NavigationStack {
            List(sections, id: \.self) { name in
                NavigationLink(value: name) {
                    Label { Text(t(name)) } icon: { Image(systemName: symbol(name)).foregroundStyle(muted) }
                }.listRowBackground(selectedSurface)
            }
            .scrollContentBackground(.hidden)
            .background(panel)
            .navigationTitle(t("preferences")).inlineAppleTitle()
            .navigationDestination(for: String.self) { name in
                StaffSection(section: name).navigationTitle(t(name)).inlineAppleTitle()
            }
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button(t("close")) { dismiss() } } }
        }
        .tint(foreground)
        #endif
    }

    private func symbol(_ section: String) -> String {
        switch section {
        case "admissionSettings": "slider.horizontal.3"
        case "fileStorage": "externaldrive"
        case "manageChannels": "number"
        case "membersAndRoles": "person.badge.shield.checkmark"
        case "participants": "person.2"
        default: "list.bullet.rectangle"
        }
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
                .sheet(isPresented: $showing) { StaffTargetSheet(target: .channel(channel)) }
        }
    }
}
