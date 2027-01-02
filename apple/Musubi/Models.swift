import Foundation

struct User: Codable, Identifiable, Hashable, Sendable {
    let id: String
    let handle: String
    let name: String
    let kind: String

    /// The number of a bot follows from its key and has a form of its own, so the server's word is not needed.
    var isBot: Bool { id.utf8.count == 36 && id.dropFirst(14).first == "8" }
}

/// Where a photo lies at the server, and what opens it. The vault has checked its form.
struct Photo: Codable, Hashable, Sendable { let file: String, key: String, hash: String, w: Int, h: Int }

struct Message: Codable, Identifiable, Hashable, Sendable {
    /// Its place in the chat.
    let seq: Int64
    let roomId: String
    let senderId: String
    let clientId: String
    let body: String
    let createdAt: Int64
    /// Empty for what somebody wrote. Otherwise something that happened in the chat.
    let kind: String
    /// How many earlier messages of this person never got here.
    let missing: Int
    /// Sent again later by whoever wrote it, because this device could not get it at the time.
    let again: Bool
    /// What is known about a part of the chat that this device could not read.
    let hole: Hole?
    /// The poll or plan it made, as it stands now.
    let card: Card?
    /// What the secretary said. My own device wrote it down.
    let answer: Answer?
    let photo: Photo?
    /// Which one it is. This app may not have it yet.
    let sticker: String?
    /// With `Sticker.own`: one that somebody has made.
    let drawn: Drawn?
    /// What it answers, as this device knows it.
    let reply: Reply?
    let reactions: [Reaction]
    let call: CallLine?
    var id: String { "\(senderId):\(clientId)" }
    var date: Date { Date(timeIntervalSince1970: Double(createdAt) / 1000) }
    var isText: Bool { kind.isEmpty }
    /// Someone's contribution, not just something that happened.
    var isSaid: Bool { isText || card != nil || answer != nil || photo != nil || sticker != nil || call != nil }
    /// What it says, in words alone.
    var words: String {
        if photo != nil { return "（写真）" }
        if sticker != nil { return "（\(stickerWords)）" }
        if let call { return "（\(call.name)）" }
        guard let card else { return body }
        return ([card.title] + card.options.map { "・\($0.text)" }).joined(separator: "\n")
    }

    /// With `sticker`, what it is called where only words can go.
    var stickerWords: String { Sticker.words(sticker ?? "", title: drawn?.title) }
    /// The file at the server that goes with it.
    var file: String? { photo?.file ?? drawn?.picture.file }
    /// `title`: the words on it. May be empty.
    struct Drawn: Codable, Hashable, Sendable { let title: String, picture: Photo }

    /// `of` said it. `seq`: its place here, if this device has it.
    struct Reply: Codable, Hashable, Sendable {
        let to: String, of: String, seq: Int64?, kind: String, body: String
        /// The words on a sticker that somebody has made.
        var title: String?
        var words: String {
            switch kind {
            case "": body
            case "photo": "写真"
            case Sticker.kind: Sticker.words(body, title: title)
            case "poll": "投票：\(body)"
            case "plan": "予定：\(body)"
            case "unsent": "取り消されたメッセージ"
            default: "この端末にないメッセージ"
            }
        }
    }
    struct Reaction: Codable, Hashable, Sendable { let emoji: String, who: [String] }

    /// The same for a reply that is still being written.
    var quoted: Reply { Reply(to: clientId, of: senderId, seq: seq, kind: photo != nil ? "photo" : sticker != nil ? Sticker.kind : "", body: sticker ?? body, title: drawn?.title) }
    /// A poll or a plan is cancelled instead.
    var canBeUnsent: Bool { isText || photo != nil || sticker != nil }

