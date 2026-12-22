import SwiftUI

/// Turns web addresses in a message into links. All other text stays exactly as the author wrote it.
func linkedText(_ body: String) -> AttributedString {
    guard body.contains("://") else { return AttributedString(body) }
    var result = AttributedString()
    var position = body.startIndex
    for match in body.matches(of: /https?:\/\/[^\s<>"]+/.ignoresCase()) {
        let address = webAddress(match.output)
        guard let url = URL(string: String(address)), url.host()?.isEmpty == false else { continue }
        result += AttributedString(body[position..<address.startIndex])
        var link = AttributedString(address)
        link.link = url
        link.underlineStyle = .single
        result += link
        position = address.endIndex
    }
    return result + AttributedString(body[position...])
}

/// Leaves out the punctuation of the sentence around an address, but keeps parentheses that belong to it.
private func webAddress(_ match: Substring) -> Substring {
    var address = match
    while let last = address.last {
        let unbalanced = last == ")" && address.count { $0 == ")" } > address.count { $0 == "(" }
        guard unbalanced || ".,;:!?'”’»…]}*".contains(last) else { break }
        address.removeLast()
    }
    return address
}
