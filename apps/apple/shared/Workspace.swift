import SwiftUI
#if os(iOS)
import YapperShared
#endif

func avatarColor(_ id: String) -> Color {
    guard let digit = id.last?.hexDigitValue else { return selectedSurface }
    return [Color(red: 57/255, green: 67/255, blue: 86/255),
            Color(red: 49/255, green: 80/255, blue: 75/255),
            Color(red: 87/255, green: 65/255, blue: 57/255),
            Color(red: 81/255, green: 62/255, blue: 80/255)][digit % 4]
}

struct AppearanceSettings: View {
    @ObservedObject var model: CommunityModel
    @AppStorage("denseChat") private var dense = false
    @AppStorage("neutralAvatars") private var neutral = false

    var body: some View {
        Toggle(model.text("denseChat"), isOn: $dense)
        Toggle(model.text("neutralAvatars"), isOn: $neutral)
        Button(model.text("resetAppearance")) { dense = false; neutral = false }
            .disabled(!dense && !neutral)
    }
}

struct SymbolButton: View {
    let symbol: String
    let title: String
    var color = muted
    var enabled = true
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: 17, weight: .medium))
                #if os(macOS)
                .frame(width: 28, height: 28)
                #else
                .frame(width: 44, height: 44)
                #endif
                .contentShape(Rectangle())
        }
        .foregroundStyle(color.opacity(enabled ? 1 : 0.4))
        .buttonStyle(.plain)
        .disabled(!enabled)
        .accessibilityLabel(title)
        .help(title)
    }
}

#if os(iOS)
struct Workspace: View {
    @EnvironmentObject var model: CommunityModel
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var drawer = false
    @GestureState private var drawerDrag: CGFloat = 0
    /// Stays set just past the end of a swipe, because the row under the finger acts at the same moment.
    @State private var drawerSwiped = false
    @State private var staffPanel = false
    @State private var passwordForm = false
    @State private var signOutEverywhere = false
    @State private var audioPanel = false
    @FocusState private var composerFocused: Bool

    private var state: CommunityState { model.state }
    private func t(_ key: String) -> String { model.text(key) }