    struct Answer: Codable, Hashable, Sendable {
        struct New: Codable, Hashable, Identifiable, Sendable {
            /// Proposed: it came of a chat, so it counts only once I take it.
            enum State: String, Codable, Sendable { case proposed, open, done }
            let id: String, title: String, dueAt: Int64?, state: State
            var date: Date? { dueAt.map { Date(timeIntervalSince1970: Double($0) / 1000) } }
        }
        struct Used: Codable, Hashable, Sendable { let room: String, count: Int }
        /// The request it belongs to.
        let to: String
        let text: String
        let draft: String?
        let tasks: [New]
        /// What it ticked off.
        let done: [New]
        let wantsChat: Bool
        /// The chat that I showed it.
        let used: Used?
        /// It went by what it had just said about such a chat.
        let heard: Bool
        /// Others had a say in it.
        var isFromChat: Bool { used != nil || heard }
    }
    struct Hole: Codable, Hashable, Sendable {
        /// How many will still come, and who sends them again when they open the app.
        let waits: Int, from: [String]
        /// How many nobody can send again.
        let lost: Int
    }
    struct Change: Decodable { let `in`: [String], out: [String] }
    /// Who came and who went.
    var change: Change? { ["people", "added"].contains(kind) ? try? JSONDecoder().decode(Change.self, from: Data(body.utf8)) : nil }
}

extension Message {
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        (seq, roomId, senderId) = try (c.decode(Int64.self, forKey: .seq), c.decode(String.self, forKey: .roomId), c.decode(String.self, forKey: .senderId))
        (clientId, body, createdAt) = try (c.decode(String.self, forKey: .clientId), c.decode(String.self, forKey: .body), c.decode(Int64.self, forKey: .createdAt))
        (kind, missing) = try (c.decodeIfPresent(String.self, forKey: .kind) ?? "", c.decodeIfPresent(Int.self, forKey: .missing) ?? 0)
        (again, hole) = try (c.decodeIfPresent(Bool.self, forKey: .again) ?? false, c.decodeIfPresent(Hole.self, forKey: .hole))
        card = try c.decodeIfPresent(Card.self, forKey: .card)
        answer = try c.decodeIfPresent(Answer.self, forKey: .answer)
        photo = try c.decodeIfPresent(Photo.self, forKey: .photo)
        sticker = try c.decodeIfPresent(String.self, forKey: .sticker)
        drawn = try c.decodeIfPresent(Drawn.self, forKey: .drawn)
        reply = try c.decodeIfPresent(Reply.self, forKey: .reply)
        reactions = try c.decodeIfPresent([Reaction].self, forKey: .reactions) ?? []
        call = try c.decodeIfPresent(CallLine.self, forKey: .call)
    }
}

/// What a chat shows about a call. `how`: nothing yet, or how whoever called says that it ended.
struct CallLine: Codable, Hashable, Sendable {
    enum How: String, Codable, Sendable {
        case answered, declined, missed, cancelled, busy, failed
        /// Only while the end of a call is on screen.
        case elsewhere, lost
    }
    let video: Bool, how: How?, secs: Int
    var name: String { video ? "ビデオ通話" : "音声通話" }
    /// It rang here, and nobody talked.
    func isMissed(mine: Bool) -> Bool { !mine && [.missed, .cancelled, .busy].contains(how) }
    func text(mine: Bool) -> String {
        switch how {
        case .answered, .lost: "\(name) \(secs.asTime)"
        case .failed: "\(name)（つながりませんでした）"
        case .declined: mine ? "\(name)（応答なし）" : "\(name)（出ませんでした）"
        case .missed: mine ? "\(name)（応答なし）" : "不在着信（\(name)）"
        case .cancelled: mine ? "\(name)（キャンセル）" : "不在着信（\(name)）"
        case .busy: mine ? "\(name)（相手は通話中でした）" : "不在着信（\(name)）"
        case .elsewhere, nil: mine ? name : "\(name)の着信"
        }
    }
}

extension Int {
    /// Minutes and seconds, as on any phone.
    var asTime: String {
        let rest = String(format: "%02d", self % 60)
        return self >= 3600 ? "\(self / 3600):\(String(format: "%02d", self / 60 % 60)):\(rest)" : "\(self / 60):\(rest)"
    }
}

