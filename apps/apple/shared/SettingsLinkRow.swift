import SwiftUI

/// A full-width row that opens something. It keeps the text colour, so a list of them stays quiet.
struct SettingsLinkRow: View {
    let title: String
    var destructive = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack {
                Text(title).foregroundStyle(destructive ? danger : foreground)
                Spacer()
                Image(systemName: "chevron.right").yapperFont(.caption).foregroundStyle(muted).accessibilityHidden(true)
            }.contentShape(Rectangle())
        }.buttonStyle(.plain)
    }
}
