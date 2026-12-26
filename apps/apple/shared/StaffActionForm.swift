import SwiftUI
#if os(iOS)
import YapperShared
#endif

/// Asks for the values of one staff action, or for a confirmation when it needs none.
struct StaffActionForm: View {
    @EnvironmentObject var model: CommunityModel
    let action: StaffAction
    let onFinish: (StaffResult) -> Void
    let onCancel: () -> Void
    @State private var inputs: [String]
    @State private var error: String?

    init(action: StaffAction, onFinish: @escaping (StaffResult) -> Void, onCancel: @escaping () -> Void) {
        self.action = action
        self.onFinish = onFinish
        self.onCancel = onCancel
        _inputs = State(initialValue: action.option.fields.map(\.value))
    }

    private var option: StaffOption { action.option }
    private func t(_ key: String) -> String { model.text(key) }
    private var asksForValues: Bool { option.fields.contains { $0.kind != "hidden" } }

    var body: some View {
        SettingsForm(title: option.label, cancel: t("cancel"),
                     confirm: option.key == "moveCategory" ? nil : asksForValues ? t("save") : option.label,
                     destructive: option.isDestructive, busy: model.state.busy,
                     onCancel: onCancel, onConfirm: { submit(inputs) }) {
            Section {
                if option.key == "moveCategory" {
                    destination(t("uncategorized"), id: "")
                    ForEach(model.state.membership?.categories ?? [], id: \.id) { destination($0.name, id: $0.id) }
                }
                ForEach(option.fields.indices, id: \.self) { index in
                    let field = option.fields[index]
                    if field.kind != "hidden" {
                        SettingsField(label: t(field.label), value: $inputs[index], protected: field.kind == "password",
                                      keyboard: field.kind == "number" ? .numberPad : field.kind == "decimal" ? .decimalPad : .default)
                    }
                }
                if let name = action.name, !option.fields.contains(where: { $0.value == name }) { Text(name).bold() }
                if let notice { Text(t(notice)).foregroundStyle(muted) }
                if let error { Text(t(error)).foregroundStyle(danger) }
            }
        }
    }

    private var notice: String? {
        switch option.key {
        case "open": "openAdmission"
        case "close": "invitationOnly"
        case "deleteChannel": "deleteChannelWarning"
        case "archiveChannel": "archiveChannelWarning"
        case "mod:mute", "mod:unmute": "forcedMuteScope"
        case "resetPassword": "passwordResetNotice"
        default: nil
        }
    }

    private func destination(_ name: String, id: String) -> some View {
        SettingsLinkRow(title: name) { submit([id]) }.disabled(model.state.busy)
    }

    private func submit(_ values: [String]) {
        error = nil
        model.client.applyStaff(option: option, values: values) { result in
            // The form stays open with the entered values, so the user can correct them.
            if let problem = result.error, problem != "voiceTargetGone" { error = problem } else { onFinish(result) }
        }
    }
}