/// A poll, or a plan once it has a date. Worked out on this device from what everyone sent.
struct Card: Codable, Hashable, Identifiable, Sendable {
    struct Option: Codable, Hashable, Sendable { let text: String, voters: [String] }
    let id: String
    /// Whoever made it. Only they can change it.
    let by: String
    let title: String
    let options: [Option]
    let at: Int64?
    let cancelled: Bool
    /// From before I came here, as this person told it.
    let toldBy: String?
    /// It may have changed or been cancelled while this device could not see it.
    let unsure: Bool?
    var isPlan: Bool { at != nil }
    var date: Date? { at.map { Date(timeIntervalSince1970: Double($0) / 1000) } }
}

/// A plan and the chat it was made in.
struct Plan: Hashable, Identifiable, Sendable {
    let room: String
    let card: Card
    let date: Date
    var id: String { "\(room):\(card.id)" }
}

struct Room: Codable, Identifiable, Hashable, Sendable {
    let id: String
    let kind: String
    var title: String
    var members: [User]
    var reads: [String: Int64]
    var lastMessage: Message?
    var unread: Int

    /// I want no notice of what is said there.
    var muted: Bool?

    /// With an account that its owner has replaced since. Only this device says so, never the server.
    var isEarlier: Bool?

    var isSecretary: Bool { kind == "secretary" }
    func name(for me: String) -> String {
        if isSecretary { return "秘書" }
        let others = members.filter { $0.id != me }
        guard kind == "group" else { return (others.first?.name ?? "トーク") + (isEarlier == true ? "（前のアカウント）" : "") }
        if !title.isEmpty { return title }
        // Until this device hears the name.
        return others.first.map { "グループ（\($0.name)さん\(others.count > 1 ? "ほか" : "")）" } ?? "グループ"
    }
}

/// My link, also shown as a QR code. Whoever opens it can become my friend.
struct Invite: Codable, Hashable, Sendable {
    let url: URL
    let expiresAt: Int64
    var expires: Date { Date(timeIntervalSince1970: Double(expiresAt) / 1000) }