    var body: some View {
        GeometryReader { window in
            let expanded = window.size.width >= 760
            let sidebarWidth = min(320, max(240, window.size.width * 0.24))
            HStack(spacing: 0) {
                if expanded, let member = state.membership {
                    channels(member)
                        .frame(width: sidebarWidth)
                    Divider().overlay(divider)
                }
                VStack(spacing: 0) {
                    HStack(spacing: 0) {
                        if expanded {
                            channelTitle(expanded: true)
                        } else {
                            Button {
                                composerFocused = false
                                withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.23)) { drawer.toggle() }
                            } label: {
                                channelTitle(expanded: false)
                            }
                            .buttonStyle(.plain)
                            .accessibilityHint(t("channels"))
                        }
                        SymbolButton(symbol: "magnifyingglass", title: t("searchMessages"),
                                     enabled: state.channel != nil && !drawer && !staffPanel && !passwordForm && !signOutEverywhere && !audioPanel && !model.messageOverlayOpen) {
                            composerFocused = false
                            model.searchOpen = true
                        }.padding(.trailing, 8)
                    }
                    if let problem = state.connectionProblem {
                        HStack {
                            Text(t(problem)).yapperFont(.caption).foregroundStyle(danger)
                            Spacer()
                            Button(t("reconnect"), action: model.client.reconnect).disabled(state.busy)
                                .yapperFont(.caption.weight(.semibold)).frame(minHeight: 44)
                        }.padding(.horizontal, 16)
                    } else if !state.connected {
                        Text(t("connecting")).yapperFont(.caption).foregroundStyle(muted)
                            .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 16).padding(.bottom, 5)
                    }
                    Rectangle().fill(divider).frame(height: 1)
                    Chat(composerFocused: $composerFocused)
                    if let voice = state.voice { voiceDock(voice) }
                }
            }
            .allowsHitTesting(!drawer)
            .accessibilityHidden(drawer)
            .overlay {
                ZStack(alignment: .leading) {
                    if !expanded, drawer, let member = state.membership {
                        Button(action: closeDrawer) {
                            Color.black.opacity(0.52).ignoresSafeArea()
                        }.buttonStyle(.plain).accessibilityLabel(t("close"))
                        VStack(spacing: 0) {
                            HStack {
                                Text(t("channels")).font(.headline)
                                Spacer()
                                SymbolButton(symbol: "xmark", title: t("close"), action: closeDrawer)
                                    .keyboardShortcut(.cancelAction)
                            }.padding(.horizontal, 12)
                            channels(member)
                        }
                        .frame(width: min(350, window.size.width * 0.88))
                        .background(navigation.ignoresSafeArea())
                        .offset(x: drawerDrag)
                        .simultaneousGesture(
                            DragGesture(minimumDistance: 20)
                                .updating($drawerDrag) { drag, offset, _ in
                                    // A mostly vertical drag scrolls the channels instead.
                                    guard abs(drag.translation.width) > abs(drag.translation.height) else { return }
                                    offset = min(0, drag.translation.width)
                                }
                                .onEnded { drag in
                                    let sideways = abs(drag.translation.width) > abs(drag.translation.height)
                                    if sideways && drag.predictedEndTranslation.width < -120 { closeDrawer() }
                                }
                        )
                        .onChange(of: drawerDrag) {
                            guard drawerDrag == 0 else { drawerSwiped = true; return }
                            Task {
                                try? await Task.sleep(for: .milliseconds(100))
                                drawerSwiped = false
                            }
                        }
                        .onDisappear { drawerSwiped = false }
                        .transition(.move(edge: .leading))
                    }
                }
            }
            .onChange(of: expanded) {
                if expanded { drawer = false }
            }
        }
        .sheet(isPresented: $model.searchOpen) { MessageSearch().environmentObject(model) }
        .sheet(isPresented: $staffPanel) { StaffSettings().environmentObject(model) }
        .accountDialogs(passwordForm: $passwordForm, signOutEverywhere: $signOutEverywhere)
        .sheet(isPresented: $audioPanel) { AudioSettings().environmentObject(model) }
    }

    private func closeDrawer() {
        withAnimation(reduceMotion ? nil : .easeOut(duration: 0.22)) { drawer = false }
    }

    private func channelTitle(expanded: Bool) -> some View {
        HStack(spacing: 9) {
            if !expanded {
                Image(systemName: "sidebar.left").foregroundStyle(muted).accessibilityHidden(true)
            }
            if state.channel != nil {
                Image(systemName: "number").yapperFont(.subheadline).foregroundStyle(muted).accessibilityHidden(true)
            }
            Text(state.channel?.name ?? t("channels"))
                .yapperFont(.subheadline.weight(.bold)).lineLimit(1)
                .accessibilityAddTraits(expanded ? .isHeader : [])
            Spacer()
            Circle()
                .fill(state.connectionProblem != nil ? danger : state.connected ? .green : .yellow)
                .frame(width: 7, height: 7)
                .accessibilityLabel(t(state.connectionProblem ?? (state.connected ? "connected" : "connecting")))
        }
        .frame(minHeight: expanded ? 52 : 48)
        .padding(.horizontal, 16)
        .contentShape(Rectangle())
    }

    private func channels(_ membership: Membership) -> some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 2) {
                HStack {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(state.installation?.name ?? "").yapperFont(.subheadline.bold()).lineLimit(1)
                        Text(membership.participant.nickname).yapperFont(.caption).foregroundStyle(muted)
                    }
                    Spacer()
                    LanguageButton()
                    Menu {
                        Menu(t("appearance")) { AppearanceSettings(model: model) }
                        if ["owner", "moderator"].contains(membership.participant.role) {
                            Button(t("preferences")) { staffPanel = true }
                        }
                        Button(t("changeServer")) {
                            model.leaveVoice()
                            model.client.switchServer()
                        }
                        if membership.account {
                            Button(t("changePassword")) { passwordForm = true }
                            Button(t("signOut")) {
                                model.leaveVoice()
                                model.client.signOut()
                            }
                            Button(t("signOutEverywhere")) { signOutEverywhere = true }
                        }
                    } label: {
                        Image(systemName: "slider.horizontal.3").frame(width: 44, height: 44)
                            .foregroundStyle(muted)
                    }.accessibilityLabel(t("preferences"))
                }.padding(.leading, 10)
                ForEach(membership.channelGroups, id: \.category.id) { group in
                    if !group.category.name.isEmpty {
                        Text(group.category.name).yapperFont(.subheadline.weight(.semibold)).foregroundStyle(muted)
                            .padding(.leading, 10).padding(.top, 8)
                    }
                    channelRows(group.text, voice: false)
                    channelRows(group.voice, voice: true)
                }
            }
            .padding(.horizontal, 8).padding(.bottom, 8)
        }
        .background(navigation)
    }

    @ViewBuilder private func channelRows(_ channels: [Channel], voice: Bool) -> some View {
        if !channels.isEmpty {
            Text(t(voice ? "voiceChannels" : "textChannels")).yapperFont(.caption.weight(.semibold))
                .foregroundStyle(muted).padding(.leading, 10).padding(.top, 4)
            ForEach(channels, id: \.id) { channel in
                let active = channel.id == state.channel?.id || channel.id == state.voice?.channel.id
                let unread = state.unread.contains(channel.id)
                HStack(spacing: 4) {
                Button {
                    guard !drawerSwiped else { return }
                    if voice { model.joinVoice(channel) }
                    else { model.client.select(channel: channel) }
                    composerFocused = false
                    if drawer { closeDrawer() }
                } label: {
                    HStack(spacing: 10) {
                        Image(systemName: voice ? "speaker.wave.2" : "number")
                            .yapperFont(.subheadline).foregroundStyle(active ? accent : muted).accessibilityHidden(true)
                        Text(channel.name).fontWeight(unread ? .semibold : nil)
                            .foregroundStyle(active || unread ? foreground : muted).lineLimit(1)
                        Spacer()
                        if unread { UnreadMark() }
                        if channel.archived { Text(t("archived")).yapperFont(.caption2).foregroundStyle(muted) }
                    }
                    .padding(.horizontal, 10).frame(minHeight: 44)
                    .background(active ? selectedSurface : navigation, in: .rect(cornerRadius: 7))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(state.connectionProblem != nil || voice && state.joiningVoice)
                .accessibilityAddTraits(active ? .isSelected : [])
                .accessibilityValue(unread ? t("unreadMessages") : "")
                ChannelStaffButton(channel: channel)
                }
            }
        }
    }

    private func voiceDock(_ voice: VoiceState) -> some View {
        VStack(spacing: 0) {
            Rectangle().fill(divider).frame(height: 1)
            HStack(spacing: 0) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(voice.channel.name).yapperFont(.subheadline.weight(.semibold)).lineLimit(1)
                    Text(t(!voice.connected ? "connecting" : voice.deafened ? "soundOff" :
                           !voice.canPublish ? "listeningOnly" : voice.microphone ? "micActive" : "micMuted"))
                        .yapperFont(.caption).foregroundStyle(muted).fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                SymbolButton(symbol: voice.microphone ? "mic" : "mic.slash",
                             title: t(voice.microphone ? "micOn" : "micOff"),
                             color: voice.microphone ? accent : foreground,
                             enabled: voice.connected && voice.canPublish && !voice.deafened, action: model.toggleMic)
                SymbolButton(symbol: voice.deafened ? "speaker.slash" : "headphones", title: t(voice.deafened ? "undeafen" : "deafen"),
                             color: voice.deafened ? accent : muted, action: model.toggleDeafen)
                SymbolButton(symbol: "slider.horizontal.3", title: t("audioSettings")) { audioPanel = true }
                SymbolButton(symbol: "phone.down", title: t("leaveVoice"), color: danger, action: model.leaveVoice)
            }
            .padding(.horizontal, 12).padding(.vertical, 3)
        }.background(navigation)
    }
}

