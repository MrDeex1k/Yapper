import Foundation

/// Lets only some of the work run at once. The rest waits for its turn.
@MainActor
final class TurnLimit {
    private var free: Int
    private var waiting: [CheckedContinuation<Void, Never>] = []

    init(_ count: Int) { free = count }

    func run<Value>(_ work: () async throws -> Value) async throws -> Value {
        if free > 0 { free -= 1 }
        else { await withCheckedContinuation { waiting.append($0) } }
        defer {
            if waiting.isEmpty { free += 1 }
            else { waiting.removeFirst().resume() }
        }
        try Task.checkCancellation()
        return try await work()
    }
}

/// What the drafts need from the server. It belongs to the session in which the upload started.
struct Uploads {
    let reserve: (_ name: String, _ size: Int64) async throws -> String
    let send: (_ id: String, _ path: String, _ size: Int64, _ progress: @escaping @MainActor (Int64) -> Void) async throws -> Void
    /// The server removes the file after a day even if this fails.
    let discard: (_ id: String) -> Void
}

/// Files by the draft that they belong to. A person can open another channel while they are on their way.
@MainActor
final class FileDrafts {
    private let local: LocalFiles
    private var drafts: [String: [DraftFile]] = [:]
    private var jobs: [String: Task<Void, Never>] = [:]
    // The server allows three uploads at once. One stays free for another device.
    private let limit = TurnLimit(2)
    var changed: () -> Void = {}

    init(local: LocalFiles) { self.local = local }

    func files(_ draft: String) -> [DraftFile] { drafts[draft] ?? [] }

    /// Adds the files that fit into the message.
    func add(_ draft: String, _ chosen: [PickedFile]) -> [DraftFile] {
        let added = chosen.prefix(max(0, maxFiles - files(draft).count)).map {
            DraftFile(key: UUID().uuidString, name: $0.name, size: $0.size,
                      error: $0.size > maxFileBytes ? "attachment_too_large" : nil)
        }
        if !added.isEmpty { set(draft, files(draft) + added) }
        return added
    }

    private func set(_ draft: String, _ files: [DraftFile]) {
        drafts[draft] = files.isEmpty ? nil : files
        changed()
    }

    private func place(_ key: String) -> (draft: String, index: Int)? {
        for (draft, files) in drafts {
            if let index = files.firstIndex(where: { $0.key == key }) { return (draft, index) }
        }
        return nil
    }

    private func find(_ key: String) -> DraftFile? { place(key).map { files($0.draft)[$0.index] } }

    /// Leaves out a file that was removed meanwhile.
    @discardableResult
    private func update(_ key: String, _ change: (inout DraftFile) -> Void) -> Bool {
        guard let (draft, index) = place(key) else { return false }
        var next = files(draft)
        change(&next[index])
        set(draft, next)
        return true
    }

    /// Takes over the file at `path`.
    func provide(_ key: String, _ path: String, _ uploads: Uploads) {
        let size = local.size(path)
        let problem: String? = if let size { size > maxFileBytes ? "attachment_too_large" : nil } else { "fileUnreadable" }
        let kept = update(key) {
            $0.size = size ?? $0.size
            $0.error = problem
            $0.path = problem == nil ? path : nil
        }
        if !kept || problem != nil { local.remove(path) } else { upload(key, uploads) }
    }

    func fail(_ key: String) { update(key) { $0.error = "fileUnreadable" } }

    func retry(_ key: String, _ uploads: Uploads) {
        guard find(key)?.canRetry == true else { return }
        update(key) { $0.error = nil }
        upload(key, uploads)
    }

    private func upload(_ key: String, _ uploads: Uploads) {
        guard let file = find(key), let path = file.path else { return }
        jobs[key] = Task {
            var id: String?
            do {
                try await limit.run {
                    let reserved = try await uploads.reserve(file.name, file.size)
                    id = reserved
                    try await uploads.send(reserved, path, file.size) { sent in
                        guard let file = self.find(key), file.id == nil, file.error == nil, sent > file.sentBytes else { return }
                        self.update(key) { $0.sentBytes = sent }
                    }
                }
                try Task.checkCancellation()
                if update(key, { $0.id = id; $0.sentBytes = $0.size; $0.path = nil }) { id = nil }
                local.remove(path)
            } catch {
                if !Task.isCancelled { update(key) { $0.error = CommunityClient.code(error); $0.sentBytes = 0 } }
            }
            if let id { uploads.discard(id) }
            if !Task.isCancelled { jobs[key] = nil }
        }
    }

    func remove(_ key: String, _ uploads: Uploads) {
        guard let (draft, index) = place(key) else { return }
        var next = files(draft)
        let file = next.remove(at: index)
        set(draft, next)
        jobs.removeValue(forKey: key)?.cancel()
        if let path = file.path { local.remove(path) }
        if let id = file.id { uploads.discard(id) }
    }

    /// The message carries these files now.
    func sent(_ draft: String, _ ids: [String]) {
        set(draft, files(draft).filter { file in !ids.contains { $0 == file.id } })
    }

    func clear() {
        jobs.values.forEach { $0.cancel() }
        jobs = [:]
        drafts = [:]
    }
}
