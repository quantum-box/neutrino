import CryptoKit
import Foundation
import Security

/// What the app and its notification extension have in common. Only a build with the App Group has
/// it; without one, everything stays where only the app can reach it.
enum Shared {
    static let group = "group.com.quantumbox.neutrino"
    static let container: URL? = {
        #if os(iOS)
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)
        #else
        // Always a path on the Mac, whether it can be used or not.
        nil
        #endif
    }()

    static var settings: UserDefaults { container == nil ? .standard : UserDefaults(suiteName: group) ?? .standard }
    static let hidesText = "notificationsHideText"
}

/// What the server tells this device in a notification, which passes Apple sealed.
struct Note: Decodable, Sendable {
    enum Kind: String, Decodable, Sendable { case message, read, call }
    let kind: Kind
    let room: String
    /// The place in the room.
    let n: Int64
    /// How much is unread in all, for the number on the app's icon.
    let unread: Int
    /// The number of the call, if it is about one.
    let call: String?

    static func open(_ info: [AnyHashable: Any]) -> Note? {
        guard let sealed = (info["m"] as? String).flatMap({ Data(base64Encoded: $0) }), let key = try? Keychain.noteKey(),
              let box = try? AES.GCM.SealedBox(combined: sealed), let plain = try? AES.GCM.open(box, using: SymmetricKey(data: key)) else { return nil }
        return try? JSONDecoder().decode(Note.self, from: plain)
    }
}

/// Finds out what a notification is about, beside the app or without it.
final class Glance: Sendable {
    struct Words: Equatable, Sendable {
        let title: String, subtitle: String, body: String
    }
    enum Answer: Equatable, Sendable {
        case words(Words)
        /// I have read it already.
        case known
        /// Something came, and that is all there is to say.
        case nothing
    }

    private let session: Session
    private let reader: Talk.Reader

    init?() {
        guard let session = try? Keychain.certainSession(), session.active else { return nil }
        (self.session, reader) = (session, Talk.Reader(token: session.token))
    }

    /// Lets go of the server. `read` returns soon after.
    func stop() { reader.stop() }

    func read(_ note: Note, now: Date = .now) -> Answer {
        let account = session.user.id
        guard var lock = try? Keychain.lock(for: account) else { return .nothing }
        var found = try? reader.glance(lock, account, note)
        if found == nil, !reader.isStopped, let again = try? Keychain.lock(for: account), again.stamps != lock.stamps || again.file != lock.file {
            // The app was just opening its file.
            lock = again
            found = try? reader.glance(lock, account, note)
        }
        // Signed out meanwhile, or somebody else is here now.
        guard let found, let now = try? Keychain.certainSession(), now.active, now.token == session.token else { return .nothing }
        guard let home = found.home.flatMap({ try? JSONDecoder().decode(Home.self, from: Data($0.utf8)) }), home.me.id == account else { return .nothing }
        return Self.words(for: note, found.message, title: found.title, in: home)
    }

    static func words(for note: Note, _ message: Message?, title: String?, in home: Home, now: Date = .now) -> Answer {
        let room = home.rooms.first { $0.id == note.room }
        if let room, room.reads[home.me.id] ?? 0 >= note.n { return .known }
        // Names only for people and chats that the app has shown and does not doubt.
        guard let message, let room, message.seq == note.n, home.doubtful?.contains(message.senderId) != true, home.doubtful?.contains(room.id) != true,
              let sender = home.friends.first(where: { $0.id == message.senderId }) ?? room.members.first(where: { $0.id == message.senderId })
              ?? (room.kind == "group" ? home.seen?.first { $0.id == message.senderId } : nil) else { return .nothing }
        var body = message.body
        if let card = message.card { body = (card.isPlan ? "予定: " : "投票: ") + card.title }
        if message.photo != nil { body = "写真" }
        if message.sticker != nil { body = message.stickerWords }
        if let call = message.call { body = call.text(mine: false) }
        guard !body.isEmpty else { return .nothing }
        // The server can hold a notification back, so an old message must not look like a new one.
        if now.timeIntervalSince(message.date) > 3600 { body = "（\(message.date.day) \(message.date.clock)）\(body)" }
        let group = room.kind == "group" ? (title.flatMap { $0.isEmpty ? nil : $0 } ?? room.name(for: home.me.id)) : ""
        return .words(Words(title: sender.name, subtitle: group, body: body))
    }
}