#endif

/// The channel row announces the same state in words.
struct UnreadMark: View {
    var body: some View {
        Circle().fill(accent).frame(width: 8, height: 8).accessibilityHidden(true)
    }
}

struct Chat: View {
    @AppStorage("neutralAvatars") private var neutral = false
    @EnvironmentObject var model: CommunityModel
    @State private var draft = ""
    @State private var editing: Message?
    @State private var confirming: Message?
    @State private var sentCount = 0
    @State private var editBody = ""
    @State private var enlarged: Attachment?
    /// The message whose reaction panel is open.
    @State private var reacting: String?
    @State private var creatingPoll = false
    /// The poll that its author is about to close.
    @State private var closing: Message?
    /// Messages whose voters popover is open.
    @State private var openPollVotes = Set<String>()
    var composerFocused: FocusState<Bool>.Binding

    private var state: CommunityState { model.state }
    private var actionsAllowed: Bool { !state.busy && state.connectionProblem == nil }
    private var mayCompose: Bool { !state.sending && state.connectionProblem == nil }
    private var mayAddFiles: Bool { mayCompose && state.channel?.archived == false }
    private func t(_ key: String) -> String { model.text(key) }

    var body: some View {
        VStack(spacing: 0) {
            if state.openedWindow || state.targetSequence != nil {
                HStack {
                    Button(action: model.client.backToNewest) {
                        HStack {
                            Text(t("backToNewest"))
                            if state.newerArrived { UnreadMark() }
                        }
                    }.frame(minHeight: 44)
                    if state.hasNewer {
                        Spacer()
                        Button(t("loadNewer"), action: model.client.loadNewer)
                            .frame(minHeight: 44).disabled(state.loadingNewer)
                    }
                }.frame(maxWidth: .infinity).yapperFont(.subheadline.weight(.medium)).padding(.horizontal, 14)
            }
            if let channel = state.channel, let messages = state.messages, !messages.isEmpty || state.hasOlder || searchTarget != nil {
                Timeline(messages: messages, hasOlder: state.hasOlder, loadingOlder: state.loadingOlder || state.connectionProblem != nil,
                         olderTitle: t("loadOlder"), sentCount: sentCount, loadOlder: model.client.loadOlder,
                         target: searchTarget, navigation: state.navigation, hasNewer: state.hasNewer,
                         missingTitle: t("messageMissing"), loadingNewer: state.loadingNewer, loadNewer: model.client.loadNewer) {
                    messageRow($0, after: $1, channel: channel)
                }.id(channel.id)
            } else {
                empty
            }
            if let error = model.localError ?? state.error {
                HStack {
                    Text(t(error)).yapperFont(.caption).foregroundStyle(danger)
                    Spacer()
                    Button(t("dismiss")) { model.localError = nil; model.client.dismissError() }
                        .yapperFont(.caption.weight(.semibold)).frame(minHeight: 44)
                }.padding(.horizontal, 14)
            }
            if chatMessageLength(draft) > 2000 {
                Text(t("invalid_message")).yapperFont(.caption).foregroundStyle(danger)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 14)
            }
            if state.channel?.archived == true {
                Text(t("archivedNotice")).yapperFont(.caption).foregroundStyle(muted).padding(14)
            } else if state.channel != nil {
                Rectangle().fill(divider).frame(height: 1)
                if !state.files.isEmpty { DraftFiles() }
                HStack(spacing: 4) {
                    AddFilesButton(enabled: mayAddFiles) {
                        model.client.dismissError()
                        creatingPoll = true
                    }
                    TextField(t("messagePlaceholder"), text: Binding(get: { draft }, set: updateDraft),
                              prompt: Text(t("messagePlaceholder")).foregroundStyle(muted), axis: .vertical)
                        #if os(macOS)
                        .textFieldStyle(.plain)
                        .onSubmit(sendDraft)
                        #endif
                        .lineLimit(1...4).padding(10).frame(minHeight: 44)
                        .focused(composerFocused)
                        .background(panel, in: .rect(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(composerFocused.wrappedValue ? accent : controlLine))
                        .disabled(state.connectionProblem != nil)
                    SymbolButton(symbol: "arrow.right", title: t("send"), color: accent,
                                 enabled: canSend(draft, state.files) && mayCompose, action: sendDraft)
                        .keyboardShortcut(.return, modifiers: .command)
                }.padding(.horizontal, 10).padding(.vertical, 8)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .modifier(DropFiles(enabled: mayAddFiles))
        .modifier(SaveDownloads(active: enlarged == nil))
        #if os(iOS)
        .onChange(of: overlayOpen, initial: true) { model.messageOverlayOpen = overlayOpen }
        .onDisappear { model.messageOverlayOpen = false }
        #endif
        #if os(iOS)
        .fullScreenCover(item: $enlarged) { ImageViewer(file: $0) }
        #else
        .sheet(item: $enlarged) { ImageViewer(file: $0) }
        #endif
        .onChange(of: state.channel?.id, initial: true) {
            draft = state.channel.map { model.client.draft(channelId: $0.id) } ?? ""
            editing = nil
            confirming = nil
            reacting = nil
            creatingPoll = false
            closing = nil
            openPollVotes.removeAll()
        }
        .onChange(of: closingStillOpen) { if !closingStillOpen { closing = nil } }
        .sheet(isPresented: $creatingPoll) { PollForm { sentCount += 1 } }
        .confirmationDialog(t("closePoll"), isPresented: Binding(get: { closing != nil }, set: { if !$0 { closing = nil } }),
                            titleVisibility: .visible, presenting: closing) { target in
            Button(t("closePoll"), role: .destructive) { model.client.closePoll(message: target) }
                .disabled(!actionsAllowed)
            Button(t("cancel"), role: .cancel) {}
        } message: { _ in
            Text(t("confirmClosePoll"))
        }
        .sheet(isPresented: Binding(get: { editing != nil }, set: { if !$0 { editing = nil } })) {
            editSheet
        }
        .confirmationDialog(t("deleteMessage"),
                            isPresented: Binding(get: { confirming != nil }, set: { if !$0 { confirming = nil } }),
                            titleVisibility: .visible, presenting: confirming) { target in
            Button(t("deleteMessage"), role: .destructive) { model.client.delete(message: target) }
                .disabled(!actionsAllowed)
            Button(t("cancel"), role: .cancel) {}
        } message: { target in
            Text(t(target.attachments.isEmpty ? "confirmMessageDelete" : "confirmMessageDeleteFiles"))
        }
    }

    private var closingStillOpen: Bool {
        guard let target = closing, state.channel?.archived == false, let messages = state.messages else {
            return closing == nil
        }
        return messages.contains { $0.id == target.id && $0.poll != nil && $0.poll?.closedAt == nil }
    }

    #if os(iOS)
    private var overlayOpen: Bool {
        editing != nil || confirming != nil || enlarged != nil || reacting != nil || creatingPoll || closing != nil || !openPollVotes.isEmpty
    }
    #endif

    private var editSheet: some View {
        NavigationStack {
            VStack(spacing: 14) {
                TextEditor(text: $editBody).frame(minHeight: 120, maxHeight: 200)
                    .padding(8).scrollContentBackground(.hidden)
                    .background(panel, in: .rect(cornerRadius: 9))
                    .overlay(RoundedRectangle(cornerRadius: 9).stroke(controlLine))
                if chatMessageLength(editBody) > 2000 {
                    Text(t("invalid_message")).foregroundStyle(danger)
                } else if let error = state.error {
                    Text(t(error)).foregroundStyle(danger)
                }
                Primary(title: t("save"), enabled: actionsAllowed && editing.map { canSaveEdit($0, editBody) } == true) {
                    guard let editing else { return }
                    model.client.edit(message: editing, body: editBody) { saved in
                        if appleBool(saved) { self.editing = nil }
                    }
                }
                Spacer()
            }.padding(16).background(appBackground)
                .navigationTitle(t("editMessage")).inlineAppleTitle()
                .toolbar { ToolbarItem(placement: .cancellationAction) {
                    Button(t("cancel")) { editing = nil }
                } }
        }.presentationDetents([.medium, .large])
    }

    private var searchTarget: Int64? {
        #if os(iOS)
        state.targetSequence?.int64Value
        #else
        state.targetSequence
        #endif
    }

    private func updateDraft(_ body: String) {
        draft = body
        if let channel = state.channel { model.client.saveDraft(channelId: channel.id, body: body) }
    }

    private func sendDraft() {
        guard mayCompose, canSend(draft, state.files), let channel = state.channel?.id else { return }
        let sent = draft
        model.client.send(body: sent) { success in
            let succeeded = appleBool(success)
            // Both clients answer on the main thread.
            MainActor.assumeIsolated {
                guard succeeded, model.state.channel?.id == channel else { return }
                if draft == sent { draft = "" }
                sentCount += 1
            }
        }
    }

    private var empty: some View {
        VStack(spacing: 8) {
            if state.channel != nil && state.messages != nil {
                Image(systemName: "number").yapperFont(.title2)
                    .foregroundStyle(muted).frame(width: 54, height: 54)
                    .background(selectedSurface, in: .rect(cornerRadius: 11))
                    .accessibilityHidden(true).padding(.bottom, 4)
            }
            Text(t(state.channel == nil ? "noChannels" : state.messages == nil ? "loadingHistory" : "emptyChat"))
                .yapperFont(.headline)
            if state.channel?.archived == false && state.messages != nil {
                Text(t("emptyChatDescription")).yapperFont(.caption).foregroundStyle(muted)
            }
        }.multilineTextAlignment(.center)
            .frame(maxWidth: .infinity, maxHeight: .infinity).padding(.horizontal, 20)
    }

    /// Starts each day with its date. Dates and times use the reader's time zone.
    @ViewBuilder private func messageRow(_ message: Message, after previous: Message?, channel: Channel) -> some View {
        let sent = serverDate(message.createdAt)
        let older = previous.flatMap { serverDate($0.createdAt) }
        let sameDay = sent.flatMap { time in older.map { Calendar.current.isDate($0, inSameDayAs: time) } } ?? false
        let gap = sent.flatMap { time in older.map { time.timeIntervalSince($0) } }
        let grouped = sameDay && previous?.authorId == message.authorId && (0...300).contains(gap ?? -1)
        if let sent, !sameDay {
            Text(sent.formatted(Date.FormatStyle(date: .complete, time: .omitted, locale: Locale(identifier: model.language))))
                .yapperFont(.caption).foregroundStyle(muted).frame(maxWidth: .infinity).padding(.vertical, 6)
                .accessibilityAddTraits(.isHeader)
        }
        messageContent(message, sent: sent, channel: channel, grouped: grouped)
    }

    private func messageContent(_ message: Message, sent: Date?, channel: Channel, grouped: Bool) -> some View {
        let participant = state.membership?.participant
        let own = participant?.id == message.authorId
        let mayDelete = own || ["owner", "moderator"].contains(participant?.role ?? "")
        let clock = sent?.formatted(.dateTime.hour().minute().locale(Locale(identifier: model.language)))
        let time = clock.map { Text(verbatim: "\(message.nickname) \($0)") }
        return HStack(alignment: .top, spacing: 10) {
            if grouped {
                // The gutter keeps the time, so a continued message needs no line of its own for it.
                // The day period after the space does not fit there.
                ZStack(alignment: .centerFirstTextBaseline) {
                    // Puts the time on the first line's baseline at every text size.
                    Text(verbatim: " ").yapperFont(.body).accessibilityHidden(true)
                    Text((clock ?? "").prefix { !$0.isWhitespace })
                        .yapperFont(.caption2).foregroundStyle(muted).lineLimit(1).minimumScaleFactor(0.6)
                        .accessibilityLabel(time ?? Text(message.nickname))
                }.frame(width: 34)
            } else {
                Text(String(message.nickname.prefix(1)).uppercased()).yapperFont(.subheadline.weight(.semibold))
                    .frame(width: 34, height: 34)
                    .background(neutral ? selectedSurface : avatarColor(message.authorId), in: .circle)
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: 2) {
                if !grouped {
                    HStack(alignment: .firstTextBaseline, spacing: 7) {
                        Text(message.nickname).yapperFont(.subheadline.weight(.bold)).lineLimit(1)
                        if let clock, let time {
                            Text(clock)
                                .yapperFont(.caption2).foregroundStyle(muted).lineLimit(1).fixedSize()
                                .accessibilityLabel(time)
                        }
                        if message.editedAt != nil { edited }
                    }
                }
                if !message.body.isEmpty {
                    Text(linkedText(message.body)).yapperFont(.body).textSelection(.enabled)
                        #if os(macOS)
                        .overlay { SecondaryClickArea().accessibilityHidden(true) }
                        #endif
                        .frame(maxWidth: 720, alignment: .leading)
                }
                if grouped && message.editedAt != nil { edited }
                if let poll = message.poll {
                    MessagePoll(message: message, poll: poll, archived: channel.archived) { presented in
                        if presented { openPollVotes.insert(message.id) } else { openPollVotes.remove(message.id) }
                    }
                }
                ForEach(message.attachments, id: \.id) { file in MessageFile(file: file) { enlarged = file } }
                MessageReactions(message: message, readOnly: channel.archived) { reacting = message.id }
            }.frame(maxWidth: .infinity, alignment: .leading)
            messageControls(message, channel: channel, own: own, mayDelete: mayDelete)
        }
        .contentShape(.rect)
        .contextMenu { messageActions(message, channel: channel, own: own, mayDelete: mayDelete) }
    }

    private var edited: some View {
        Text(t("messageEdited")).yapperFont(.caption2).foregroundStyle(muted)
    }

    /// A phone has room for one button, so its menu also holds the reactions.
    private func messageControls(_ message: Message, channel: Channel, own: Bool, mayDelete: Bool) -> some View {
        HStack(spacing: 0) {
            #if os(macOS)
            if mayReact(message, channel) {
                // In the dark appearance the system fills "face.smiling" and draws this one as an outline.
                SymbolButton(symbol: "face.smiling.inverse", title: t(channel.archived ? "whoReacted" : "addReaction"),
                             enabled: channel.archived || state.connectionProblem == nil) { reacting = message.id }
            }
            #endif
            if mayDelete || !message.body.isEmpty || mayReact(message, channel) {
                Menu {
                    messageActions(message, channel: channel, own: own, mayDelete: mayDelete)
                } label: {
                    Image(systemName: "ellipsis").foregroundStyle(muted)
                        #if os(iOS)
                        .frame(width: 44, height: 44).contentShape(.rect)
                        #else
                        .frame(width: 28, height: 28)
                        #endif
                }
                .accessibilityLabel(t("actions"))
                #if os(macOS)
                .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
                // This style colors its label with the tint and ignores the label's own color.
                .tint(muted)
                #endif
            }
        }
        .popover(isPresented: Binding(get: { reacting == message.id }, set: { if !$0 { reacting = nil } })) {
            ReactionPanel(message: message, readOnly: channel.archived)
        }
        // The buttons keep their full size for a finger without making a one-line message taller.
        #if os(iOS)
        .padding(.vertical, -11).padding(.trailing, -14)
        #else
        .padding(.vertical, -4)
        .modifier(QuietControls(active: reacting == message.id))
        #endif
    }

    private func mayReact(_ message: Message, _ channel: Channel) -> Bool {
        !channel.archived || !message.reactions.isEmpty
    }

    @ViewBuilder private func messageActions(_ message: Message, channel: Channel, own: Bool, mayDelete: Bool) -> some View {
        if mayReact(message, channel) {
            Button(t(channel.archived ? "whoReacted" : "addReaction"), systemImage: channel.archived ? "person.2" : "face.smiling") {
                reacting = message.id
            }.disabled(!channel.archived && state.connectionProblem != nil)
        }
        if !message.body.isEmpty {
            Button(t("copy"), systemImage: "doc.on.doc") {
                #if os(macOS)
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(message.body, forType: .string)
                #else
                UIPasteboard.general.string = message.body
                #endif
            }
        }
        if own && !channel.archived, let poll = message.poll, poll.closedAt == nil {
            Button(t("closePoll"), systemImage: "checkmark.circle") { closing = message }.disabled(!actionsAllowed)
        }
        if own && !channel.archived && message.poll == nil {
            Button(t("editMessage"), systemImage: "pencil") {
                model.client.dismissError()
                editBody = message.body
                editing = message
            }.disabled(!actionsAllowed)
        }
        if mayDelete {
            Button(t("deleteMessage"), systemImage: "trash", role: .destructive) { confirming = message }.disabled(!actionsAllowed)
        }
    }
}

#if os(macOS)
/// Keeps a secondary click away from selectable text, which would open the system's text menu
/// in place of the message's own. Every other event goes through to the text.
private struct SecondaryClickArea: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { ClickView() }
    func updateNSView(_ view: NSView, context: Context) {}

    private final class ClickView: NSView {
        override func hitTest(_ point: NSPoint) -> NSView? {
            guard let event = NSApp.currentEvent else { return nil }
            let secondary = event.type == .rightMouseDown
                || (event.type == .leftMouseDown && event.modifierFlags.contains(.control))
            return secondary ? super.hitTest(point) : nil
        }
    }
}

/// Dims the buttons beside a message until the pointer reaches them. They stay visible for the keyboard.
private struct QuietControls: ViewModifier {
    @State private var hovered = false
    let active: Bool

