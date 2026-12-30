import Foundation

struct Message: Decodable, Identifiable { let id, from, text: String }
/// `problem` says what did not work, next to the messages that are there anyway.
struct Room { let messages: [Message]; let problem: String? }
private struct Answer: Decodable { let messages: [Message]?; let problem, error: String? }

struct Failure: LocalizedError { let errorDescription: String? }

/// The app and the notification extension both work through this, on the same file.
enum Core {
    static let group = "group.app.e2ee.trial"
    static let room = "family"
    static let folder = ProcessInfo.processInfo.environment["TRIAL_FOLDER"].map { URL(filePath: $0) }
        ?? FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)!
    static let file = folder.appending(path: "device.db")
    static let log = folder.appending(path: "extension.log")
    private static let serverNote = folder.appending(path: "server.txt")

    /// A file on the Mac stands in for the server. The app is told where it is when it starts.
    static func remember(server: String) throws { try server.write(to: serverNote, atomically: true, encoding: .utf8) }

    private static func server() throws -> String { try String(contentsOf: serverNote, encoding: .utf8) }

    static func sync(account: String = "") throws -> Room {
        try read(e2ee_sync(file.path, server(), account, room))
    }

    static func send(_ text: String) throws -> Room {
        try read(e2ee_send(file.path, server(), room, text))
    }

    private static func read(_ p: UnsafeMutablePointer<CChar>?) throws -> Room {
        guard let p else { throw Failure(errorDescription: "no answer") }
        defer { e2ee_free(p) }
        let a = try JSONDecoder().decode(Answer.self, from: Data(String(cString: p).utf8))
        if let e = a.error { throw Failure(errorDescription: e) }
        return Room(messages: a.messages ?? [], problem: a.problem)
    }
}
