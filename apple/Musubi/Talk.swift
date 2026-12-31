import CKeys
import Foundation
import Synchronization

/// Why something in an encrypted chat did not work. Trouble with the server is an `APIError`.
struct TalkError: LocalizedError {
    let word: String
    var errorDescription: String? {
        switch word {
        case "unsure": "届いたかどうか、まだ分かりません。もう一度送っても、二重にはなりません。"
        case "cancelled": "この予定は、もう取り消されています。"
        case "ask": "参加している人を確かめるまで、送れません。"
        case "held": "送る途中でトークの鍵が変わりました。もう一度送るかどうかを選んでください。"
        case "out": "このトークには、もう参加していません。"
        case "wait": "トークの準備をしています。"
        case "not_ready": "相手がまだこのアプリを新しくしていないため、送れません。"
        case "unproven": "相手の鍵をまだ確かめられないため、送れませんでした。少し待ってから、もう一度お試しください。"
        case "changed": "相手の設定が、前と食い違っています。安全のため、送りませんでした。"
        default: "トークの鍵の処理ができませんでした。"
        }
    }
    /// Whether it may work later without anybody deciding anything.
    var passes: Bool { ["ask", "wait", "not_ready", "unproven"].contains(word) }
}

/// The encrypted chats of one account, in the same file as its vault. Every step may wait for
/// the server, so they run one after another on a queue of their own.
final class Talk: Sendable {
    /// What this device knows about a chat. Nothing in here is the server's word.
    struct Chat: Decodable, Sendable {
        let title: String?
        let people: [String]
        let inside: Bool
        let left: Bool
        /// People to look at before this device goes in.
        let ask: [String]
        let last: Message?
        /// When anything last happened there.
        let since: Int64?
        let unread: Int
        let plans: [Card]
        let tasks: [UserTask]
        /// The question is only whether this device may come in. I am in there on another one.
        let own: Bool
        /// Not everything there could be read, so a message of mine may have arrived unnoticed.
        let behind: Bool
        /// Somebody has begun a call there and has not said that it is over.
        let call: Open?
    }
    struct Open: Codable, Sendable { let room: String, at: Int64, text: String }
    struct State: Decodable, Sendable {
        let rooms: [String: Chat]
        var problem: String?
        /// My conversations as kept for all my devices, and the keys of people that came with them.
        var history: History?
        /// The number of the newest box for my recovery code that was checked here.
        var codeN: Int?
        var keys: [String: Told]?
        var ledger: Ledger?
    }
    /// How the server's public record of everybody's keys stands.
    struct Ledger: Decodable, Equatable, Sendable {
        struct Fault: Decodable, Hashable, Sendable {
            enum Kind: String, Decodable, Sendable {
                /// A key under my name that is not mine.
                case own
                /// A friend's key is not in it.
                case person
                /// A friend had one key in it, and then another one. One of the two is false.
                case swap
                /// It is not the same for everybody. `account`: who sees another one, or me.
                case split
            }
            let id: Int64, kind: Kind, account: String, read: Bool
        }
        /// When its newest state was made, as the server says, and when all was last looked up.
        let made: Int64, at: Int64
        /// Since when that is, or since when this device has tried.
        let since: Int64?
        let faults: [Fault]
        /// Whom nothing can be sent to for now, because the record does not show their key.
        let late: [String]
    }
    /// A key that my devices know, and which comparison by me it comes from. 0 if it was only seen.
    struct Told: Codable, Equatable, Sendable { let person: String, count: Int }
    enum History: String, Decodable, Sendable {
        case ready
        /// Another device of mine has yet to pass its key on.
        case waiting
        /// The server shows less than before, or something that is not from my devices.
        case wrong
    }
    struct Known: Encodable, Sendable {
        let friends: [String], mine: String
        /// Whom each chat between two people is with.
        let direct: [String: String]
        let pins: [String: String]
        /// Whose key was compared, in person or by number, and which comparison it was.
        let sure: [String: Int]
        let reads: [String: Int64]
        let now: Int64
        let box: String?
        let desk: String?
        /// The ID of everybody that is shown here, me included. The record says whose each one is.
        let names: [String: String]
    }

    private let path: String
    private let wire: Wire
    private let queue = DispatchQueue(label: "talk", qos: .userInitiated)

    init(path: String, token: String?) { (self.path, wire) = (path, Wire(token: token)) }

