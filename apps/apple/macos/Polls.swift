import Foundation

struct Voter: Decodable { let id, nickname: String }

/// One answer of a poll, with everyone who chose it, in the order of their choice.
struct PollOption: Decodable {
    let text: String
    let voters: [Voter]

    func includes(participantId: String) -> Bool { voters.contains { $0.id == participantId } }

    func who(limit: Int32) -> String {
        let count = Int(limit)
        let shown = voters.prefix(count).map(\.nickname)
        let rest = voters.count - shown.count
        return (shown + (rest > 0 ? ["+\(rest)"] : [])).joined(separator: ", ")
    }
}

/// The answers to the question in the text of a message.
struct Poll: Decodable {
    let closedAt: String?
    let options: [PollOption]

    var votes: Int { options.reduce(0) { $0 + $1.voters.count } }
    var people: Int {
        var ids = Set<String>()
        for option in options {
            for voter in option.voters { ids.insert(voter.id) }
        }
        return ids.count
    }
}

let minPollOptions = 2
let maxPollOptions = 10
let maxPollQuestion = 200
let maxPollOption = 80
/// An option stays short; the list of votes names everyone.
let shownVoters: Int32 = 3

/// A poll on its way to the server. Sending the same form again repeats the request, so the server stores it once.
struct PollRequest {
    let form, channelId, question: String
    let options: [String]
    let id = UUID().uuidString.lowercased()

    func repeats(_ other: PollRequest) -> Bool {
        form == other.form && channelId == other.channelId && question == other.question && options == other.options
    }
}

/// Pasted tabs and line breaks become spaces, because the server accepts only plain lines.
func plainLine(_ text: String) -> String {
    String(String.UnicodeScalarView(text.replacing("\r\n", with: " ").unicodeScalars.map {
        switch $0.properties.generalCategory {
        case .control, .lineSeparator, .paragraphSeparator: " "
        default: $0
        }
    }))
        .trimmingCharacters(in: .whitespacesAndNewlines)
}

/// The options as they are sent. Fields left empty do not count.
func filledOptions(_ options: [String]) -> [String] {
    options.map(plainLine).filter { !$0.isEmpty }
}

/// Returns the key of the text that says why the poll cannot be sent, or nil when it can.
func pollProblem(_ question: String, _ options: [String]) -> String? {
    let filled = filledOptions(options)
    if Set(filled.map { $0.lowercased() }).count < filled.count { return "pollDuplicate" }
    let valid = fits(plainLine(question), maxPollQuestion) && (minPollOptions...maxPollOptions).contains(filled.count)
        && filled.allSatisfy { fits($0, maxPollOption) }
    return valid ? nil : "invalid_message"
}

/// Returns the normalized length that the server checks for a poll question or option.
func pollLineLength(_ text: String) -> Int32 { Int32(chatMessageLength(plainLine(text))) }

private func fits(_ text: String, _ limit: Int) -> Bool { (1...limit).contains(Int(chatMessageLength(text))) }
