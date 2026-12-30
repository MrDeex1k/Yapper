import SwiftUI
import LiveKit

@main
struct MacApp: App {
    @NSApplicationDelegateAdaptor(MacAppDelegate.self) private var delegate
    @StateObject private var model = CommunityModel()
    @StateObject private var audioRoutes = DesktopAudioRoutes()
    @AppStorage("messageTextSize") private var messageSize = 0
    @AppStorage("foregroundPushToTalk") private var pushToTalk = false
    @AppStorage(GlobalKey.setting) private var globalKey = GlobalKey.off
    @StateObject private var globalPushToTalk = GlobalPushToTalk()
    @Environment(\.openWindow) private var openWindow
    /// The person dragged the icon out of the menu bar. The next call shows it again.
    @State private var menuBarHidden = false
    private var textScale: CGFloat {
        guard DesktopTextSettings.sizes.contains(messageSize) else { return 1 }
        return CGFloat(messageSize) / NSFont.preferredFont(forTextStyle: .body).pointSize
    }
    /// The key to listen for now. Outside a call the key belongs to other apps.
    private var activeGlobalKey: GlobalKey {
        guard pushToTalk, let voice = model.state.voice, voice.connected, voice.canPublish, !voice.deafened else { return .off }
        return globalKey
    }

    var body: some Scene {
        Window("Yapper", id: "community") {
            Group {
                if let member = model.state.membership { DesktopWorkspace(member: member) }
                else { Entry().frame(maxWidth: .infinity, maxHeight: .infinity).background(appBackground) }
            }
            .yapperFont(.body)
            .environment(\.yapperTextScale, textScale)
            .environmentObject(model)
            .environmentObject(audioRoutes)
            .environmentObject(globalPushToTalk)
            .foregroundStyle(foreground)
            .preferredColorScheme(.dark)
            .tint(accent)
            .frame(minWidth: 620, minHeight: 440)
            .onAppear {
                model.showWindow = { openWindow(id: "community") }
                model.windowOpen = true
            }
            .onDisappear { model.windowOpen = false }
            // The remembered devices apply from the start of a call, not only after the settings open.
            .onChange(of: model.state.voice?.channel.id) { _, channel in
                menuBarHidden = false
                if channel != nil { audioRoutes.observeDevices() }
            }
        }
        .defaultSize(width: 1100, height: 740)
        .windowResizability(.contentMinSize)
        // On the scene, because the call goes on without the window.
        .onChange(of: activeGlobalKey) { _, key in
            globalPushToTalk.listen(for: key, setHeld: model.setPushToTalkHeld)
        }
        .commands {
            CommandMenu(Text(model.text("channels"))) {
                Button(model.text("previousChannel")) { model.selectChannel(offset: -1) }
                    .keyboardShortcut(.upArrow, modifiers: [.command, .option])
                Button(model.text("nextChannel")) { model.selectChannel(offset: 1) }
                    .keyboardShortcut(.downArrow, modifiers: [.command, .option])
            }
            CommandMenu(Text(model.text("conversation"))) {
                Button(model.text("searchMessages"), action: model.openSearch)
                    .keyboardShortcut("f", modifiers: .command)
                    .disabled(model.state.channel == nil)
                Divider()
                VoiceCommands(model: model, pushToTalk: pushToTalk)
            }
        }

        // The call goes on after the window closes, so its controls stay within reach.
        MenuBarExtra(isInserted: Binding(get: { model.state.voice != nil && !menuBarHidden },
                                         set: { if !$0 { menuBarHidden = true } })) {
            if let voice = model.state.voice {
                Text(voice.channel.name)
                Text(model.text(voice.status))
                Divider()
            }
            VoiceCommands(model: model, pushToTalk: pushToTalk)
            Divider()
            Button(model.text("showYapper"), action: model.showApp)
        } label: {
            Image(systemName: model.state.voice?.microphone == true ? "mic.fill" : "mic.slash.fill")
                .accessibilityLabel("Yapper, " + model.text(model.state.voice?.status ?? "micMuted"))
        }

        Settings {
            DesktopTextSettings(model: model, size: $messageSize)
                .yapperFont(.body)
                .environment(\.yapperTextScale, textScale)
        }
    }
}

private extension VoiceState {
    var status: String {
        if !connected { return "connecting" }
        if deafened { return "soundOff" }
        if !canPublish { return "listeningOnly" }
        return microphone ? "micActive" : "micMuted"
    }
}

