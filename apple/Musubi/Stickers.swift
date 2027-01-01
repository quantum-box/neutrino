import Foundation

/// A sticker that this app has. Its picture is made by stickers/draw.py. Android has the same in Stickers.kt.
struct Sticker: Codable, Hashable, Identifiable, Sendable {
    /// All that a message says about it, so it never changes its meaning.
    let id: String
    /// What it says, for the ear, for notifications and wherever only words can go.
    let title: String

    static let kind = "sticker"
    static let all: [Sticker] = [
        .init(id: "morning", title: "おはよう"),
        .init(id: "night", title: "おやすみ"),
        .init(id: "thanks", title: "ありがとう"),
        .init(id: "sorry", title: "ごめんね"),
        .init(id: "ok", title: "りょうかい"),
        .init(id: "good", title: "いいね"),
        .init(id: "yay", title: "やったー"),
        .init(id: "love", title: "だいすき"),
        .init(id: "laugh", title: "あはは"),
        .init(id: "cry", title: "うえーん"),
        .init(id: "wow", title: "えっ！？"),
        .init(id: "tired", title: "おつかれさま"),
        .init(id: "home", title: "かえるね"),
        .init(id: "congrats", title: "おめでとう"),
        .init(id: "please", title: "おねがい"),
        .init(id: "wait", title: "まってね"),
    ]

    static func known(_ id: String) -> Sticker? { all.first { $0.id == id } }
    /// The id of all that somebody has made.
    static let own = "own"
    /// The other person may have a newer app with more of them. `title`: on one that somebody has made.
    static func words(_ id: String, title: String? = nil) -> String {
        let said = title ?? known(id)?.title ?? ""
        return said.isEmpty ? "スタンプ" : "スタンプ：\(said)"
    }

    var body: String { #"{"id":"\#(id)"}"# }
    static func id(in body: String) -> String? { (try? JSONDecoder().decode([String: String].self, from: Data(body.utf8)))?["id"] }
}

/// One that I have made. Its picture is in the vault. `title`: the words on it. May be empty.
struct OwnSticker: Codable, Hashable, Identifiable, Sendable { let id: String, title: String }
