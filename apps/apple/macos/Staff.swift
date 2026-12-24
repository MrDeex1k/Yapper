import Foundation

struct StaffField {
    let label: String
    var value = ""
    var kind = "text"
}
struct StaffOption {
    let label, key: String
    var subject = ""
    var fields: [StaffField] = []
}
struct StaffItem { let title, detail: String; let actions: [StaffOption] }
struct StaffPage { let items: [StaffItem]; var error: String? }
struct StaffResult { var value: String?; var error: String? }

func staffSectionsForRole(_ role: String) -> [String] {
    switch role {
    case "owner": return ["admissionSettings", "fileStorage", "manageChannels", "membersAndRoles", "participants", "moderationLog"]
    case "moderator": return ["manageChannels", "participants", "moderationLog"]
    default: return []
    }
}

private let gigabyte = Double(1024 * 1024 * 1024)

private func gigabytes(_ bytes: Int64, _ language: String) -> String {
    let value = Double(bytes) / gigabyte
    let text = value == value.rounded() ? String(Int64(value)) : String(value)
    return language == "pl" ? text.replacing(".", with: ",") : text
}

/// Bytes for a number of GB as people write it in either language.
func storageLimit(_ gigabytes: String) -> Int64? {
    guard let value = Double(gigabytes.replacing(",", with: ".")), (0...1024 * 1024).contains(value) else { return nil }
    return Int64((value * gigabyte).rounded())
}

extension CommunityClient {
    func channelStaffActions(channel: Channel, locale: String) -> [StaffOption] {
        guard let member = state.membership, ["owner", "moderator"].contains(member.participant.role) else { return [] }
        func option(_ label: String, _ key: String, _ fields: [StaffField] = []) -> StaffOption {
            StaffOption(label: appleText(locale, label), key: key, subject: channel.id, fields: fields)
        }
        let siblings = member.channels.filter { $0.kind == channel.kind && $0.categoryId == channel.categoryId }
        guard let index = siblings.firstIndex(where: { $0.id == channel.id }) else { return [] }
        var items = [option("rename", "saveChannel", [StaffField(label: "channelName", value: channel.name)]),
                     option("moveCategory", "moveCategory")]
        if index > 0 { items.append(option("moveUp", "channelUp")) }
        if index + 1 < siblings.count { items.append(option("moveDown", "channelDown")) }
        if !channel.archived { items.append(option("archiveChannel", "archiveChannel")) }
        if member.participant.role == "owner" { items.append(option("deleteChannel", "deleteChannel")) }
        return items
    }

    func voiceStaffActions(identity: String, channel: String, locale: String, completion: @escaping (StaffPage) -> Void) {
        let id = String(identity.split(separator: ":").first ?? "")
        guard let actor = state.membership?.participant, ["owner", "moderator"].contains(actor.role), id != actor.id else {
            completion(StaffPage(items: [])); return
        }
        action { [self] in
            struct Person: Decodable { let nickname, role: String; let banned, micMuted: Bool }
            struct Page: Decodable { let members: [Person] }
            do {
                let data = try await request("/api/v1/participants?target=" + pathSegment(id))
                guard let person = try JSONDecoder().decode(Page.self, from: data).members.first,
                      !person.banned, person.role != "owner", actor.role == "owner" || person.role == "participant" else {
                    completion(StaffPage(items: [])); return
                }
                let mute = StaffOption(label: appleText(locale, person.micMuted ? "unmuteMember" : "muteMember"),
                                       key: person.micMuted ? "mod:unmute" : "mod:mute", subject: id)
                let remove = StaffOption(label: appleText(locale, "removeFromVoice"), key: "removeFromVoice", subject: id,
                    fields: [StaffField(label: "", value: channel, kind: "hidden"), StaffField(label: "", value: identity, kind: "hidden")])
                completion(StaffPage(items: [StaffItem(title: person.nickname, detail: "", actions: [mute, remove])]))
            } catch { completion(StaffPage(items: [], error: (error as? ServiceError)?.code ?? "network_error")) }
        }
    }

    func staffPage(section: String, cursor: String, locale: String, completion: @escaping (StaffPage) -> Void) {
        filteredStaffPage(section: section, cursor: cursor, search: "", role: "", locale: locale, completion: completion)
    }