/// Call controls for the main menu and the menu bar icon.
private struct VoiceCommands: View {
    @ObservedObject var model: CommunityModel
    let pushToTalk: Bool

    var body: some View {
        let voice = model.state.voice
        if !pushToTalk {
            Button(model.text(voice?.microphone == true ? "micOn" : "micOff"), action: model.toggleMic)
                .keyboardShortcut("m", modifiers: [.command, .shift])
                .disabled(voice?.connected != true || voice?.deafened == true || voice?.canPublish != true)
        }
        Button(model.text(voice?.deafened == true ? "undeafen" : "deafen"), action: model.toggleDeafen)
            .keyboardShortcut("d", modifiers: [.command, .shift])
            .disabled(voice == nil)
        Button(model.text("leaveVoice"), action: model.leaveVoice)
            .keyboardShortcut("e", modifiers: [.command, .shift])
            .disabled(voice == nil)
    }
}

extension EnvironmentValues {
    @Entry var yapperTextScale: CGFloat = 1
}

struct DesktopTextStyle: ViewModifier {
    @Environment(\.yapperTextScale) private var scale
    let font: Font

    func body(content: Content) -> some View {
        content.font(font.scaled(by: scale))
    }
}

private struct DesktopTextSettings: View {
    static let sizes = [12, 14, 16, 18, 20]

    @ObservedObject var model: CommunityModel
    @Binding var size: Int
    @AppStorage(Attention.setting) private var notifications = false
    @State private var denied = false

    var body: some View {
        Form {
            Picker(model.text("messageTextSize"), selection: $size) {
                Text(model.text("defaultTextSize")).tag(0)
                ForEach(Self.sizes, id: \.self) { size in
                    Text(verbatim: "\(size) pt").tag(size)
                }
            }
            AppearanceSettings(model: model)
            Toggle(model.text("messageNotifications"), isOn: $notifications)
                .onChange(of: notifications) { _, wanted in
                    guard wanted else { return }
                    denied = false
                    Task {
                        guard await !Attention.allow() else { return }
                        notifications = false
                        denied = true
                    }
                }
            if denied { Text(model.text("notificationsDenied")).yapperFont(.caption).foregroundStyle(danger) }
        }
        .formStyle(.grouped)
        .frame(width: 460)
        .fixedSize(horizontal: false, vertical: true)
    }
}

struct DesktopWorkspace: View {
    @AppStorage("neutralAvatars") private var neutral = false
    @EnvironmentObject var model: CommunityModel
    let member: Membership
    @State private var columns = NavigationSplitViewVisibility.all
    @State private var staff = false
    @State private var passwordForm = false
    @State private var signOutEverywhere = false
    @State private var voiceStaffTarget: VoiceStaffTarget?
    @State private var audio = false
    @AppStorage("foregroundPushToTalk") private var pushToTalk = false
    @FocusState private var composerFocused: Bool
    private func t(_ key: String) -> String { model.text(key) }
    private var state: CommunityState { model.state }

