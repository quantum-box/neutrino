import CKeys
import CryptoKit
import Foundation
import Security
import Synchronization

/// The encrypted file with everything this device keeps about one account. What is in there is
/// safe from being killed at any moment. It stays out of backups, and its key never leaves the device.
final class Vault: Sendable {
    struct State: Decodable {
        enum Found: String, Decodable { case new, same, restored }
        let found: Found
        let home: String?
        let outgoing: [Outgoing]
        let drafts: [String: String]
        let plans: [String: [Card]]
        let tasks: [String: [UserTask]]
        let ledger: Talk.Ledger?
    }

    /// Outside the file: what opens it, and the marks by which an old copy is noticed.
    struct Lock: Codable {
        var key: String, stamps: [String]
        /// The file it belongs to, and a damaged one that is still to be read. Every file has a name
        /// of its own: another process may still be busy with the one before.
        var file: String?, broken: String?
    }

    let account: String
    private let path: String
    /// Damage was found while in use. The file is set aside then, and opening again starts a new one.
    private let damage = Mutex(false)
    var isDamaged: Bool { damage.withLock { $0 } }

    private static let folder: URL = {
        let files = FileManager.default, own = URL.applicationSupportDirectory.appending(path: "Musubi/vault")
        guard let shared = Shared.container?.appending(path: "vault") else { return own }
        // From a version without notifications. In one step, so nothing can be left between the two.
        if !files.fileExists(atPath: shared.path), files.fileExists(atPath: own.path) {
            do { try files.moveItem(at: own, to: shared) } catch { return own }
        }
        return shared
    }()
    static func path(_ account: String, _ lock: Lock) -> String { folder.appending(path: lock.file ?? "\(account).db").path }

    private static func broken(_ account: String, _ lock: Lock) -> URL { folder.appending(path: lock.broken ?? "\(account).broken") }
    private static func files(of account: String) -> [String] {
        ((try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []).filter { $0.hasPrefix("\(account).") }
    }

    /// `damaged` is true if there was a file that is gone or could not be read completely.
    static func open(_ account: String) throws -> (vault: Vault, state: State, damaged: Bool) {
        let files = FileManager.default
        #if os(iOS)
        // Readable while the phone is locked, for notifications.
        try files.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
        #else
        try files.createDirectory(at: folder, withIntermediateDirectories: true)
        #endif
        var (folder, out) = (folder, URLResourceValues())
        out.isExcludedFromBackup = true
        try folder.setResourceValues(out)

        // Throws if the keychain cannot be asked right now. Only a key that is surely gone may be replaced.
        if let lock = try Keychain.lock(for: account) {
            do { return try Vault(account, lock).open(lock) } catch let error as KeyError where error.word == "unreadable" {
                let next = try setAside(account, lock)
                return try Vault(account, next).open(next)
            }
        }
        // Without its key, a file is noise.
        let damaged = !Self.files(of: account).isEmpty
        remove(account)
        var bytes = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes) == errSecSuccess else { throw KeyError(word: "vault") }
        let lock = Lock(key: bytes.map { String(format: "%02x", $0) }.joined(), stamps: [], file: fresh(account))
        let new = try Vault(account, lock).open(lock)
        return (new.vault, new.state, damaged)
    }

    private init(_ account: String, _ lock: Lock) { (self.account, path) = (account, Self.path(account, lock)) }
    private static func fresh(_ account: String) -> String { "\(account).\(UUID().uuidString).db" }

    private func open(_ lock: Lock) throws -> (vault: Vault, state: State, damaged: Bool) {
        // Both marks are kept while the file changes from one to the other. A second one is left
        // from a time when that did not finish.
        let next = lock.stamps.count > 1 ? lock.stamps[lock.stamps.count - 1] : UUID().uuidString
        var kept = lock
        kept.stamps = lock.stamps.filter { $0 != next } + [next]
        try Keychain.save(kept, for: account)
        let broken = Self.broken(account, lock), found = FileManager.default.fileExists(atPath: broken.path)
        struct Input: Encodable { let key: String, known: [String], next: String, broken: String? }
        let state: State = try ask("open", Input(key: lock.key, known: lock.stamps, next: next, broken: found ? broken.path : nil))
        (kept.stamps, kept.broken) = ([next], nil)
        try Keychain.save(kept, for: account)
        Self.remove(account, but: URL(filePath: path).lastPathComponent)
        return (self, state, found || (state.found == .new && !lock.stamps.isEmpty))
    }