    /// Lets go of the server, so that whatever is running ends soon.
    func stop() { wire.stop() }
    var isStopped: Bool { wire.isStopped }

    func begin(key: String, account: String, person: String, device: String) async throws {
        let _: Empty = try await ask("begin", ["key": key, "account": account, "person": person, "device": device])
    }

    func sync(_ known: Known) async throws -> State { try await ask("sync", known) }
    func overview(reads: [String: Int64]) async throws -> State { try await ask("overview", ["reads": reads]) }

    /// Safe to repeat with the same id. `with`: the other person, in a chat between two.
    /// `tried`: for anything but messages, the ids under which the same was tried before.
    func send(_ id: String, _ text: String, kind: String = "", to room: String, with: String?, tried: [String] = [], desk: Bool = false) async throws {
        struct Input: Encodable { let id: String, room: String, with: String?, kind: String, text: String, tried: [String], desk: Bool }
        let _: Empty = try await ask("send", Input(id: id, room: room, with: with, kind: kind, text: text, tried: tried, desk: desk))
    }

    /// Keeps a message from going out. False if it has arrived already.
    func hold(_ id: String) async throws -> Bool {
        struct Output: Decodable { let held: Bool }
        let done: Output = try await ask("hold", ["id": id])
        return done.held
    }

    func create(_ room: String, title: String, people: [String]) async throws {
        struct Input: Encodable { let room: String, title: String, people: [String] }
        let _: Empty = try await ask("create", Input(room: room, title: title, people: people))
    }

    func change(_ room: String, add: [String] = [], remove: [String] = []) async throws {
        struct Input: Encodable { let room: String, add: [String], remove: [String] }
        let _: Empty = try await ask("change", Input(room: room, add: add, remove: remove))
    }

    /// kept: it is all in my history. handed: my other devices can read that without this one.
    struct Kept: Decodable, Sendable { let kept: Bool, handed: Bool }

    /// Puts everything new into my history.
    @discardableResult func keep(mine: String, box: String?) async throws -> Kept {
        struct Input: Encodable { let mine: String, now: Int64, box: String? }
        return try await ask("keep", Input(mine: mine, now: Int64(Date.now.timeIntervalSince1970 * 1000), box: box))
    }

    /// Begins a new history with what is on this device, in place of one that cannot be read.
    func keepAnew(mine: String) async throws { let _: Empty = try await ask("keep_anew", ["mine": mine]) }

    /// I have read these about the public record.
    func ledgerRead(_ ids: [Int64]) async throws { let _: Empty = try await ask("ledger_read", ["ids": ids]) }

    func leave(_ room: String) async throws { let _: Empty = try await ask("leave", ["room": room]) }

    /// Takes what was said in a chat I am no longer in off this device.
    func forget(_ room: String) async throws { let _: Empty = try await ask("forget", ["room": room]) }

    func decide(_ room: String, who: [String], yes: Bool) async throws {
        struct Input: Encodable { let room: String, who: [String], yes: Bool }
        let _: Empty = try await ask("decide", Input(room: room, who: who, yes: yes))
    }

    fileprivate struct Problem: Decodable { let error: String, status: Int, said: String }

    private func ask<Input: Encodable & Sendable, Output: Decodable & Sendable>(_ op: String, _ input: Input) async throws -> Output {
        let request = String(decoding: try JSONEncoder().encode(Vault.Request(path: path, op: op, input: input)), as: UTF8.self)
        let data: Data? = await withCheckedContinuation { done in
            queue.async { [wire] in
                done.resume(returning: untilDone(orStop: wire) { talk(request, wire) })
            }
        }
        guard let data else { throw TalkError(word: "trouble") }
        if let problem = try? JSONDecoder().decode(Problem.self, from: data) {
            if wire.isStopped { throw CancellationError() }
            switch problem.error {
            case "server":
                throw APIError(status: problem.status, text: problem.status == 0 ? "サーバーにつながりません。通信状況を確認してください。"
                    : problem.said.isEmpty ? "うまくいきませんでした（\(problem.status)）" : problem.said)
            case "unreadable": throw KeyError(word: "unreadable")
            case "closed": throw CancellationError()
            case "storage": throw KeyError(word: "vault")
            default: throw TalkError(word: problem.error)
            }
        }
        return try API.decoder().decode(Output.self, from: data)
    }
}