    var body: some View {
        NavigationSplitView(columnVisibility: $columns) {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 10) {
                    Image("Brand").resizable().frame(width: 32, height: 32).clipShape(.rect(cornerRadius: 8))
                    Text(state.installation?.name ?? "Yapper").yapperFont(.headline).lineLimit(2)
                    Spacer()
                }.padding(14)
                Divider()
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 3) {
                        catalog(voice: false)
                        catalog(voice: true)
                    }.padding(9)
                }
                if let voice = state.voice { voiceDock(voice) }
                Rectangle().fill(divider).frame(height: 1)
                HStack {
                    Text(String(member.participant.nickname.prefix(1)).uppercased()).fontWeight(.semibold)
                        .frame(width: 32, height: 32).background(neutral ? selectedSurface : avatarColor(member.participant.id), in: Circle())
                    VStack(alignment: .leading) {
                        Text(member.participant.nickname).fontWeight(.semibold)
                        Text(t(member.participant.role)).yapperFont(.caption).foregroundStyle(muted)
                    }
                    Spacer()
                    Menu {
                        SettingsLink { Text(t("appSettings")) }
                        if member.participant.role != "participant" {
                            Button(t("preferences")) { staff = true }
                        }
                        Button(t("changeServer")) { model.leaveVoice(); model.client.switchServer() }
                        if member.account {
                            Button(t("changePassword")) { passwordForm = true }
                            Button(t("signOut")) { model.leaveVoice(); model.client.signOut() }
                            Button(t("signOutEverywhere")) { signOutEverywhere = true }
                        }
                    } label: { Label(t("preferences"), systemImage: "gearshape").labelStyle(.iconOnly) }
                    .menuIndicator(.hidden).menuStyle(.borderlessButton).tint(muted).fixedSize()
                    .disabled(state.busy).accessibilityLabel(t("preferences")).help(t("preferences"))
                }
                // As tall as the one-line composer, so that both dividers form one line.
                .padding(.horizontal, 12).frame(height: 60)
            }.frame(maxWidth: .infinity, maxHeight: .infinity).background(navigation)
                .navigationSplitViewColumnWidth(min: 208, ideal: 252, max: 330)
        } detail: {
            VStack(spacing: 0) {
                if let problem = state.connectionProblem {
                    HStack {
                        Text(t(problem)).foregroundStyle(danger)
                        Button(t("reconnect"), action: model.client.reconnect)
                    }.padding(8)
                }
                Chat(composerFocused: $composerFocused)
            }
            .background(appBackground)
            .navigationTitle(state.channel.map { "# " + $0.name } ?? t("channels"))
            .toolbar {
                ToolbarItem(placement: .primaryAction) {
                    HStack(spacing: 14) {
                        HStack(spacing: 6) {
                            Circle()
                                .fill(state.connected ? .green : state.connectionProblem == nil ? .yellow : danger)
                                .frame(width: 6, height: 6)
                            Text(t(state.connected ? "connected" : state.connectionProblem == nil ? "connecting" : "disconnected"))
                                .yapperFont(.callout).foregroundStyle(muted)
                        }
                        .accessibilityElement(children: .combine)
                        Divider().frame(height: 16)
                        SymbolButton(symbol: "magnifyingglass", title: t("searchMessages"), color: foreground, action: model.openSearch)
                            .disabled(state.channel == nil)
                        Menu {
                            Picker(t("language"), selection: Binding(get: { model.language }, set: { language in
                                if language != model.language { model.changeLanguage() }
                            })) {
                                Text("Polski").tag("pl")
                                Text("English").tag("en")
                            }.pickerStyle(.inline)
                        } label: {
                            HStack(spacing: 6) {
                                Text(model.language.uppercased()).yapperFont(.callout.weight(.medium))
                                Image(systemName: "chevron.down").font(.system(size: 9, weight: .semibold))
                            }.padding(.horizontal, 9).frame(height: 26)
                            .contentShape(Capsule())
                        }
                        .menuStyle(.borderlessButton).menuIndicator(.hidden).tint(foreground)
                        .frame(minWidth: 46)
                        .contentShape(Capsule())
                        .glassEffect(.regular.interactive(), in: Capsule())
                        .accessibilityLabel(t("language")).accessibilityValue(model.language.uppercased())
                        .help(t("language"))
                    }.padding(.horizontal, 4)
                }
                .sharedBackgroundVisibility(.hidden)
            }
        }
        .sheet(isPresented: $model.searchOpen) { MessageSearch() }
        .sheet(item: $voiceStaffTarget) { StaffTargetSheet(target: .voice($0)) }
        .sheet(isPresented: $staff) { StaffSettings() }
        .accountDialogs(passwordForm: $passwordForm, signOutEverywhere: $signOutEverywhere)
        .sheet(isPresented: $audio) { DesktopAudioSettings(pushToTalk: $pushToTalk) }
        .background(PushToTalkKey(enabled: pushToTalk && state.voice?.connected == true && state.voice?.canPublish == true
                                  && state.voice?.deafened == false && !composerFocused && !audio && !staff && !passwordForm && voiceStaffTarget == nil && !model.searchOpen,
                                  setHeld: model.setPushToTalkHeld))
    }

    @ViewBuilder private func catalog(voice: Bool) -> some View {
        let channels = member.channels.filter { $0.kind == (voice ? "voice" : "text") && !(voice && $0.archived) }
        if !channels.isEmpty {
            Text(t(voice ? "voiceChannels" : "textChannels")).yapperFont(.caption.bold()).foregroundStyle(muted)
                .padding(.top, 12).padding(.horizontal, 9)
            ForEach([Category(id: "", name: "")] + member.categories, id: \.id) { category in
                let group = channels.filter { $0.categoryId == category.id }
                if !group.isEmpty && !category.name.isEmpty {
                    Text(category.name).yapperFont(.caption).foregroundStyle(muted).padding(.leading, 10).padding(.top, 4)
                }
                ForEach(group, id: \.id) { channel in
                    let active = state.channel?.id == channel.id || state.voice?.channel.id == channel.id
                    let unread = state.unread.contains(channel.id)
                    HStack(spacing: 4) {
                    Button {
                        composerFocused = false
                        if voice { model.joinVoice(channel) } else { model.client.select(channel: channel) }
                    } label: {
                        HStack {
                            Image(systemName: voice ? "speaker.wave.2" : "number").foregroundStyle(active ? accent : muted)
                            Text(channel.name).fontWeight(unread ? .semibold : nil).lineLimit(1)
                            Spacer()
                            if unread { UnreadMark() }
                            if channel.archived { Image(systemName: "archivebox").accessibilityLabel(t("archived")) }
                        }.padding(.horizontal, 10).frame(minHeight: 34).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain).background(active ? selectedSurface : .clear, in: .rect(cornerRadius: 7))
                    .accessibilityAddTraits(active ? .isSelected : [])
                    .accessibilityValue(unread ? t("unreadMessages") : "")
                    .disabled(state.connectionProblem != nil || voice && state.joiningVoice)
                    ChannelStaffButton(channel: channel)
                    }
                    if voice, let call = state.voice, call.channel.id == channel.id {
                        ForEach(call.peers, id: \.id) { peer in
                            HStack {
                                Circle().fill(peer.microphoneMuted ? danger : peer.speaking ? .green : muted).frame(width: 6, height: 6)
                                Text(peer.name).lineLimit(1)
                                if !peer.local {
                                    Spacer()
                                    VoiceStaffButton(target: VoiceStaffTarget(identity: peer.mediaIdentity, channel: channel.id, name: peer.name)) { voiceStaffTarget = $0 }
                                }
                            }.yapperFont(.caption).padding(.leading, 30)
                                .accessibilityValue(peer.microphoneMuted ? t("micMuted") : peer.speaking ? t("speaking") : "")
                        }
                    }
                }
            }
        }
    }

    private func voiceDock(_ voice: VoiceState) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Divider()
            Text(voice.channel.name).yapperFont(.headline)
            Text(t(voice.status)).yapperFont(.caption).foregroundStyle(muted)
            GlassEffectContainer(spacing: 5) {
                HStack(spacing: 5) {
                    if !pushToTalk {
                        control(voice.microphone ? "mic" : "mic.slash", t(voice.microphone ? "micOn" : "micOff"), model.toggleMic)
                            .disabled(!voice.connected || voice.deafened || !voice.canPublish)
                    }
                    control(voice.deafened ? "speaker.slash" : "headphones", t(voice.deafened ? "undeafen" : "deafen"), model.toggleDeafen)
                    control("slider.horizontal.3", t("audioSettings")) { audio = true }
                    control("phone.down", t("leaveVoice"), model.leaveVoice).foregroundStyle(danger)
                }
            }
        }.padding(12)
    }

    private func control(_ symbol: String, _ title: String, _ action: @escaping () -> Void) -> some View {
        let shape = RoundedRectangle(cornerRadius: 8)
        return Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 14, weight: .medium))
                .frame(maxWidth: .infinity)
                .frame(height: 32)
                .contentShape(shape)
        }
        .buttonStyle(.plain)
        .glassEffect(.regular.interactive(), in: shape)
        .help(title)
        .accessibilityLabel(title)
    }
}

