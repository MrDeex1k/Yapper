import SwiftUI
#if os(iOS)
import YapperShared
#endif

extension View {
    func accountDialogs(passwordForm: Binding<Bool>, signOutEverywhere: Binding<Bool>) -> some View {
        modifier(AccountDialogs(passwordForm: passwordForm, signOutEverywhere: signOutEverywhere))
    }
}

private struct AccountDialogs: ViewModifier {
    @EnvironmentObject var model: CommunityModel
    @Binding var passwordForm: Bool
    @Binding var signOutEverywhere: Bool

    func body(content: Content) -> some View {
        content
            .sheet(isPresented: $passwordForm) {
                PasswordForm().environmentObject(model)
            }
            .alert(model.text("signOutEverywhere"), isPresented: $signOutEverywhere) {
                Button(model.text("signOutEverywhere"), role: .destructive) {
                    model.leaveVoice()
                    model.client.signOutEverywhere()
                }
                Button(model.text("cancel"), role: .cancel) { }
            } message: { Text(model.text("signOutEverywhereNotice")) }
    }
}

private struct PasswordForm: View {
    @EnvironmentObject var model: CommunityModel
    @Environment(\.dismiss) private var dismiss
    @State private var current = ""
    @State private var replacement = ""
    @State private var repeated = ""
    @State private var error: String?
    @State private var saved = false

    private func t(_ key: String) -> String { model.text(key) }

    var body: some View {
        SettingsForm(title: t("changePassword"), cancel: t(saved ? "close" : "cancel"),
                     confirm: saved ? nil : t("changePassword"), enabled: ready, busy: model.state.busy,
                     onCancel: { dismiss() }, onConfirm: submit) {
            if saved {
                Text(t("passwordChanged"))
            } else {
                Section {
                    SettingsField(label: t("currentPassword"), value: $current, protected: true)
                    SettingsField(label: t("newPassword"), value: $replacement, protected: true)
                    SettingsField(label: t("repeatPassword"), value: $repeated, protected: true)
                    if let error { Text(t(error)).foregroundStyle(danger) }
                } footer: {
                    Text(t("changePasswordNotice")).foregroundStyle(muted)
                }
            }
        }
    }

    private var ready: Bool { ![current, replacement, repeated].contains("") }

    private func submit() {
        error = nil
        model.client.changePassword(current: current, replacement: replacement, repeated: repeated) { problem in
            error = problem
            saved = problem == nil
            if saved { (current, replacement, repeated) = ("", "", "") }
        }
    }
}