    /// Keeps a damaged file for the next opening, which takes over what it can.
    private static func setAside(_ account: String, _ lock: Lock) throws -> Lock {
        var next = lock
        (next.broken, next.file) = (lock.file ?? "\(account).db", fresh(account))
        try Keychain.save(next, for: account)
        return next
    }

    func close() { let _: Empty? = try? ask("close", Empty()) }

    private static func remove(_ account: String, but kept: String? = nil) {
        for name in files(of: account) where kept.map({ name.hasPrefix($0) }) != true { try? FileManager.default.removeItem(at: folder.appending(path: name)) }
    }

    /// The person is done with this account here.
    static func erase(_ account: String) {
        // Without the key, whatever is left of the file is noise.
        Keychain.forgetLock(for: account)
        remove(account)
    }

    /// `kept`: the account before a new beginning. Its code may still turn up.
    static func eraseOthers(than account: String, kept: String?) {
        for name in (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? [] {
            if let other = name.split(separator: ".").first.map(String.init), other != account, other != kept { erase(other) }
        }
    }

    // MARK: What is in it

    /// `from`: at least everything from this place on.
    func page(_ room: String, limit: Int, from: Int64? = nil) throws -> (messages: [Message], more: Bool) {
        struct Input: Encodable { let room: String, limit: Int, from: Int64? }
        struct Output: Decodable { let messages: [Message], more: Bool }
        let page: Output = try ask("page", Input(room: room, limit: limit, from: from))
        return (page.messages, page.more)
    }

    /// The newest texts with all of these words.
    func search(_ words: String, without: [String]) throws -> [Hit] {
        struct Input: Encodable { let words: String, without: [String], limit: Int }
        struct Output: Decodable { let hits: [Hit] }
        let output: Output = try ask("search", Input(words: words, without: without, limit: 100))
        return output.hits
    }

    func keep(_ home: Home) throws {
        let _: Empty = try ask("keep_home", ["home": String(decoding: JSONEncoder().encode(home), as: UTF8.self)])
    }

    func queue(_ item: Outgoing) throws {
        struct Input: Encodable { let id: String, room: String, body: String, at: Int64, kind: String }
        let _: Empty = try ask("queue", Input(id: item.id, room: item.roomId, body: item.body, at: item.createdAt, kind: item.kind))
    }
    func hold(_ id: String) throws { let _: Empty = try ask("hold", ["id": id]) }
    /// To send it after all. The old id may still arrive, so it goes out under a new one.
    func renew(_ id: String, as new: String, at: Int64) throws {
        struct Input: Encodable { let id: String, new: String, at: Int64 }
        let _: Empty = try ask("renew", Input(id: id, new: new, at: at))
    }
    func outgoing() throws -> [Outgoing] {
        struct Output: Decodable { let outgoing: [Outgoing] }
        let all: Output = try ask("outgoing", Empty())
        return all.outgoing
    }
    func discard(_ id: String) throws { let _: Empty = try ask("discard", ["id": id]) }
    func draft(_ text: String, in room: String) throws { let _: Empty = try ask("draft", ["room": room, "text": text]) }

    // MARK: Stickers of my own

    func stickers() throws -> [OwnSticker] {
        struct Output: Decodable { let stickers: [OwnSticker] }
        let all: Output = try ask("stickers", Empty())
        return all.stickers
    }
    /// `plain`: without the words, if that is known.
    func sticker(_ id: String, plain: Bool) throws -> Data? {
        struct Input: Encodable { let id: String, plain: Bool }
        struct Output: Decodable { let picture: Data? }
        let found: Output = try ask("sticker", Input(id: id, plain: plain))
        return found.picture
    }
    /// The same picture again takes its own place.
    func keep(sticker title: String, picture: Data, plain: Data?) throws {
        struct Input: Encodable { let id: String, title: String, picture: Data, plain: Data?, at: Int64 }
        let id = SHA256.hash(data: picture).map { String(format: "%02x", $0) }.joined()
        let _: Empty = try ask("keep_sticker", Input(id: id, title: title, picture: picture, plain: plain, at: Int64(Date.now.timeIntervalSince1970 * 1000)))
    }
    func drop(sticker id: String) throws { let _: Empty = try ask("drop_sticker", ["id": id]) }

    enum StickerWork: String, Encodable { case talk, set }
    /// What `StickerMaker` and `StickerSet` write about themselves.
    func work(_ name: StickerWork) throws -> String? {
        struct Output: Decodable { let text: String? }
        let found: Output = try ask("sticker_work", ["name": name])
        return found.text
    }
    func keep(_ name: StickerWork, _ text: String?) throws {
        struct Input: Encodable { let name: StickerWork, text: String? }
        let _: Empty = try ask("keep_sticker_work", Input(name: name, text: text))
    }

    // MARK: Photos. These need no file.

    struct Sealed: Decodable, Sendable { let photo: Photo, sealed: Data }
    static func seal(_ jpeg: Data, width: Int, height: Int) throws -> Sealed {
        struct Input: Encodable { let jpeg: Data, w: Int, h: Int }
        return try call("", "seal_photo", Input(jpeg: jpeg, w: width, h: height))
    }

    /// Throws unless it is the very photo that the message means.
    static func open(_ photo: Photo, _ sealed: Data) throws -> Data {
        struct Input: Encodable { let photo: Photo, sealed: Data }
        struct Output: Decodable { let jpeg: Data }
        let output: Output = try call("", "open_photo", Input(photo: photo, sealed: sealed))
        return output.jpeg
    }

    /// Something happened about a call. The answer is what to do, and what to show.
    static func call<Answer: Decodable>(_ event: some Encodable) throws -> Answer { try call("", "call", ["event": event]) }

    /// The encrypted chats in this file.
    func talk(token: String?, person: String, device: String) async throws -> Talk {
        guard let lock = try Keychain.lock(for: account) else { throw KeyError(word: "vault") }
        let talk = Talk(path: path, token: token)
        try await talk.begin(key: lock.key, account: account, person: person, device: device)
        return talk
    }

    /// Something that uses this file could not read it.
    func isUnreadable() {
        guard damage.withLock({ let first = !$0; $0 = true; return first }) else { return }
        close()
        // If this fails, the next opening finds the damage again.
        if let lock = try? Keychain.lock(for: account), Self.path(account, lock) == path { _ = try? Self.setAside(account, lock) }
    }

    struct Request<Input: Encodable>: Encodable {
        let path: String, op: String, input: Input
        enum Key: String, CodingKey { case path, op }
        func encode(to encoder: Encoder) throws {
            var c = encoder.container(keyedBy: Key.self)
            try c.encode(path, forKey: .path)
            try c.encode(op, forKey: .op)
            try input.encode(to: encoder)
        }
    }
    private struct Problem: Decodable { let error: String }

    private func ask<Input: Encodable, Output: Decodable>(_ op: String, _ input: Input) throws -> Output {
        do { return try Self.call(path, op, input) } catch let error as KeyError where error.word == "unreadable" {
            if op != "open" { isUnreadable() }
            throw error
        }
    }

    private static func call<Input: Encodable, Output: Decodable>(_ path: String, _ op: String, _ input: Input) throws -> Output {
        let request = try JSONEncoder().encode(Request(path: path, op: op, input: input))
        guard let answer = vault_call(String(decoding: request, as: UTF8.self)) else { throw KeyError(word: "vault") }
        defer { keys_free(answer) }
        let data = Data(String(cString: answer).utf8)
        if let problem = try? JSONDecoder().decode(Problem.self, from: data) {
            throw KeyError(word: problem.error == "unreadable" ? "unreadable" : "vault")
        }
        return try API.decoder().decode(Output.self, from: data)
    }
}
