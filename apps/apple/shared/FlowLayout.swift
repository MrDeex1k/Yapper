import SwiftUI

/// Places views next to each other and starts a new line when the width runs out.
struct FlowLayout: Layout {
    var spacing: CGFloat = 6
    var lineSpacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        arrange(subviews, width: proposal.width ?? .infinity).size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (subview, origin) in zip(subviews, arrange(subviews, width: bounds.width).origins) {
            subview.place(at: CGPoint(x: bounds.minX + origin.x, y: bounds.minY + origin.y), proposal: .unspecified)
        }
    }

    private func arrange(_ subviews: Subviews, width: CGFloat) -> (origins: [CGPoint], size: CGSize) {
        var origins: [CGPoint] = []
        var size = CGSize.zero
        var next = CGPoint.zero
        for subview in subviews {
            let item = subview.sizeThatFits(.unspecified)
            // The layout is as wide as its longest line, so rounding must not push the last view to a new line.
            if next.x > 0, next.x + item.width > width + 0.5 { next = CGPoint(x: 0, y: size.height + lineSpacing) }
            origins.append(next)
            size = CGSize(width: max(size.width, next.x + item.width), height: max(size.height, next.y + item.height))
            next.x += item.width + spacing
        }
        return (origins, size)
    }
}
