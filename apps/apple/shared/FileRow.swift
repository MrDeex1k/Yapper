import SwiftUI

/// The name of a file with its state below and its actions at the end.
struct FileRow<Status: View, Actions: View>: View {
    let name: String
    @ViewBuilder let status: Status
    @ViewBuilder let actions: Actions

    var body: some View {
        HStack(spacing: 0) {
            Image(systemName: "doc").yapperFont(.body).foregroundStyle(muted).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(name).yapperFont(.footnote).lineLimit(1).truncationMode(.middle)
                status
            }
            .frame(maxWidth: .infinity, alignment: .leading).padding(.leading, 10)
            actions
        }
        .padding(.leading, 12).padding(.trailing, 4).padding(.vertical, 4).frame(minHeight: 52)
    }
}

extension View {
    func fileFrame() -> some View {
        background(panel, in: .rect(cornerRadius: 8))
            .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(divider) }
    }
}

struct FileSizeLabel: View {
    @EnvironmentObject private var model: CommunityModel
    let bytes: Int64

    var body: some View { Text(fileSize(bytes, model.language)).yapperFont(.caption).foregroundStyle(muted).lineLimit(1) }
}

struct FileProgress: View {
    let label: String
    let value: Double

    var body: some View {
        ProgressView(value: min(1, max(0, value))).progressViewStyle(.linear).tint(accent)
            .padding(.vertical, 5).accessibilityLabel(label)
    }
}