    /// The invite in a link, whether it starts with https or with the app's own scheme.
    static func code(in text: String, inPerson: Bool = false) -> Code? {
        // Anything odd behind it is refused rather than ignored: it may be a second fingerprint.
        text.firstMatch(of: /\/i\/([0-9a-f]{24})(?:#([0-9a-f]{64}))?(?![0-9a-zA-Z#%&?\/_=+~-])/).map {
            Code(id: String($0.1), fingerprint: $0.2.map(String.init), inPerson: inPerson)
        }
    }

    /// My link. Only the code comes from the server, so it cannot put another key's fingerprint in.
    func link(fingerprint: String) -> URL? {
        guard let id = Self.code(in: url.absoluteString)?.id,
              let link = URL(string: "\(API.base.absoluteString)/i/\(id)#\(fingerprint)"),
              Self.code(in: link.absoluteString)?.fingerprint == fingerprint else { return nil }
        return link
    }

    struct Code: Hashable, Sendable {
        let id: String
        /// Of the key of whoever made it. The part after # never reaches the server.
        let fingerprint: String?
        /// Read from the other person's screen, so nobody can have changed it on the way.
        let inPerson: Bool
    }
}

/// Someone found by ID or invite, and how they stood to me at that moment.
struct Found: Hashable, Sendable {
    enum Source: Hashable, Sendable { case id(String), invite(Invite.Code) }
    enum Status: String, Codable, Sendable {
        case me = "self", friends, asked, asking, none
    }
    let source: Source
    let user: User
    let status: Status
    /// The key that the invite's fingerprint vouched for.
    var pin: Pin?
    var byInvite: Bool { if case .invite = source { true } else { false } }
}

struct UserTask: Codable, Identifiable, Hashable, Sendable {
    let id: String
    let title: String
    let dueAt: Int64?
    var date: Date? { dueAt.map { Date(timeIntervalSince1970: Double($0) / 1000) } }
}

struct Home: Codable, Sendable {
    let me: User
    let friends: [User]
    let requests: [User]
    /// Came in through my invite since I last looked.
    let joined: [User]
    let rooms: [Room]
    /// Signed device lists, by person.
    let lists: [String: String]
    /// Accounts in my chats that have ended, with the one that took their place, if any.
    var closed: [String: String?]?
    /// Only on this device: everyone seen so far, for the names on what they said.
    var seen: [User]?
    /// People and chats that the app would ask about first. Notifications do not name them.
    var doubtful: [String]?
}

struct Session: Codable, Sendable {
    let token: String
    let user: User
    /// False while this device waits to be let in.
    let active: Bool
}

/// Proof of a phone number or an account elsewhere, good for one sign-in.
struct Ticket: Codable, Hashable, Sendable {
    let ticket: String
    let account: String
    /// Nobody yet for a new number.
    let user: User?
    /// Not from the server: how it was proved.
    var by: By?
    enum By: String, Codable, Sendable { case apple = "Apple Account", tachyon = "TACHYON アカウント" }
    var isPhone: Bool { by == nil }
    /// After "この".
    var place: String { by.map { " \($0.rawValue)" } ?? "番号" }
}

/// What the server takes as an ID, told while it is typed.
enum Handle {
    static let rule = "3〜20文字の英小文字、数字、_ です。"
    static let taken = "この ID は、もう使われています。別の ID にしてください。"
    static let free = "この ID は使えます。"
    /// Capitals and full-width letters are what a keyboard makes of the right ones.
    static func typed(_ text: String) -> String {
        String(text.precomposedStringWithCompatibilityMapping.lowercased().unicodeScalars.filter { !CharacterSet.whitespacesAndNewlines.contains($0) })
    }
    private static func fits(_ c: Unicode.Scalar) -> Bool { ("a"..."z").contains(c) || ("0"..."9").contains(c) || c == "_" }
    static func isRight(_ id: String) -> Bool { (3...20).contains(id.unicodeScalars.count) && id.unicodeScalars.allSatisfy(fits) }
    /// Nothing while it is only too short: there is more to come.
    static func problem(_ id: String) -> String? {
        if !id.unicodeScalars.allSatisfy(fits) { return "使えない文字があります。英小文字、数字、_ だけにしてください。" }
        return id.unicodeScalars.count > 20 ? "20文字までにしてください。" : nil
    }
}

/// `tachyon`: not said by older servers.
struct SignInMethods: Codable, Sendable { let phone: Bool, apple: Bool, tachyon: Bool? }

/// Everything about my devices.
struct MyKeys: Codable, Hashable, Sendable {
    struct Device: Codable, Hashable, Identifiable, Sendable {
        let key: String
        let name: String
        let active: Bool
        let addedAt: Int64
        let seenAt: Int64
        var id: String { key }
        var added: Date { Date(timeIntervalSince1970: Double(addedAt) / 1000) }
        var seen: Date { Date(timeIntervalSince1970: Double(seenAt) / 1000) }
    }
    struct Restart: Codable, Hashable, Sendable {
        let device: String
        let readyAt: Int64
        var ready: Date { Date(timeIntervalSince1970: Double(readyAt) / 1000) }
    }
    /// Another account than before, once this device has begun anew.
    let user: User
    let active: Bool
    let list: String
    let sealed: String
    /// The number of the recovery code's box, 0 if there is none yet.
    let codeN: Int
    /// The key of the history, sealed for the recovery code.
    let codeParcel: String?
    /// When the account will be deleted, 0 if nobody asked for it.
    let leavesAt: Int64
    var leaves: Date? { leavesAt > 0 ? Date(timeIntervalSince1970: Double(leavesAt) / 1000) : nil }
    let devices: [Device]
    let restart: Restart?
    let phone: String?
    let apple: Bool
    var google: Bool?
    /// A member at Tachyon, who can only leave there. Not said by older servers.
    let tachyon: Bool?
}

/// The account that a recovery code belongs to.
struct Findings: Codable, Hashable, Sendable { let account: String, name: String, handle: String, list: String, sealed: String }

/// A message this device has not finished sending.
struct Outgoing: Codable, Identifiable, Hashable, Sendable {
    let id: String
    let roomId: String
    let body: String
    var createdAt: Int64
    /// Waits for me to decide, not for the network.
    var held = false
    /// Empty for a text, or `sticker` or `reply`.
    var kind = ""
    var sticker: String? { kind == Sticker.kind ? Sticker.id(in: body) : nil }
    var reply: NewReply? { kind == NewReply.kind ? try? JSONDecoder().decode(NewReply.self, from: Data(body.utf8)) : nil }
    /// What it says, in words alone.
    var words: String { reply?.text ?? sticker.map { Sticker.words($0) } ?? body }