    func filteredStaffPage(section: String, cursor: String, search: String, role: String, locale: String, completion: @escaping (StaffPage) -> Void) {
        guard let member = state.membership, staffSectionsForRole(member.participant.role).contains(section) else {
            completion(StaffPage(items: [], error: "access_denied")); return
        }
        func t(_ key: String) -> String { appleText(locale, key) }
        func option(_ label: String, _ key: String, _ id: String = "", _ fields: [StaffField] = []) -> StaffOption {
            StaffOption(label: t(label), key: key, subject: id, fields: fields)
        }
        if section == "manageChannels" {
            var items = [StaffItem(title: t(section), detail: "", actions: [
                option("newCategory", "newCategory", "", [StaffField(label: "categoryName")]),
                option("newChannel", "newText", "", [StaffField(label: "channelName")]),
                option("newVoiceChannel", "newVoice", "", [StaffField(label: "channelName")])])]
            items += member.categories.map { group in
                StaffItem(title: group.name, detail: t("category"), actions: [
                    option("edit", "saveCategory", group.id, [StaffField(label: "categoryName", value: group.name)]),
                    option("moveUp", "categoryUp", group.id), option("moveDown", "categoryDown", group.id)])
            }
            items += member.channels.map { channel in
                let actions = channelStaffActions(channel: channel, locale: locale)
                let detail = [t(channel.kind == "text" ? "textChannels" : "voiceChannels"),
                              member.categories.first { $0.id == channel.categoryId }?.name, channel.archived ? t("archived") : nil]
                    .compactMap { $0 }.joined(separator: " · ")
                return StaffItem(title: channel.name, detail: detail, actions: actions)
            }
            completion(StaffPage(items: items))
            return
        }
        action { [self] in
            do {
                var items: [StaffItem] = []
                switch section {
                case "admissionSettings":
                    struct Invite: Decodable { let id, createdAt: String; let revoked: Bool }
                    struct Catalog: Decodable { let invitations: [Invite] }
                    let data = try await request("/api/v1/invitations")
                    let stateData = try await transport.exchange(state.origin, "/api/v1/state").0
                    let open = try JSONDecoder().decode(Installation.self, from: stateData).openAdmission
                    setAdmission(open)
                    items.append(StaffItem(title: t(open ? "openAdmission" : "invitationOnly"), detail: "", actions: [
                        option(open ? "closeAdmission" : "openAdmissionAction", open ? "close" : "open"),
                        option("inviteFriend", "invite", "", [StaffField(label: "invitationHours", value: "24", kind: "number"),
                                                             StaffField(label: "invitationUses", value: "1", kind: "number")]),
                        option("messageRetention", "retention", "", [StaffField(label: "retentionDays", kind: "number")]),
                        option("newModerator", "provisionModerator", "", [StaffField(label: "username"), StaffField(label: "password", kind: "password")])]))
                    items += try JSONDecoder().decode(Catalog.self, from: data).invitations.map {
                        StaffItem(title: t("invitation"), detail: $0.createdAt, actions: $0.revoked ? [] : [option("revoke", "revokeInvite", $0.id)])
                    }
                case "fileStorage":
                    struct Storage: Decodable { let limitBytes, usedBytes: Int64 }
                    let storage = try await JSONDecoder().decode(Storage.self, from: request("/api/v1/attachment-storage"))
                    items = [StaffItem(title: "\(t("fileStorageUsed")): \(fileSize(storage.usedBytes, locale)) / \(fileSize(storage.limitBytes, locale))",
                                       detail: t("fileStorageHint"), actions: [
                        option("edit", "fileStorage", "", [StaffField(label: "fileStorageLimit", value: gigabytes(storage.limitBytes, locale), kind: "decimal")])])]
                case "participants", "membersAndRoles":
                    struct Person: Decodable { let id, nickname, role: String; let banned, canBlockIp, ipBlocked, micMuted, registered: Bool }
                    struct Page: Decodable { let members: [Person]; let next: String? }
                    var query = URLComponents()
                    query.queryItems = [URLQueryItem(name: "after", value: cursor)]
                    if section == "membersAndRoles" {
                        query.queryItems?.append(contentsOf: [URLQueryItem(name: "view", value: "roles"),
                            URLQueryItem(name: "q", value: search), URLQueryItem(name: "role", value: role)])
                    }
                    let data = try await request("/api/v1/participants?" + (query.percentEncodedQuery ?? "").replacingOccurrences(of: "+", with: "%2B"))
                    let page = try JSONDecoder().decode(Page.self, from: data)
                    for person in page.members {
                        if section == "membersAndRoles" {
                            let mod = person.role == "moderator"
                            items.append(StaffItem(title: person.nickname, detail: t(person.role) + " · " + person.id,
                                actions: [option(mod ? "revokeModerator" : "grantModerator", mod ? "mod:revoke_moderator" : "mod:grant_moderator", person.id)]))
                            continue
                        }
                        var actions: [StaffOption] = []
                        let owner = member.participant.role == "owner"
                        if person.id != member.participant.id && person.role != "owner" && (owner || person.role == "participant") {
                            actions = [option("kick", "mod:kick", person.id),
                                       option(person.banned ? "unban" : "ban", person.banned ? "mod:unban" : "mod:ban", person.id),
                                       option(person.micMuted ? "unmuteMember" : "muteMember", person.micMuted ? "mod:unmute" : "mod:mute", person.id)]
                            if person.canBlockIp && !person.ipBlocked { actions.append(option("banIp", "mod:banIp", person.id)) }
                            if owner && person.registered {
                                actions.append(option("resetPassword", "resetPassword", person.id, [StaffField(label: "newPassword", kind: "password")]))
                            }
                        }
                        items.append(StaffItem(title: person.nickname, detail: t(person.role), actions: actions))
                    }
                    if let next = page.next, !next.isEmpty {
                        items.append(StaffItem(title: t(section), detail: "", actions: [option("more", "more", next)]))
                    }
                default:
                    struct Entry: Decodable {
                        let action, createdAt: String
                        let outcome: String?
                    }
                    struct Audit: Decodable { let events: [Entry] }
                    let data = try await request("/api/v1/moderation/audit")
                    items = try JSONDecoder().decode(Audit.self, from: data).events.map { event in
                        let outcome = event.outcome.map { " · " + t("outcome:" + $0) } ?? ""
                        return StaffItem(title: t("audit:" + event.action) + outcome, detail: event.createdAt, actions: [])
                    }
                }
                completion(StaffPage(items: items))
            } catch { completion(StaffPage(items: [], error: (error as? ServiceError)?.code ?? "network_error")) }
        }
    }