    func body(content: Content) -> some View {
        content.opacity(hovered || active ? 1 : 0.45)
            .onHover { hovered = $0 }
            .animation(.easeOut(duration: 0.1), value: hovered)
    }
}
#endif

/// The messages of one channel. Its identity is the channel, so every visit starts at the newest message.
private struct Timeline<Row: View>: View {
    @AppStorage("denseChat") private var dense = false
    let messages: [Message]
    let hasOlder: Bool
    let loadingOlder: Bool
    let olderTitle: String
    let sentCount: Int
    let loadOlder: () -> Void
    var target: Int64? = nil
    var navigation: Int64 = 0
    var hasNewer = false
    var missingTitle = ""
    var loadingNewer = false
    var loadNewer: () -> Void = {}
    /// Draws a message, given the one before it.
    @ViewBuilder let row: (Message, Message?) -> Row
    @State private var isAtBottom = true
    /// False until the list has reached its starting place. The places passed on the way must not load pages.
    @State private var settled = false
    @State private var highlighted: Int64?
    @State private var keyboardScroll: Task<Void, Never>?
    @AccessibilityFocusState private var focusedSequence: Int64?

    private struct Edges: Equatable {
        let top: Bool
        let bottom: Bool
    }

    private var missing: Bool { target != nil && !messages.contains { $0.sequence == target } }
    private var noticeBefore: String? { messages.first { $0.sequence > (target ?? 0) }?.id }
    private var followLatest: Bool { target == nil && !hasNewer }