private func talk(_ request: String, _ wire: Wire) -> Data? {
    let answer = talk_call(request, relay, Unmanaged.passUnretained(wire).toOpaque())
    defer { keys_free(answer) }
    return answer.map { Data(String(cString: $0).utf8) }
}

/// Asks the system not to suspend the app in the middle: it would keep the file locked, for which
/// iOS ends it, and the notification extension could not get in. If the time runs out, the work ends early.
private func untilDone<Result>(orStop wire: Wire, _ work: () -> Result) -> Result {
    #if os(iOS)
    let done = DispatchSemaphore(value: 0)
    ProcessInfo.processInfo.performExpiringActivity(withReason: "talk") { expired in
        if expired { wire.stop() } else { done.wait() }
    }
    defer { done.signal() }
    #endif
    return work()
}

extension Talk {
    /// Reads a single message for a notification. It only asks the server and leaves the rest to the app.
    final class Reader: Sendable {
        struct Found: Decodable { let message: Message?, title: String?, home: String? }
        private let wire: Wire
        init(token: String) { wire = Wire(token: token, wait: 8) }
        func stop() { wire.stop() }
        var isStopped: Bool { wire.isStopped }

        func glance(_ lock: Vault.Lock, _ account: String, _ note: Note) throws -> Found {
            struct Input: Encodable { let key: String, known: [String], room: String, n: Int64, seconds = 15 }
            let request = try JSONEncoder().encode(Vault.Request(path: Vault.path(account, lock), op: "glance", input: Input(key: lock.key, known: lock.stamps, room: note.room, n: note.n)))
            guard let data = talk(String(decoding: request, as: UTF8.self), wire) else { throw TalkError(word: "trouble") }
            if let problem = try? JSONDecoder().decode(Problem.self, from: data) { throw TalkError(word: problem.error) }
            return try API.decoder().decode(Found.self, from: data)
        }
    }
}

/// Sends one request and waits for the answer.
private final class Wire: Sendable {
    private struct Request: Decodable { let method: String, path: String, body: String? }
    private struct Answer: Encodable { let status: Int, body: String }
    private struct State { var stopped = false, task: URLSessionTask? }

    private let token: String?
    private let state = Mutex(State())
    private let session: URLSession

    init(token: String?, wait: TimeInterval = 20) {
        self.token = token
        let own = URLSessionConfiguration.ephemeral
        own.timeoutIntervalForRequest = wait
        own.urlCache = nil
        session = URLSession(configuration: own)
    }
    deinit { session.invalidateAndCancel() }

    var isStopped: Bool { state.withLock { $0.stopped } }
    func stop() {
        let task = state.withLock { state in state.stopped = true; return state.task }
        task?.cancel()
    }

    func call(_ request: String) -> String {
        let nothing = #"{"status":0,"body":""}"#
        guard let asked = try? JSONDecoder().decode(Request.self, from: Data(request.utf8)) else { return nothing }
        var request = API.request(asked.path, token: token)
        request.httpMethod = asked.method
        if let body = asked.body {
            request.httpBody = Data(body.utf8)
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        let answered = DispatchSemaphore(value: 0)
        let answer = Mutex<Answer?>(nil)
        let task = session.dataTask(with: request) { data, response, error in
            // Cut off in the middle, even an answer that began with "200" says nothing.
            if error == nil, let status = (response as? HTTPURLResponse)?.statusCode {
                answer.withLock { $0 = Answer(status: status, body: String(decoding: data ?? Data(), as: UTF8.self)) }
            }
            answered.signal()
        }
        let go = state.withLock { state in
            state.task = task
            return !state.stopped
        }
        guard go else { return nothing }
        task.resume()
        answered.wait()
        state.withLock { $0.task = nil }
        guard let answer = answer.withLock({ $0 }), let data = try? JSONEncoder().encode(answer) else { return nothing }
        return String(decoding: data, as: UTF8.self)
    }
}

/// Called by the library in the middle of `talk_call`.
private func relay(_ ctx: UnsafeRawPointer?, _ request: UnsafePointer<CChar>, _ slot: UnsafeMutableRawPointer, _ reply: talk_reply) {
    guard let ctx else { return }
    let wire = Unmanaged<Wire>.fromOpaque(ctx).takeUnretainedValue()
    wire.call(String(cString: request)).withCString { reply(slot, $0) }
}