@MainActor
private final class DesktopAudioRoutes: ObservableObject {
    @Published private(set) var inputs: [AudioDevice] = []
    @Published private(set) var outputs: [AudioDevice] = []
    // nil follows the system route. LiveKit can report an empty active ID while audio is idle.
    @Published private(set) var inputID: String?
    @Published private(set) var outputID: String?

    /// The user's choice. It stays saved while the device is not connected.
    private struct PreferredDevice: Codable {
        let id, name: String

        /// A device can get a new identifier when it is connected again, so the name is the second choice.
        func match(in devices: [AudioDevice]) -> AudioDevice? {
            devices.first { $0.deviceId == id } ?? devices.first { $0.name == name }
        }
    }

    private enum Preference: String { case input = "voiceInput", output = "voiceOutput" }

    private var manager: AudioManager { AudioManager.shared }

    func observeDevices() {
        manager.onDeviceUpdate = { [weak self] _ in Task { @MainActor in self?.refresh() } }
        refresh()
    }

    func selectInput(_ id: String?) {
        let device = inputs.first { $0.deviceId == id }
        save(device, as: .input)
        useInput(device)
    }

    func selectOutput(_ id: String?) {
        let device = outputs.first { $0.deviceId == id }
        save(device, as: .output)
        useOutput(device)
    }