    var body: some View {
        GeometryReader { viewport in
            ScrollViewReader { reader in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: dense ? 2 : 9) {
                        if hasOlder {
                            Button(olderTitle, action: loadOlder).frame(maxWidth: .infinity, minHeight: 44)
                                .disabled(loadingOlder)
                        }
                        ForEach(Array(messages.enumerated()), id: \.element.id) { index, message in
                            if missing && noticeBefore == message.id { missingNotice }
                            VStack(alignment: .leading, spacing: 9) { row(message, index > 0 ? messages[index - 1] : nil) }
                                .id(message.id)
                                .background(message.sequence == highlighted ? selectedSurface : .clear)
                                .accessibilityElement(children: .contain)
                                .accessibilityFocused($focusedSequence, equals: message.sequence)
                        }
                        if missing && noticeBefore == nil { missingNotice }
                        Color.clear.frame(height: 11).id("latest")
                            .onAppear { isAtBottom = true }
                            .onDisappear { isAtBottom = false }
                    }.padding(.horizontal, 14).padding(.top, 10)
                        .frame(maxWidth: .infinity, minHeight: viewport.size.height, alignment: .bottomLeading)
                        // Reading to an edge continues on its own. The buttons stay for short histories and retries.
                        // The list draws rows ahead of time, so only the position tells what is on screen.
                        .onGeometryChange(for: Edges.self) { content in
                            let frame = content.frame(in: .scrollView)
                            return Edges(top: frame.minY > -44, bottom: frame.maxY < (content.bounds(of: .scrollView)?.height ?? 0) + 12)
                        } action: { edges in
                            guard settled else { return }
                            if edges.top && !edges.bottom && hasOlder && !loadingOlder { loadOlder() }
                            if edges.bottom && hasNewer && !loadingNewer { loadNewer() }
                        }
                }
                // At the bottom, the newest message stays visible when the keyboard or the channel list takes space.
                .defaultScrollAnchor(target == nil ? .bottom : .center)
                .scrollDismissesKeyboard(.interactively)
                .onChange(of: messages.first?.id) { previous, _ in
                    // Older messages arrive above, so keep the message that was the first one in place.
                    if let previous, messages.contains(where: { $0.id == previous }) { reader.scrollTo(previous, anchor: .top) }
                }
                .onChange(of: messages.last?.id, initial: true) { previous, latest in
                    if followLatest && (previous == latest || isAtBottom) { reader.scrollTo("latest", anchor: .bottom) }
                }
                // The first reaction or vote adds a line to the newest message.
                .onChange(of: messages.last?.revision) {
                    if followLatest && isAtBottom { reader.scrollTo("latest", anchor: .bottom) }
                }
                .onChange(of: sentCount) { if followLatest { reader.scrollTo("latest", anchor: .bottom) } }
                .onDisappear { keyboardScroll?.cancel() }
                .task(id: navigation) {
                    keyboardScroll?.cancel()
                    guard let target else {
                        highlighted = nil
                        if navigation > 0 {
                            isAtBottom = true
                            reader.scrollTo("latest", anchor: .bottom)
                        }
                        try? await Task.sleep(for: .milliseconds(200))
                        if !Task.isCancelled { settled = true }
                        return
                    }
                    settled = false
                    highlighted = target
                    let identifier = messages.first { $0.sequence == target }?.id ?? "missing-target"
                    reader.scrollTo(identifier, anchor: .center)
                    // The first scroll uses estimated heights, so it is repeated when the rows are known.
                    try? await Task.sleep(for: .milliseconds(200))
                    guard !Task.isCancelled else { return }
                    reader.scrollTo(identifier, anchor: .center)
                    settled = true
                    focusedSequence = target
                    try? await Task.sleep(for: .milliseconds(1600))
                    guard !Task.isCancelled else { return }
                    highlighted = nil
                }
                .onChange(of: viewport.size.height) {
                    // The default anchor stops following the end after the first scroll to it.
                    guard followLatest && isAtBottom else { return }
                    reader.scrollTo("latest", anchor: .bottom)
                    // A scroll during the keyboard animation ends in the wrong place, so it is repeated after it.
                    keyboardScroll?.cancel()
                    keyboardScroll = Task {
                        try? await Task.sleep(for: .milliseconds(400))
                        guard !Task.isCancelled && followLatest && isAtBottom else { return }
                        reader.scrollTo("latest", anchor: .bottom)
                    }
                }
            }
        }
    }

    private var missingNotice: some View {
        Text(missingTitle).foregroundStyle(muted).padding(.vertical, 12)
            .frame(maxWidth: .infinity, alignment: .leading).id("missing-target")
            .accessibilityFocused($focusedSequence, equals: target)
    }
}
