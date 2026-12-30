import Foundation

struct Voter: Decodable { let id, nickname: String }

/// One answer of a poll, with everyone who chose it, in the order of their choice.
struct PollOption: Decodable {
    let text: String
    let voters: [Voter]

    func includes(participantId: String) -> Bool { voters.contains { $0.id == participantId } }

    func who(limit: Int32) -> String { listNames(voters.map(\.nickname), limit: Int(limit)) }
}

/// The answers to the question in the text of a message.
struct Poll: Decodable {
    let closedAt: String?
    let options: [PollOption]

    var votes: Int { options.reduce(0) { $0 + $1.voters.count } }
    var people: Int { Set(options.flatMap(\.voters).map(\.id)).count }
}

let minPollOptions = 2
let maxPollOptions = 10
let maxPollQuestion = 200
let maxPollOption = 80
/// An option stays short; the list of votes names everyone.
let shownVoters: Int32 = 3

/// The options as they are sent. Fields left empty do not count.
func filledOptions(_ options: [String]) -> [String] {
    options.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
}

/// Returns the key of the text that says why the poll cannot be sent, or nil when it can.
func pollProblem(_ question: String, _ options: [String]) -> String? {
    let filled = filledOptions(options)
    if Set(filled.map { $0.lowercased() }).count < filled.count { return "pollDuplicate" }
    let valid = isLine(question, maxPollQuestion) && (minPollOptions...maxPollOptions).contains(filled.count)
        && filled.allSatisfy { isLine($0, maxPollOption) }
    return valid ? nil : "invalid_message"
}

private func isLine(_ text: String, _ limit: Int) -> Bool {
    (1...limit).contains(chatMessageLength(text)) && !text.trimmingCharacters(in: .whitespacesAndNewlines).unicodeScalars.contains {
        $0.value < 32 || (127...159).contains($0.value)
    }
}