    private func save(_ device: AudioDevice?, as preference: Preference) {
        let value = device.flatMap { try? JSONEncoder().encode(PreferredDevice(id: $0.deviceId, name: $0.name)) }
        UserDefaults.standard.set(value, forKey: preference.rawValue)
    }

    private func preferred(_ preference: Preference, in devices: [AudioDevice]) -> AudioDevice? {
        UserDefaults.standard.data(forKey: preference.rawValue)
            .flatMap { try? JSONDecoder().decode(PreferredDevice.self, from: $0) }?.match(in: devices)
    }

    private func useInput(_ selected: AudioDevice?) {
        let device = selected ?? manager.defaultInputDevice
        inputID = device.isDefault ? nil : device.deviceId
        manager.inputDevice = device
    }

    private func useOutput(_ selected: AudioDevice?) {
        let device = selected ?? manager.defaultOutputDevice
        outputID = device.isDefault ? nil : device.deviceId
        manager.outputDevice = device
    }

    private func refresh() {
        inputs = manager.inputDevices.filter { !$0.isDefault }
        outputs = manager.outputDevices.filter { !$0.isDefault }
        let input = preferred(.input, in: inputs)
        if input?.deviceId != inputID { useInput(input) }
        let output = preferred(.output, in: outputs)
        if output?.deviceId != outputID { useOutput(output) }
    }
}

private struct DesktopAudioSettings: View {
    @EnvironmentObject var model: CommunityModel
    @Environment(\.dismiss) private var dismiss
    @Binding var pushToTalk: Bool
    @EnvironmentObject private var routes: DesktopAudioRoutes
    @EnvironmentObject private var globalPushToTalk: GlobalPushToTalk
    @AppStorage(GlobalKey.setting) private var globalKey = GlobalKey.off

    var body: some View {
        SettingsForm(title: model.text("audioSettings"), cancel: model.text("close"), onCancel: { dismiss() }) {
            Section {
                Toggle(model.text("microphoneOnJoin"), isOn: $model.microphoneOnJoin)
                    .disabled(pushToTalk)
                if model.state.voice?.canPublish == true {
                    Toggle(isOn: $pushToTalk) {
                        Text(model.text("pushToTalk"))
                        Text(model.text("holdSpace"))
                    }
                    .onChange(of: pushToTalk) { model.setPushToTalkHeld(false) }
                    if pushToTalk {
                        Picker(model.text("globalKey"), selection: $globalKey) {
                            ForEach(GlobalKey.allCases) { key in
                                Text(key.label(space: model.text("spaceKey")) ?? model.text("globalKeyOff")).tag(key)
                            }
                        }
                        if globalPushToTalk.unavailable {
                            Text(model.text("globalKeyUnavailable")).yapperFont(.caption).foregroundStyle(danger)
                        }
                    }
                }
            }
            Section {
                devicePicker("inputDevice", devices: routes.inputs,
                             selection: Binding(get: { routes.inputID }, set: routes.selectInput))
                devicePicker("outputDevice", devices: routes.outputs,
                             selection: Binding(get: { routes.outputID }, set: routes.selectOutput))
            }
            let peers = model.state.voice?.peers.filter { !$0.local } ?? []
            if !peers.isEmpty {
                Section(model.text("volume")) {
                    ForEach(peers, id: \.id) { peer in
                        Slider(value: Binding(get: { model.volume(peer.id) }, set: { model.changeVolume(peer.id, $0) }),
                               in: 0...1) { Text(peer.name) }.accessibilityLabel(model.text("volume") + " · " + peer.name)
                    }
                }
            }
        }
        .onAppear(perform: routes.observeDevices)
    }

    private func devicePicker(_ title: String, devices: [AudioDevice], selection: Binding<String?>) -> some View {
        Picker(model.text(title), selection: selection) {
            Text(model.text("systemDefault")).tag(nil as String?)
            ForEach(devices) { device in
                Text(device.name).tag(Optional(device.deviceId))
            }
        }
    }
}
