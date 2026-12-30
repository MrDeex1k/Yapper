import Foundation

struct Reactor: Decodable { let id, nickname: String }

/// One emoji under a message, with everyone who chose it.
struct Reaction: Decodable {
    let emoji: String
    let participants: [Reactor]

    func includes(participantId: String) -> Bool { participants.contains { $0.id == participantId } }

    func who(limit: Int32) -> String { listNames(participants.map(\.nickname), limit: Int(limit)) }
}

func listNames(_ names: [String], limit: Int) -> String {
    (names.prefix(limit) + (names.count > limit ? ["+\(names.count - limit)"] : [])).joined(separator: ", ")
}

struct ReactionChoice: Decodable { let emoji, en, pl: String }

/// The only emoji that the server accepts, in the order in which they are offered.
/// The build copies the list that every client uses into the app.
let reactionChoices: [ReactionChoice] = {
    guard let url = Bundle.main.url(forResource: "reactions", withExtension: "json"),
          let choices = try? JSONDecoder().decode([ReactionChoice].self, from: Data(contentsOf: url)) else { return [] }
    return choices
}()

/// The first choices are offered without opening the rest.
let quickReactions = 6

/// What a screen reader says for the emoji.
func reactionName(_ emoji: String, _ language: String) -> String {
    guard let choice = reactionChoices.first(where: { $0.emoji == emoji }) else { return emoji }
    return language == "pl" ? choice.pl : choice.en
}
