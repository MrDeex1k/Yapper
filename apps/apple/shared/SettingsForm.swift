import SwiftUI

/// A sheet with a few fields and one main action, in the style of the system on each platform.
struct SettingsForm<Content: View>: View {
    let title: String
    let cancel: String
    /// Without a main action the sheet only closes.
    var confirm: String?
    var destructive = false
    var enabled = true
    var busy = false
    let onCancel: () -> Void
    var onConfirm: () -> Void = {}
    @ViewBuilder let content: Content

    var body: some View {
        #if os(macOS)
        VStack(alignment: .leading, spacing: 0) {
            Text(title).yapperFont(.headline).padding([.horizontal, .top], 20).accessibilityAddTraits(.isHeader)
            Form { content }
                .formStyle(.grouped)
                .scrollContentBackground(.hidden)
                .onSubmit(submit)
                .frame(maxHeight: 440)
            HStack {
                Spacer()
                Button(cancel, role: .cancel, action: onCancel).keyboardShortcut(.cancelAction).disabled(busy)
                if let confirm {
                    Button(confirm, action: onConfirm)
                        .buttonStyle(ConfirmButtonStyle(fill: destructive ? danger : foreground))
                        .keyboardShortcut(.defaultAction)
                        .disabled(!enabled || busy)
                }
            }.padding(.top, 8).padding([.horizontal, .bottom], 20)
        }
        .yapperFont(.body)
        .tint(foreground)
        .frame(width: 440)
        .fixedSize(horizontal: false, vertical: true)
        .background(panel)
        .interactiveDismissDisabled(busy)
        #else
        NavigationStack {
            Form { content.listRowBackground(selectedSurface) }
                .scrollContentBackground(.hidden)
                .background(panel)
                .onSubmit(submit)
                .navigationTitle(title).inlineAppleTitle()
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button(cancel, action: onCancel).disabled(busy) }
                    if let confirm {
                        ToolbarItem(placement: .confirmationAction) {
                            Button(confirm, role: destructive ? .destructive : nil, action: onConfirm).disabled(!enabled || busy)
                        }
                    }
                }
        }
        .tint(foreground)
        .presentationDetents([.medium, .large])
        .interactiveDismissDisabled(busy)
        #endif
    }

    private func submit() {
        if confirm != nil && enabled && !busy { onConfirm() }
    }
}

/// A labelled field for a settings form.
struct SettingsField: View {
    let label: String
    @Binding var value: String
    var protected = false
    var keyboard: EntryKeyboard = .default

    var body: some View {
        #if os(macOS)
        // LabeledContent aligns text baselines, which leaves the taller field off the middle of its row.
        HStack {
            Text(label).accessibilityHidden(true)
            Spacer()
            Group {
                if protected { SecureField(label, text: $value).textContentType(.password) }
                else { TextField(label, text: $value).autocorrectionDisabled() }
            }
            .textFieldStyle(.plain).labelsHidden().multilineTextAlignment(.leading)
            .padding(.horizontal, 8).padding(.vertical, 5)
            .frame(width: 210)
            .background(navigation, in: .rect(cornerRadius: 6))
            .overlay { RoundedRectangle(cornerRadius: 6).strokeBorder(divider) }
        }
        #else
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(.caption).foregroundStyle(muted).accessibilityHidden(true)
            if protected { SecureField(label, text: $value, prompt: Text(verbatim: "")).textContentType(.password) }
            else { TextField(label, text: $value, prompt: Text(verbatim: "")).keyboardType(keyboard) }
        }
        .textInputAutocapitalization(.never)
        .autocorrectionDisabled()
        #endif
    }
}

#if os(macOS)
/// The main button of a sheet. Unlike the system's prominent button, it keeps its colors in an inactive window.
private struct ConfirmButtonStyle: ButtonStyle {
    let fill: Color
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .foregroundStyle(isEnabled ? navigation : muted)
            .padding(.horizontal, 12).padding(.vertical, 4)
            .background(isEnabled ? fill : selectedSurface, in: .rect(cornerRadius: 6))
            .opacity(configuration.isPressed ? 0.8 : 1)
    }
}
#endif
