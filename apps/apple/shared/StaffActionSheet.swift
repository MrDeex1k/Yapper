import SwiftUI
#if os(iOS)
import YapperShared
#endif

extension View {
    /// Shows the form of the pending action, and then the new invitation code if the action made one.
    func staffActionSheet(_ pending: Binding<StaffAction?>, onResult: @escaping (StaffResult) -> Void) -> some View {
        modifier(StaffActionSheet(pending: pending, onResult: onResult))
    }
}

private struct StaffActionSheet: ViewModifier {
    @EnvironmentObject var model: CommunityModel
    @Binding var pending: StaffAction?
    let onResult: (StaffResult) -> Void
    @State private var invitation: String?
    @State private var invitationAfterDismissal: String?

    func body(content: Content) -> some View {
        content
            .sheet(item: $pending, onDismiss: showInvitation) { action in
                StaffActionForm(action: action, onFinish: { result in
                    invitationAfterDismissal = result.value
                    pending = nil
                    onResult(result)
                }, onCancel: { pending = nil })
                // Without this, an action chosen while the sheet closes gets the entered values of the previous one.
                .id(action.id)
            }
            .alert(model.text("invitationCode"), isPresented: Binding(get: { invitation != nil }, set: { if !$0 { invitation = nil } })) {
                Button(model.text("copy"), action: copyInvitation)
                Button(model.text("close"), role: .cancel) { invitation = nil }
            } message: { Text(invitation ?? "") }
    }

    private func showInvitation() {
        invitation = invitationAfterDismissal
        invitationAfterDismissal = nil
    }

    private func copyInvitation() {
        guard let invitation else { return }
        #if os(macOS)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(invitation, forType: .string)
        #else
        UIPasteboard.general.string = invitation
        #endif
        self.invitation = nil
    }
}