    func applyStaff(option: StaffOption, values: [String], completion: @escaping (StaffResult) -> Void) {
        guard state.connectionProblem == nil, state.membership?.participant.role != "participant" else {
            completion(StaffResult(error: "access_denied")); return
        }
        let id = pathSegment(option.subject)
        let value = values.first?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        var method = "POST"
        let path: String
        var body: [String: Any] = [:]
        switch option.key {
        case "open", "close": path = "admission"; body["openAdmission"] = option.key == "open"
        case "invite":
            guard let hours = Int(value), let uses = values.dropFirst().first.flatMap(Int.init) else { completion(StaffResult(error: "invalid_request")); return }
            path = "invitations"; body = ["expiresInHours": hours, "maxUses": uses]
        case "revokeInvite": path = "invitations/\(id)/revoke"
        case "retention":
            guard let days = Int(value), (0...36500).contains(days) else { completion(StaffResult(error: "invalid_request")); return }
            path = "message-retention"; body["days"] = days
        case "fileStorage":
            guard let limit = storageLimit(value) else { completion(StaffResult(error: "fileStorageInvalid")); return }
            path = "attachment-storage"; body["limitBytes"] = limit
        case "provisionModerator", "resetPassword":
            // Spaces belong to the password, so it is sent exactly as entered.
            let password = values.last ?? ""
            guard (12...128).contains(password.unicodeScalars.count) else { completion(StaffResult(error: "invalid_password")); return }
            path = option.key == "resetPassword" ? "participants/\(id)/password" : "moderators"
            body["password"] = password
            if option.key == "provisionModerator" { body["username"] = value }
        case "newCategory": path = "categories"; body["name"] = value
        case "saveCategory": path = "categories/" + id; body["name"] = value
        case "categoryUp", "categoryDown": path = "categories/\(id)/move"; body["direction"] = option.key == "categoryUp" ? -1 : 1
        case "newText", "newVoice": path = "channels"; body = ["name": value, "kind": option.key == "newText" ? "text" : "voice"]
        case "saveChannel", "moveCategory": method = "PATCH"; path = "channels/" + id; body[option.key == "moveCategory" ? "categoryId" : "name"] = value
        case "channelUp", "channelDown": path = "channels/\(id)/move"; body["direction"] = option.key == "channelUp" ? -1 : 1
        case "archiveChannel": path = "channels/\(id)/archive"
        case "deleteChannel": path = "channels/\(id)/delete"
        case "removeFromVoice":
            guard option.fields.count == 2 else { completion(StaffResult(error: "invalid_request")); return }
            path = "participants/\(id)/remove-from-voice"
            body = ["channelId": option.fields[0].value, "mediaIdentity": option.fields[1].value]
        default:
            guard option.key.hasPrefix("mod:") else { completion(StaffResult(error: "invalid_request")); return }
            path = "participants/\(id)/moderate"
            let command = String(option.key.dropFirst(4))
            body["action"] = command == "banIp" ? "ban" : command
            if command == "banIp" { body["blockIp"] = true }
        }
        action { [self] in
            do {
                let data = try await request("/api/v1/" + path, body: body, method: method)
                struct Invitation: Decodable { let token: String }
                let token = option.key == "invite" ? try JSONDecoder().decode(Invitation.self, from: data).token : nil
                struct Removal: Decodable { let removed: Bool }
                let removal = option.key == "removeFromVoice" ? try JSONDecoder().decode(Removal.self, from: data) : nil
                if path == "admission" { setAdmission(option.key == "open") }
                completion(StaffResult(value: token, error: removal?.removed == false ? "voiceTargetGone" : nil))
            } catch { completion(StaffResult(error: (error as? ServiceError)?.code ?? "network_error")); return }
            try await refreshMembership()
        }
    }
}