    /// "On my way" must not arrive hours later. After an hour I decide again.
    var isOld: Bool { Date.now.timeIntervalSince1970 * 1000 - Double(createdAt) > 3600 * 1000 }
}

/// As it is sent: what it is about is only named, by its id and who said it.
struct NewReply: Codable, Hashable, Sendable {
    static let kind = "reply"
    let to: String, of: String, text: String
}

/// A text found in a chat. `body` is the part of it where the words stand.
struct Hit: Decodable, Hashable, Identifiable, Sendable {
    let roomId: String, seq: Int64, senderId: String, createdAt: Int64, body: String
    var id: String { "\(roomId):\(seq)" }
    var date: Date { Date(timeIntervalSince1970: Double(createdAt) / 1000) }
}

enum LiveEvent: Decodable, Sendable {
    case envelope(roomId: String)
    case read(roomId: String, userId: String, seq: Int64)
    case typing(roomId: String, userId: String)
    /// From another device in a call, sealed for this one.
    case signal(call: String, bytes: String)
    case refresh

    private enum Key: String, CodingKey { case type, roomId, userId, seq, call, bytes }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Key.self)
        switch try c.decode(String.self, forKey: .type) {
        case "envelope":
            self = .envelope(roomId: try c.decode(String.self, forKey: .roomId))
        case "read":
            self = .read(
                roomId: try c.decode(String.self, forKey: .roomId),
                userId: try c.decode(String.self, forKey: .userId),
                seq: try c.decode(Int64.self, forKey: .seq))
        case "typing":
            self = .typing(
                roomId: try c.decode(String.self, forKey: .roomId),
                userId: try c.decode(String.self, forKey: .userId))
        case "signal":
            self = .signal(call: try c.decode(String.self, forKey: .call), bytes: try c.decode(String.self, forKey: .bytes))
        default:
            self = .refresh
        }
    }
}

extension Date {
    private static let japan = Locale(identifier: "ja_JP")
    private static let relativeDay: DateFormatter = {
        let f = DateFormatter()
        (f.locale, f.dateStyle, f.timeStyle, f.doesRelativeDateFormatting) = (japan, .medium, .none, true)
        return f
    }()

    var clock: String { formatted(.dateTime.hour().minute().locale(Self.japan)) }

    /// 今日, 昨日, 明日, or a short date with the weekday.
    var day: String {
        let calendar = Calendar.current
        if calendar.isDateInToday(self) || calendar.isDateInYesterday(self) || calendar.isDateInTomorrow(self) {
            return Self.relativeDay.string(from: self)
        }
        let style = Date.FormatStyle.dateTime.month().day().weekday().locale(Self.japan)
        return formatted(calendar.isDate(self, equalTo: .now, toGranularity: .year) ? style : style.year())
    }

    /// For chat lists: the time today, otherwise the day.
    var short: String {
        if Calendar.current.isDateInToday(self) { return clock }
        if Calendar.current.isDateInYesterday(self) { return Self.relativeDay.string(from: self) }
        return formatted(.dateTime.month(.defaultDigits).day().locale(Self.japan))
    }
}
